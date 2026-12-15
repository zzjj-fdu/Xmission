use super::*;
use chrono::{Local, NaiveDate};
use sqlx::{Sqlite, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

pub async fn init(pool: &SqlitePool) -> Result<(), String> {
    if crate::product::OFFICE {
        return Err("Canvas 同步仅用于原版".into());
    }
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    let mut tx = crate::gamification::begin_write(pool).await?;
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('canvas_sync_bindings')")
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    if !columns.iter().any(|c| c == "sync_version") {
        sqlx::query(
            "ALTER TABLE canvas_sync_bindings ADD COLUMN sync_version INTEGER NOT NULL DEFAULT 0",
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    if !columns.iter().any(|c| c == "empty_retry_slot") {
        sqlx::query("ALTER TABLE canvas_sync_bindings ADD COLUMN empty_retry_slot TEXT")
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    if !columns.iter().any(|c| c == "needs_login") {
        sqlx::query(
            "ALTER TABLE canvas_sync_bindings ADD COLUMN needs_login INTEGER NOT NULL DEFAULT 0",
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    sqlx::query("INSERT OR IGNORE INTO canvas_sync_calendar(binding,context_code,remote_id,title,starts_at,ends_at,location) SELECT binding,'course_'||course_id,remote_id,title,starts_at,ends_at,location FROM canvas_sync_events")
        .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn activate(pool: &SqlitePool, binding: &Binding) -> Result<(), String> {
    binding.validate()?;
    sqlx::query(
        "INSERT INTO canvas_sync_bindings(binding,epoch,folder_id) VALUES(?,?,?)
        ON CONFLICT(binding) DO UPDATE SET epoch=excluded.epoch,
        last_slot=CASE WHEN epoch=excluded.epoch THEN last_slot ELSE NULL END,
        needs_login=CASE WHEN epoch=excluded.epoch THEN needs_login ELSE 0 END,
        empty_retry_slot=CASE WHEN epoch=excluded.epoch THEN empty_retry_slot ELSE NULL END,
        retry_after=CASE WHEN epoch=excluded.epoch THEN retry_after ELSE 0 END,
        lease=CASE WHEN epoch=excluded.epoch THEN lease ELSE NULL END,
        lease_until=CASE WHEN epoch=excluded.epoch THEN lease_until ELSE 0 END",
    )
    .bind(binding.key())
    .bind(binding.epoch as i64)
    .bind(Uuid::new_v4().to_string())
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    sqlx::query("INSERT INTO canvas_sync_active(id,binding) VALUES(1,?) ON CONFLICT(id) DO UPDATE SET binding=excluded.binding")
        .bind(binding.key()).execute(pool).await.map_err(|e|e.to_string())?;
    Ok(())
}

pub async fn claim(
    pool: &SqlitePool,
    binding: &Binding,
    now: DateTime<FixedOffset>,
    force: bool,
) -> Result<Option<String>, String> {
    let token = Uuid::new_v4().to_string();
    let changed = sqlx::query(
        "UPDATE canvas_sync_bindings SET lease=?,lease_until=?,last_attempt=?
        WHERE binding=? AND epoch=? AND lease_until<=? AND (? OR retry_after<=?)
        AND (? OR initialized=0 OR sync_version<4 OR last_slot IS NULL OR last_slot<?
        OR (empty_retry_slot IS NOT last_slot AND COALESCE(last_attempt,0)<=?
        AND NOT EXISTS(SELECT 1 FROM canvas_sync_tasks t WHERE t.binding=canvas_sync_bindings.binding)
        AND NOT EXISTS(SELECT 1 FROM canvas_sync_calendar e WHERE e.binding=canvas_sync_bindings.binding)))",
    )
    .bind(&token)
    .bind(now.timestamp() + 600)
    .bind(now.timestamp())
    .bind(binding.key())
    .bind(binding.epoch as i64)
    .bind(now.timestamp())
    .bind(force)
    .bind(now.timestamp())
    .bind(force)
    .bind(latest_slot(now))
    .bind(now.timestamp()-900)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok((changed.rows_affected() == 1).then_some(token))
}

pub async fn failed(
    pool: &SqlitePool,
    binding: &Binding,
    token: &str,
    now: i64,
    needs_login: bool,
) -> Result<(), String> {
    // Transport details may contain signed URLs or personal data; persist a fixed diagnostic.
    sqlx::query(
        "UPDATE canvas_sync_bindings SET lease=NULL,lease_until=0,retry_after=?,last_error=?,needs_login=?,last_slot=NULL
        WHERE binding=? AND epoch=? AND lease=?",
    )
    .bind(now + if needs_login { 1800 } else { 300 })
    .bind(if needs_login {"校园登录已失效，请重新连接"} else {"校园同步暂未完成，稍后重试"})
    .bind(needs_login)
    .bind(binding.key())
    .bind(binding.epoch as i64)
    .bind(token)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn require_login(pool: &SqlitePool, binding: &Binding) -> Result<(), String> {
    sqlx::query("UPDATE canvas_sync_bindings SET needs_login=1,last_error='校园登录已失效，请重新连接' WHERE binding=? AND epoch=?")
        .bind(binding.key()).bind(binding.epoch as i64).execute(pool).await.map_err(|e|e.to_string())?;
    Ok(())
}

fn local_time(value: &str) -> Result<String, String> {
    DateTime::parse_from_rfc3339(value)
        .map(|d| d.with_timezone(&Local).to_rfc3339())
        .map_err(|_| "校方日期缺少有效时区".into())
}

fn event_bounds(event: &Event, visible: bool) -> Result<(String, String, String), String> {
    if event.id == 0 {
        return Err("校方事件标识无效".into());
    }
    let context = if visible {
        let value = event.context_code.as_deref().ok_or("日历来源缺失")?;
        let (kind, id) = value.split_once('_').ok_or("日历来源无效")?;
        if !matches!(kind, "user" | "group" | "account")
            || id.parse::<u64>().ok().filter(|id| *id > 0).is_none()
        {
            return Err("日历来源无效".into());
        }
        value.to_string()
    } else {
        if event.course_id == 0 {
            return Err("课程标识缺失".into());
        }
        format!("course_{}", event.course_id)
    };
    if event.all_day {
        let start = NaiveDate::parse_from_str(
            event.all_day_date.as_deref().ok_or("全天日程缺少日期")?,
            "%Y-%m-%d",
        )
        .map_err(|_| "全天日期无效")?;
        let end = match event.end_date.as_deref() {
            Some(v) => NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(|_| "全天结束日期无效")?,
            None => start.succ_opt().ok_or("日期超出范围")?,
        };
        if end <= start {
            return Err("全天日程结束日期必须晚于开始日期".into());
        }
        Ok((context, start.to_string(), end.to_string()))
    } else {
        let start = local_time(event.start_at.as_deref().ok_or("日程开始时间缺失")?)?;
        let end = local_time(event.end_at.as_deref().ok_or("日程结束时间缺失")?)?;
        if DateTime::parse_from_rfc3339(&end).unwrap()
            <= DateTime::parse_from_rfc3339(&start).unwrap()
        {
            return Err("日程结束时间无效".into());
        }
        Ok((context, start, end))
    }
}

pub async fn apply(
    pool: &SqlitePool,
    binding: &Binding,
    token: &str,
    snapshot: &Snapshot,
    now: DateTime<FixedOffset>,
    current: impl Fn() -> Result<(), String>,
) -> Result<Changes, String> {
    if !snapshot.complete
        || snapshot.assignments.len() > 20000
        || snapshot.planner_items.len() > 20000
        || snapshot.events.len() + snapshot.visible_events.len() > 20000
        || snapshot.files.len() > 20000
    {
        return Err("学校同步结果不完整或过大".into());
    }
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    let initialized: Option<bool> = sqlx::query_scalar(
        "SELECT initialized FROM canvas_sync_bindings WHERE binding=? AND epoch=? AND lease=?",
    )
    .bind(binding.key())
    .bind(binding.epoch as i64)
    .bind(token)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let baseline = !initialized.ok_or("同步连接已变化")?;
    let mut changes = Changes {
        baseline,
        ..Default::default()
    };
    let mut seen = HashSet::new();
    let file_baselines: HashSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT course_id FROM canvas_sync_coverage WHERE binding=? AND files_baselined=1",
    )
    .bind(binding.key())
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .into_iter()
    .collect();
    let mut covered_files = HashSet::new();
    for course in &snapshot.courses {
        let id = course["id"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("课程标识无效")?;
        let coverage = snapshot.course_coverage.iter().find(|c| c.course_id == id);
        if (!snapshot.course_coverage.is_empty() && coverage.is_none())
            || coverage
                .is_some_and(|c| !c.assignments || c.unavailable_file_ids.len() > 1000)
        {
            return Err("课程同步覆盖不完整".into());
        }
        let files = coverage.map(|c| c.files).unwrap_or(true);
        if files {
            covered_files.insert(id);
        }
        sqlx::query("INSERT INTO canvas_sync_coverage(binding,course_id,files_complete,files_baselined,files_status,unavailable_file_ids) VALUES(?,?,?,?,?,?) ON CONFLICT(binding,course_id) DO UPDATE SET files_complete=excluded.files_complete,files_baselined=MAX(files_baselined,excluded.files_baselined),files_status=excluded.files_status,unavailable_file_ids=excluded.unavailable_file_ids")
            .bind(binding.key()).bind(id.to_string()).bind(files).bind(files).bind(coverage.and_then(|c|c.files_status).map(i64::from))
            .bind(serde_json::to_string(&coverage.map(|c|c.unavailable_file_ids.as_slice()).unwrap_or(&[])).map_err(|e|e.to_string())?)
            .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    }
    // A complete snapshot reaffirms the active set while retaining historical
    // rows, tasks, materials and identifiers for accounts that reconnect.
    sqlx::query("UPDATE canvas_sync_courses SET period='unconfirmed' WHERE binding=? AND period IN ('current','unknown')")
        .bind(binding.key()).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    for course in &snapshot.unavailable_courses {
        sqlx::query(
            "UPDATE canvas_sync_courses SET period='unavailable' WHERE binding=? AND remote_id=?",
        )
        .bind(binding.key())
        .bind(course.course_id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    for (period, courses) in [
        ("current", &snapshot.courses),
        ("unknown", &snapshot.unknown_courses),
    ] {
        for course in courses {
            let id = course["id"]
                .as_u64()
                .filter(|id| *id > 0)
                .ok_or("课程标识无效")?;
            sqlx::query("INSERT INTO canvas_sync_courses(binding,remote_id,name,period,metadata) VALUES(?,?,?,?,?) ON CONFLICT(binding,remote_id) DO UPDATE SET name=excluded.name,period=excluded.period,metadata=excluded.metadata")
                .bind(binding.key()).bind(id.to_string()).bind(course["name"].as_str().unwrap_or("课程"))
                .bind(period).bind(serde_json::json!({"term":course["term"],"start_at":course["start_at"],"end_at":course["end_at"]}).to_string())
                .execute(&mut *tx).await.map_err(|e|e.to_string())?;
        }
    }
    for assignment in &snapshot.assignments {
        if assignment.id == 0
            || assignment.course_id == 0
            || !seen.insert((assignment.course_id, assignment.id))
        {
            return Err("校方作业标识重复或无效".into());
        }
        changes.tasks += merge_task(&mut tx, binding, assignment, baseline, now).await?;
    }
    for item in &snapshot.planner_items {
        changes.tasks += merge_planner(&mut tx, binding, item, now).await?;
    }
    let mut event_ids = HashSet::new();
    for (visible, event) in snapshot
        .events
        .iter()
        .map(|e| (false, e))
        .chain(snapshot.visible_events.iter().map(|e| (true, e)))
    {
        let (context, start, end) = event_bounds(event, visible)?;
        let event_id = event.id.to_string();
        if !event_ids.insert((context.clone(), event_id.clone())) {
            return Err("校方日程标识重复，请稍后重试".into());
        }
        let place = event
            .location_name
            .as_deref()
            .map(str::trim)
            .filter(|place| !place.is_empty());
        let result = sqlx::query("INSERT INTO canvas_sync_calendar(binding,context_code,remote_id,title,starts_at,ends_at,location,all_day) VALUES(?,?,?,?,?,?,?,?)
            ON CONFLICT(binding,context_code,remote_id) DO UPDATE SET title=excluded.title,starts_at=excluded.starts_at,ends_at=excluded.ends_at,location=excluded.location,all_day=excluded.all_day
            WHERE title<>excluded.title OR starts_at<>excluded.starts_at OR ends_at<>excluded.ends_at OR location IS NOT excluded.location OR all_day<>excluded.all_day")
            .bind(binding.key()).bind(context).bind(event_id).bind(&event.title)
            .bind(start).bind(end).bind(place).bind(event.all_day).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        changes.events += result.rows_affected() as usize;
    }
    changes.events +=
        super::schedule::reconcile(&mut tx, binding, snapshot, &event_ids, now.date_naive())
            .await?;
    for file in &snapshot.files {
        if file.id == 0 || file.course_id == 0 {
            return Err("材料标识无效".into());
        }
        let course = snapshot
            .courses
            .iter()
            .find(|c| c["id"].as_u64() == Some(file.course_id));
        let course_name = course.and_then(|c| c["name"].as_str()).unwrap_or("课程");
        let revision =
            serde_json::to_string(&(&file.updated_at, file.size)).map_err(|e| e.to_string())?;
        let inserted = sqlx::query("INSERT OR IGNORE INTO canvas_sync_files(id,binding,course_id,remote_id,revision,name,category,course_name,size,silent) VALUES(?,?,?,?,?,?,?,?,?,?)")
            .bind(Uuid::new_v4().to_string()).bind(binding.key()).bind(file.course_id.to_string()).bind(file.id.to_string())
            .bind(&revision).bind(&file.display_name).bind(&file.category).bind(course_name).bind(file.size as i64)
            .bind(baseline || !file_baselines.contains(&file.course_id.to_string()) || !covered_files.contains(&file.course_id))
            .execute(&mut *tx).await.map_err(|e|e.to_string())?;
        changes.files += inserted.rows_affected() as usize;
        sqlx::query("UPDATE canvas_sync_files SET state='superseded' WHERE binding=? AND course_id=? AND remote_id=? AND revision<>? AND state<>'ready'")
            .bind(binding.key()).bind(file.course_id.to_string()).bind(file.id.to_string()).bind(&revision)
            .execute(&mut *tx).await.map_err(|e|e.to_string())?;
        for assignment in file
            .assignment_id
            .into_iter()
            .chain(file.assignment_ids.iter().copied())
        {
            sqlx::query("INSERT OR IGNORE INTO canvas_sync_file_assignments(file_id,assignment_id)
                SELECT id,? FROM canvas_sync_files WHERE binding=? AND course_id=? AND remote_id=? AND revision=?")
                .bind(assignment.to_string()).bind(binding.key()).bind(file.course_id.to_string())
                .bind(file.id.to_string()).bind(&revision).execute(&mut *tx).await.map_err(|e|e.to_string())?;
        }
        for event in file
            .event_id
            .into_iter()
            .chain(file.event_ids.iter().copied())
        {
            sqlx::query("INSERT OR IGNORE INTO canvas_sync_file_events(file_id,event_id) SELECT id,? FROM canvas_sync_files WHERE binding=? AND course_id=? AND remote_id=? AND revision=?")
                .bind(event.to_string()).bind(binding.key()).bind(file.course_id.to_string()).bind(file.id.to_string()).bind(&revision)
                .execute(&mut *tx).await.map_err(|e|e.to_string())?;
        }
        if file.assignment_id.is_some()
            || file.event_id.is_some()
            || !file.assignment_ids.is_empty()
            || !file.event_ids.is_empty()
        {
            sqlx::query("UPDATE canvas_sync_files SET category=? WHERE binding=? AND course_id=? AND remote_id=? AND revision=? AND path IS NULL")
                .bind(if file.assignment_id.is_some() || !file.assignment_ids.is_empty(){"assignment"}else{"event"}).bind(binding.key()).bind(file.course_id.to_string()).bind(file.id.to_string()).bind(&revision)
                .execute(&mut *tx).await.map_err(|e|e.to_string())?;
        }
    }
    current()?;
    let slot = latest_slot(now);
    sqlx::query("UPDATE canvas_sync_bindings SET initialized=1,sync_version=4,needs_login=0,empty_retry_slot=CASE WHEN last_slot=? THEN ? ELSE NULL END,last_slot=?,lease=NULL,lease_until=0,retry_after=0,last_error=NULL,last_success=?
        WHERE binding=? AND epoch=? AND lease=?")
        .bind(&slot).bind(&slot).bind(&slot).bind(now.timestamp()).bind(binding.key()).bind(binding.epoch as i64).bind(token)
        .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(changes)
}

async fn merge_planner(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &Binding,
    item: &PlannerItem,
    now: DateTime<FixedOffset>,
) -> Result<usize, String> {
    // Assignment copies already belong to the assignment importer. School
    // calendar events are projected separately with their real start/end times.
    if item.id == 0
        || item.assignment_id.is_some()
        || !matches!(
            item.kind.as_str(),
            "planner_note"
                | "quiz"
                | "discussion_topic"
                | "wiki_page"
                | "assessment_request"
                | "sub_assignment"
        )
    {
        return Ok(0);
    }
    let Some(deadline) = item.due_at.as_deref().and_then(|raw| local_time(raw).ok()) else {
        return Ok(0);
    };
    let Some(at) = DateTime::parse_from_rfc3339(&deadline).ok() else {
        return Ok(0);
    };
    let title = item.title.trim();
    if at < now || title.is_empty() {
        return Ok(0);
    }
    let remote = serde_json::json!([item.kind, item.course_id, item.id]).to_string();
    let previous: Option<(String, String, String)> = sqlx::query_as(
        "SELECT task_id,title,due_at FROM canvas_sync_planner WHERE binding=? AND planner_key=?",
    )
    .bind(binding.key())
    .bind(&remote)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    if let Some((id, old_title, old_due)) = previous {
        let changed=sqlx::query("UPDATE tasks SET title=CASE WHEN title=? THEN ? ELSE title END,deadline=CASE WHEN deadline=? THEN ? ELSE deadline END WHERE id=? AND status<>'done' AND ((title=? AND title<>?) OR (deadline=? AND deadline<>?))")
            .bind(&old_title).bind(title).bind(&old_due).bind(&deadline).bind(id).bind(&old_title).bind(title).bind(&old_due).bind(&deadline)
            .execute(&mut **tx).await.map_err(|e|e.to_string())?.rows_affected();
        sqlx::query(
            "UPDATE canvas_sync_planner SET title=?,due_at=? WHERE binding=? AND planner_key=?",
        )
        .bind(title)
        .bind(&deadline)
        .bind(binding.key())
        .bind(remote)
        .execute(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
        return Ok(changed as usize);
    }
    let task = crate::task_engine::create_task_tx(
        tx,
        crate::models::CreateTaskInput {
            title: title.into(),
            notes: None,
            form: "side_quest".into(),
            importance: None,
            urgency: None,
            deadline: Some(deadline.clone()),
            time_kind: Some("deadline".into()),
            estimated_min: None,
            parent_id: None,
            recurrence: None,
            recur_days: None,
            icon: None,
        },
    )
    .await?;
    sqlx::query("INSERT INTO canvas_sync_planner(binding,planner_key,course_id,task_id,due_at,title) VALUES(?,?,?,?,?,?)")
        .bind(binding.key()).bind(remote).bind(item.course_id.map(|id|id.to_string())).bind(task.id).bind(deadline).bind(title)
        .execute(&mut **tx).await.map_err(|e|e.to_string())?;
    Ok(1)
}

async fn merge_task(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &Binding,
    item: &Assignment,
    baseline: bool,
    now: DateTime<FixedOffset>,
) -> Result<usize, String> {
    let key = binding.key();
    let deadline = item.due_at.as_deref().map(local_time).transpose()?;
    let submitted = item.submitted_at.is_some()
        || matches!(item.workflow_state.as_deref(), Some("submitted" | "graded"));
    let previous: Option<(Option<String>,String,Option<String>,bool)> =
        sqlx::query_as("SELECT task_id,title,deadline,submitted FROM canvas_sync_tasks WHERE binding=? AND course_id=? AND remote_id=?")
        .bind(&key).bind(item.course_id.to_string()).bind(item.id.to_string()).fetch_optional(&mut **tx).await.map_err(|e|e.to_string())?;
    let mut changed = 0;
    let task_id = if let Some((id, old_title, old_deadline, _)) = &previous {
        if let Some(id) = id {
            let updated=sqlx::query("UPDATE tasks SET title=CASE WHEN title=? THEN ? ELSE title END,
                deadline=CASE WHEN deadline IS ? THEN ? ELSE deadline END WHERE id=? AND status<>'done'
                AND ((title=? AND title<>?) OR (deadline IS ? AND deadline IS NOT ?))")
                .bind(old_title).bind(&item.title).bind(old_deadline).bind(&deadline).bind(id)
                .bind(old_title).bind(&item.title).bind(old_deadline).bind(&deadline)
                .execute(&mut **tx).await.map_err(|e|e.to_string())?;
            changed += updated.rows_affected() as usize;
        }
        id.clone()
    } else if submitted {
        None
    } else {
        let task = crate::task_engine::create_task_tx(
            tx,
            crate::models::CreateTaskInput {
                title: item.title.clone(),
                notes: Some(format!(
                    "{}/courses/{}/assignments/{}",
                    binding.source, item.course_id, item.id
                )),
                form: "side_quest".into(),
                importance: None,
                urgency: None,
                deadline: deadline.clone(),
                time_kind: Some("deadline".into()),
                estimated_min: None,
                parent_id: None,
                recurrence: None,
                recur_days: None,
                icon: None,
            },
        )
        .await?;
        changed += 1;
        if !baseline {
            notice(
                tx,
                binding,
                "new_assignment",
                &format!("assignment/{}/{}", item.course_id, item.id),
                &item.title,
                Some(&task.id),
                Some(item.course_id),
                &[],
                now.timestamp(),
            )
            .await?;
        }
        Some(task.id)
    };
    sqlx::query("INSERT INTO canvas_sync_tasks(binding,course_id,remote_id,task_id,title,deadline,submitted) VALUES(?,?,?,?,?,?,?)
        ON CONFLICT(binding,course_id,remote_id) DO UPDATE SET title=excluded.title,deadline=excluded.deadline,submitted=excluded.submitted")
        .bind(&key).bind(item.course_id.to_string()).bind(item.id.to_string()).bind(&task_id).bind(&item.title)
        .bind(&deadline).bind(submitted).execute(&mut **tx).await.map_err(|e|e.to_string())?;
    // Withdraw stale deadlines and suppress a second notice for newly discovered work.
    sqlx::query("UPDATE canvas_sync_notices SET acknowledged=1 WHERE binding=? AND task_id IS ? AND kind='due_soon' AND id<>?")
        .bind(&key).bind(&task_id).bind(serde_json::to_string(&(key.clone(),format!("due/{}/{}/{}",item.course_id,item.id,deadline.as_deref().unwrap_or("")))).unwrap())
        .execute(&mut **tx).await.map_err(|e|e.to_string())?;
    if !baseline && !submitted && previous.is_some() {
        if let (Some(id), Some(due)) = (&task_id, &deadline) {
            let remain = DateTime::parse_from_rfc3339(due).unwrap().timestamp() - now.timestamp();
            let open:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND status NOT IN ('done','shelved'))")
                .bind(id).fetch_one(&mut **tx).await.map_err(|e|e.to_string())?;
            if open && (0..=86400).contains(&remain) {
                notice(
                    tx,
                    binding,
                    "due_soon",
                    &format!("due/{}/{}/{}", item.course_id, item.id, due),
                    &item.title,
                    Some(id),
                    Some(item.course_id),
                    &[],
                    now.timestamp(),
                )
                .await?;
                sqlx::query("UPDATE canvas_sync_notices SET expires_at=? WHERE binding=? AND task_id=? AND kind='due_soon'")
                    .bind(now.timestamp()+remain).bind(&key).bind(id).execute(&mut **tx).await.map_err(|e|e.to_string())?;
            }
        }
    }
    Ok(changed)
}

pub async fn notice(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &Binding,
    kind: &str,
    identity: &str,
    title: &str,
    task: Option<&str>,
    course: Option<u64>,
    paths: &[String],
    now: i64,
) -> Result<(), String> {
    let id = serde_json::to_string(&(binding.key(), identity)).map_err(|e| e.to_string())?;
    sqlx::query("INSERT OR IGNORE INTO canvas_sync_notices(id,binding,kind,title,task_id,course_id,paths,created_at) VALUES(?,?,?,?,?,?,?,?)")
        .bind(id).bind(binding.key()).bind(kind).bind(title).bind(task).bind(course.map(|v|v.to_string()))
        .bind(serde_json::to_string(paths).map_err(|e|e.to_string())?).bind(now)
        .execute(&mut **tx).await.map_err(|e|e.to_string())?;
    Ok(())
}

pub async fn pending_notices(pool: &SqlitePool, binding: &Binding) -> Result<Vec<Notice>, String> {
    let rows:Vec<(String,String,String,Option<String>,Option<String>,String)>=sqlx::query_as("SELECT n.id,n.kind,n.title,n.task_id,n.course_id,n.paths FROM canvas_sync_notices n
        WHERE n.binding=? AND acknowledged=0 AND (expires_at IS NULL OR expires_at>=strftime('%s','now')) AND (n.task_id IS NULL OR EXISTS(
        SELECT 1 FROM tasks t JOIN canvas_sync_tasks c ON c.task_id=t.id
        WHERE t.id=n.task_id AND t.status NOT IN ('done','shelved') AND c.submitted=0))
        ORDER BY created_at,id LIMIT 100")
        .bind(binding.key()).fetch_all(pool).await.map_err(|e|e.to_string())?;
    rows.into_iter()
        .map(|(id, kind, title, task_id, course_id, paths)| {
            Ok(Notice {
                id,
                kind,
                title,
                task_id,
                course_id,
                paths: serde_json::from_str(&paths).map_err(|_| "材料路径记录无效")?,
            })
        })
        .collect()
}

pub async fn calendar_items(
    pool: &SqlitePool,
    date: NaiveDate,
) -> Result<Vec<crate::models::CalendarCourseItem>, String> {
    Ok(calendar_range(pool, date, date)
        .await?
        .remove(&date.to_string())
        .unwrap_or_default())
}

/// Date-bound projection, never inserted into weekly course templates. End date is inclusive.
pub async fn calendar_range(
    pool: &SqlitePool,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<std::collections::HashMap<String, Vec<crate::models::CalendarCourseItem>>, String> {
    calendar_range_for(pool, from, to, None).await
}

pub async fn calendar_range_for(
    pool: &SqlitePool,
    from: NaiveDate,
    to: NaiveDate,
    binding: Option<&str>,
) -> Result<std::collections::HashMap<String, Vec<crate::models::CalendarCourseItem>>, String> {
    use chrono::Timelike;
    let mut result =
        std::collections::HashMap::<String, Vec<crate::models::CalendarCourseItem>>::new();
    if crate::product::OFFICE {
        return Ok(result);
    }
    if to < from || (to - from).num_days() > 366 {
        return Err("日程查询范围过大".into());
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='canvas_sync_calendar')",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    if !exists {
        return Ok(result);
    }
    let rows:Vec<(String,String,String,String,String,String,Option<String>,bool)>=sqlx::query_as(
        "SELECT e.binding,context_code,remote_id,title,starts_at,ends_at,location,all_day FROM canvas_sync_calendar e
        WHERE e.binding=COALESCE(?,(SELECT binding FROM canvas_sync_active WHERE id=1))
        AND NOT EXISTS(SELECT 1 FROM canvas_sync_schedule_preferences p WHERE p.binding=e.binding AND p.enabled=0)
        AND NOT EXISTS(SELECT 1 FROM canvas_sync_schedule_hidden h WHERE h.binding=e.binding AND h.context_code=e.context_code AND h.remote_id=e.remote_id)
        AND NOT EXISTS(SELECT 1 FROM canvas_sync_calendar_retired r WHERE r.binding=e.binding AND r.context_code=e.context_code AND r.remote_id=e.remote_id)
        AND substr(starts_at,1,10)<=? AND substr(ends_at,1,10)>=?")
        .bind(binding)
        .bind(to.checked_add_signed(chrono::Duration::days(2)).unwrap_or(to).to_string())
        .bind(from.checked_sub_signed(chrono::Duration::days(2)).unwrap_or(from).to_string()).fetch_all(pool).await.map_err(|e|e.to_string())?;
    for (binding, context, remote, title, start, end, location, all_day) in rows {
        let id = format!(
            "canvas:{}",
            serde_json::to_string(&(&binding, &context, &remote)).unwrap()
        );
        let item = |start_time, end_time| crate::models::CalendarCourseItem {
            id: id.clone(),
            name: title.clone(),
            color: None,
            start_time,
            end_time,
            location: location.clone(),
            all_day,
            source: Some("canvas_calendar".into()),
            context_code: Some(context.clone()),
        };
        if all_day {
            let start =
                NaiveDate::parse_from_str(&start, "%Y-%m-%d").map_err(|_| "全天日期无效")?;
            let end = NaiveDate::parse_from_str(&end, "%Y-%m-%d").map_err(|_| "全天日期无效")?;
            let mut date = start.max(from);
            while date <= to && date < end {
                result
                    .entry(date.to_string())
                    .or_default()
                    .push(item(String::new(), String::new()));
                let Some(next) = date.succ_opt() else { break };
                date = next;
            }
            continue;
        }
        let start = DateTime::parse_from_rfc3339(&start)
            .map_err(|_| "已存日程时间无效")?
            .with_timezone(&Local);
        let end = DateTime::parse_from_rfc3339(&end)
            .map_err(|_| "已存日程时间无效")?
            .with_timezone(&Local);
        let mut date = start.date_naive().max(from);
        while date <= to && date <= end.date_naive() {
            let start_time = if date == start.date_naive() {
                format!("{:02}:{:02}", start.hour(), start.minute())
            } else {
                "00:00".into()
            };
            let end_time = if date == end.date_naive() {
                format!("{:02}:{:02}", end.hour(), end.minute())
            } else {
                "24:00".into()
            };
            if start_time < end_time {
                result
                    .entry(date.to_string())
                    .or_default()
                    .push(item(start_time, end_time));
            }
            date = match date.succ_opt() {
                Some(v) => v,
                None => break,
            };
        }
    }
    Ok(result)
}
