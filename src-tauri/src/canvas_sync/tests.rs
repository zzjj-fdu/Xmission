use super::*;
use chrono::NaiveDate;
use serde_json::json;

fn now() -> DateTime<FixedOffset> {
    chrono::Local::now().fixed_offset()
}
fn binding(account: u64) -> Binding {
    Binding {
        source: "https://canvas.example.edu".into(),
        account_id: account,
        epoch: 1,
    }
}
fn snapshot(count: u64) -> Snapshot {
    let due = (now() + chrono::Duration::hours(10)).to_rfc3339();
    serde_json::from_value(json!({"complete":true,"courses":[{"id":1,"name":"Synthetic course"}],
        "assignments":(1..=count).map(|id|json!({"id":id,"course_id":1,"title":format!("Synthetic {id}"),"due_at":due,"workflow_state":null})).collect::<Vec<_>>(),
        "events":[],"files":[]})).unwrap()
}
#[tokio::test]
async fn unavailable_calendar_does_not_discard_assignments() {
    let fixture=Fixture::new().await;
    let mut data=snapshot(2);
    data.course_coverage=serde_json::from_value(json!([{"course_id":1,"assignments":true,"events":false,"files":false}])).unwrap();
    apply(&fixture.pool,&binding(75),&data).await;
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM canvas_sync_tasks").fetch_one(&fixture.pool).await.unwrap();
    assert_eq!(count,2);
    fixture.finish().await;
}
struct Fixture {
    pool: SqlitePool,
    root: std::path::PathBuf,
}
impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "xmission-canvas-synthetic-{}",
            uuid::Uuid::new_v4()
        ));
        let pool = crate::db::init_pool(&root).await.unwrap();
        init(&pool).await.unwrap();
        Self { pool, root }
    }
    async fn finish(self) {
        self.pool.close().await;
        assert!(self
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("xmission-canvas-synthetic-"));
        for attempt in 0..100 {
            match std::fs::remove_dir_all(&self.root) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) if attempt == 99 => panic!("synthetic database cleanup failed: {error}"),
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
            }
        }
    }
}
async fn apply(pool: &SqlitePool, b: &Binding, s: &Snapshot) -> Changes {
    store::activate(pool, b).await.unwrap();
    let token = store::claim(pool, b, now(), true).await.unwrap().unwrap();
    store::apply(pool, b, &token, s, now(), || Ok(()))
        .await
        .unwrap()
}
async fn count(pool: &SqlitePool, table: &str) -> i64 {
    assert!(matches!(
        table,
        "tasks"
            | "canvas_sync_tasks"
            | "canvas_sync_files"
            | "canvas_sync_notices"
            | "canvas_sync_events"
            | "canvas_sync_file_assignments"
            | "canvas_sync_file_events"
    ));
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn outstanding_assignments_get_independent_folders_and_share_delivered_bytes() {
    let fixture = Fixture::new().await;
    let account = binding(44);
    let mut data = snapshot(3);
    data.assignments[2].submitted_at = Some(now().to_rfc3339());
    data.files=serde_json::from_value(json!([
        {"id":88,"course_id":1,"display_name":"instructions.pdf","size":4,"updated_at":"v1","category":"assignment","assignment_ids":[1,2]}
    ])).unwrap();
    apply(&fixture.pool, &account, &data).await;
    let desktop = fixture.root.join("Desktop");
    let counts =
        files::ensure_assignment_directories(&fixture.pool, &account, &desktop, &|| Ok(()))
            .await
            .unwrap();
    assert_eq!(counts, (2, 0));
    let directories:Vec<(String,String)>=sqlx::query_as("SELECT course_label,assignment_label FROM canvas_sync_assignment_dirs ORDER BY assignment_id")
        .fetch_all(&fixture.pool).await.unwrap();
    let file = files::list(&fixture.pool, &account)
        .await
        .unwrap()
        .remove(0);
    let legacy = desktop
        .join("小狐狸")
        .join("legacy")
        .join("instructions.pdf");
    files::publish(&legacy, b"data", &|| Ok(())).unwrap();
    sqlx::query("UPDATE canvas_sync_files SET path=?,state='ready' WHERE id=?")
        .bind(legacy.to_string_lossy().as_ref())
        .bind(&file.id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let meta =
        json!({"id":88,"course_id":1,"display_name":"instructions.pdf","size":4,"updated_at":"v1"});
    let first = files::save_remote(
        &fixture.pool,
        &account,
        1,
        88,
        &meta,
        b"data",
        &desktop,
        &|| Ok(()),
    )
    .await
    .unwrap();
    let path = std::path::PathBuf::from(first["paths"][0].as_str().unwrap());
    assert_eq!(
        path.parent().unwrap().file_name().unwrap(),
        directories[0].1.as_str()
    );
    let sibling = path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(&directories[1].1)
        .join(path.file_name().unwrap());
    assert_eq!(std::fs::read(&sibling).unwrap(), b"data");
    assert_eq!(std::fs::read(&legacy).unwrap(), b"data");
    let second = files::save_remote(
        &fixture.pool,
        &account,
        1,
        88,
        &meta,
        b"data",
        &desktop,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(first["paths"], second["paths"]);
    assert_eq!(
        std::fs::read_dir(sibling.parent().unwrap())
            .unwrap()
            .count(),
        1
    );
    assert_eq!(count(&fixture.pool, "canvas_sync_files").await, 1);
    fixture.finish().await;
}

#[tokio::test]
async fn malformed_attachment_is_ignored_and_future_planner_is_merged_once() {
    let fixture = Fixture::new().await;
    let account = binding(45);
    let due = (now() + chrono::Duration::days(4)).to_rfc3339();
    let data:Snapshot=serde_json::from_value(json!({"complete":true,"courses":[{"id":1,"name":"合成课"}],
        "assignments":[{"id":1,"course_id":1,"title":"合成作业","due_at":due}],
        "plannerItems":[{"id":19,"kind":"planner_note","course_id":null,"title":"合成未来计划","due_at":due},
                        {"id":28,"kind":"quiz","course_id":1,"title":"作业的重复入口","due_at":due,"assignment_id":1}],
        "events":[],"files":[{"id":80,"course_id":1,"display_name":null,"size":null},
                             {"id":81,"course_id":1,"display_name":"other.pdf","size":3,"category":"course"}]
    })).unwrap();
    assert_eq!(data.files.len(), 1);
    assert_eq!(apply(&fixture.pool, &account, &data).await.tasks, 2);
    assert_eq!(apply(&fixture.pool, &account, &data).await.tasks, 0);
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM tasks ORDER BY title")
        .fetch_all(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(titles, vec!["合成作业", "合成未来计划"]);
    assert_eq!(count(&fixture.pool, "canvas_sync_files").await, 1);
    fixture.finish().await;
}

#[tokio::test]
async fn expired_session_retries_after_a_cooldown_and_relink_resumes_immediately() {
    let fixture = Fixture::new().await;
    let mut account = binding(46);
    let time = now();
    store::activate(&fixture.pool, &account).await.unwrap();
    let lease = store::claim(&fixture.pool, &account, time, false)
        .await
        .unwrap()
        .unwrap();
    store::failed(&fixture.pool, &account, &lease, time.timestamp(), false)
        .await
        .unwrap();
    assert!(store::claim(
        &fixture.pool,
        &account,
        time + chrono::Duration::seconds(299),
        false
    )
    .await
    .unwrap()
    .is_none());
    let retry = time + chrono::Duration::seconds(301);
    let lease = store::claim(&fixture.pool, &account, retry, false)
        .await
        .unwrap()
        .unwrap();
    store::failed(&fixture.pool, &account, &lease, retry.timestamp(), true)
        .await
        .unwrap();
    assert!(store::claim(
        &fixture.pool,
        &account,
        retry + chrono::Duration::minutes(29),
        false
    )
    .await
    .unwrap()
    .is_none());
    let recovered_at = retry + chrono::Duration::minutes(30);
    let probe = store::claim(&fixture.pool, &account, recovered_at, false)
        .await.unwrap().expect("a saved school session is rechecked automatically");
    store::failed(&fixture.pool, &account, &probe, recovered_at.timestamp(), true)
        .await.unwrap();
    account.epoch += 1;
    store::activate(&fixture.pool, &account).await.unwrap();
    assert!(store::claim(&fixture.pool, &account, retry, false)
        .await
        .unwrap()
        .is_some());
    assert!(runtime::session_failed(
        "CANVAS_LOGIN_REQUIRED: 请重新登录校园账号"
    ));
    assert!(!runtime::session_failed(
        "CANVAS_ACCESS_DENIED: 校方未开放此项权限"
    ));
    assert!(!runtime::session_failed(
        "CANVAS_UPSTREAM_UNAVAILABLE: 校方服务暂不可用，请稍后重试"
    ));
    fixture.finish().await;
}

#[tokio::test]
async fn a_partially_unavailable_course_keeps_cached_tasks_and_projects_healthy_course() {
    let fixture = Fixture::new().await;
    let account = binding(47);
    let previous = snapshot(1);
    apply(&fixture.pool, &account, &previous).await;
    let mut next = snapshot(1);
    next.courses = vec![json!({"id":2,"name":"Healthy course"})];
    next.assignments[0].course_id = 2;
    next.unavailable_courses = vec![UnavailableCourse { course_id: 1 }];
    let upcoming = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    next.events=serde_json::from_value(json!([
       {"id":70,"course_id":2,"title":"Upcoming course event","all_day":true,"all_day_date":upcoming.to_string()}
    ])).unwrap();
    apply(&fixture.pool, &account, &next).await;
    assert_eq!(count(&fixture.pool, "tasks").await, 2);
    let scopes: Vec<String> =
        sqlx::query_scalar("SELECT period FROM canvas_sync_courses ORDER BY remote_id")
            .fetch_all(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(scopes, vec!["unavailable", "current"]);
    assert_eq!(
        calendar_items(&fixture.pool, upcoming).await.unwrap()[0].name,
        "Upcoming course event"
    );
    next.courses.clear();
    next.assignments.clear();
    next.events.clear();
    next.unavailable_courses
        .push(UnavailableCourse { course_id: 2 });
    apply(&fixture.pool, &account, &next).await;
    assert_eq!(count(&fixture.pool, "tasks").await, 2);
    assert_eq!(
        calendar_items(&fixture.pool, upcoming).await.unwrap().len(),
        1
    );
    fixture.finish().await;
}

#[tokio::test]
async fn authoritative_calendar_retires_only_covered_events_and_replaces_old_location() {
    let fixture = Fixture::new().await;
    let account = binding(61);
    let first_day = chrono::Local::now().date_naive() + chrono::Duration::days(7);
    let last_day = first_day + chrono::Duration::days(1);
    let later = last_day + chrono::Duration::days(1);
    let mut data = snapshot(0);
    data.active_course_ids = Some(vec![1]);
    data.course_coverage = serde_json::from_value(
        json!([{"course_id":1,"assignments":true,"events":true,"files":true}]),
    )
    .unwrap();
    data.event_coverage=serde_json::from_value(json!([{"course_id":1,"start":first_day.to_string(),"end":last_day.to_string(),"basis":"official_term_dates"}])).unwrap();
    data.events=serde_json::from_value(json!([
        {"id":11,"course_id":1,"title":"Cancelled class","location_name":"Room A","all_day":true,"all_day_date":first_day.to_string()},
        {"id":12,"course_id":1,"title":"Changed room","location_name":"Room B","all_day":true,"all_day_date":last_day.to_string()},
        {"id":13,"course_id":1,"title":"Outside checked range","all_day":true,"all_day_date":later.to_string()}
    ])).unwrap();
    apply(&fixture.pool, &account, &data).await;
    let mut partial = data.clone();
    partial.events.clear();
    partial.event_coverage.clear();
    partial.unavailable_courses = vec![UnavailableCourse { course_id: 1 }];
    partial.courses.clear();
    partial.course_coverage.clear();
    assert_eq!(apply(&fixture.pool, &account, &partial).await.events, 0);
    assert_eq!(
        calendar_items(&fixture.pool, first_day)
            .await
            .unwrap()
            .len(),
        1
    );
    data.events.retain(|event| event.id == 12);
    data.events[0].location_name = Some(" ".into());
    assert_eq!(apply(&fixture.pool, &account, &data).await.events, 2);
    assert!(calendar_items(&fixture.pool, first_day)
        .await
        .unwrap()
        .is_empty());
    assert!(calendar_items(&fixture.pool, last_day).await.unwrap()[0]
        .location
        .is_none());
    assert_eq!(calendar_items(&fixture.pool, later).await.unwrap().len(), 1);
    assert_eq!(apply(&fixture.pool, &account, &data).await.events, 0);
    init(&fixture.pool).await.unwrap();
    assert!(calendar_items(&fixture.pool, first_day)
        .await
        .unwrap()
        .is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn confirmed_withdrawal_removes_future_projection_and_protects_manual_courses() {
    let fixture = Fixture::new().await;
    let account = binding(62);
    let future = chrono::Local::now().date_naive() + chrono::Duration::days(3);
    let past = future - chrono::Duration::days(10);
    let mut data = snapshot(0);
    data.active_course_ids = Some(vec![1]);
    data.events=serde_json::from_value(json!([
        {"id":1,"course_id":1,"title":"Done term history","all_day":true,"all_day_date":past.to_string()},
        {"id":2,"course_id":1,"title":"Withdrawn class","all_day":true,"all_day_date":future.to_string()}
    ])).unwrap();
    apply(&fixture.pool, &account, &data).await;
    sqlx::query("INSERT INTO courses(id,name,location,created_at) VALUES('manual-test','Withdrawn class','Manual room',?)")
        .bind(now().to_rfc3339()).execute(&fixture.pool).await.unwrap();
    let mut absence = snapshot(0);
    absence.courses.clear();
    apply(&fixture.pool, &account, &absence).await;
    assert_eq!(
        calendar_items(&fixture.pool, future).await.unwrap().len(),
        1
    );
    absence.active_course_ids = Some(vec![]);
    assert_eq!(apply(&fixture.pool, &account, &absence).await.events, 1);
    assert!(calendar_items(&fixture.pool, future)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(calendar_items(&fixture.pool, past).await.unwrap().len(), 1);
    let manual = crate::course::fetch_all_courses(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(manual[0].location.as_deref(), Some("Manual room"));
    apply(&fixture.pool, &account, &data).await;
    assert_eq!(
        calendar_items(&fixture.pool, future).await.unwrap().len(),
        1
    );
    fixture.finish().await;
}

#[tokio::test]
async fn schedule_review_hides_only_owned_projection_and_survives_refresh() {
    let fixture = Fixture::new().await;
    let account = binding(63);
    let future = chrono::Local::now().date_naive() + chrono::Duration::days(3);
    let mut data = snapshot(0);
    data.events=serde_json::from_value(json!([{"id":1,"course_id":1,"title":"School event","all_day":true,"all_day_date":future.to_string()}])).unwrap();
    apply(&fixture.pool, &account, &data).await;
    let id = calendar_items(&fixture.pool, future)
        .await
        .unwrap()
        .remove(0)
        .id;
    assert!(
        schedule::set_hidden(&fixture.pool, &binding(64), &id, || Ok(()))
            .await
            .is_err()
    );
    schedule::set_hidden(&fixture.pool, &account, &id, || Ok(()))
        .await
        .unwrap();
    apply(&fixture.pool, &account, &data).await;
    assert!(calendar_items(&fixture.pool, future)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        schedule::review(&fixture.pool, &account).await.unwrap()["hiddenCount"],
        1
    );
    schedule::set_enabled(&fixture.pool, &account, false, || Ok(()))
        .await
        .unwrap();
    schedule::restore_hidden(&fixture.pool, &account, || Ok(()))
        .await
        .unwrap();
    assert!(calendar_items(&fixture.pool, future)
        .await
        .unwrap()
        .is_empty());
    schedule::set_enabled(&fixture.pool, &account, true, || Ok(()))
        .await
        .unwrap();
    assert_eq!(
        calendar_items(&fixture.pool, future).await.unwrap().len(),
        1
    );
    fixture.finish().await;
}

#[tokio::test]
async fn existing_empty_slot_rechecks_once_and_new_binding_epoch_rechecks_immediately() {
    let fixture = Fixture::new().await;
    let mut account = binding(41);
    let at = DateTime::parse_from_rfc3339("2026-12-01T08:00:00+08:00").unwrap();
    let empty = snapshot(0);
    store::activate(&fixture.pool, &account).await.unwrap();
    let lease = store::claim(&fixture.pool, &account, at, false)
        .await
        .unwrap()
        .unwrap();
    store::apply(&fixture.pool, &account, &lease, &empty, at, || Ok(()))
        .await
        .unwrap();
    assert!(store::claim(
        &fixture.pool,
        &account,
        at + chrono::Duration::minutes(14),
        false
    )
    .await
    .unwrap()
    .is_none());
    let retry = at + chrono::Duration::minutes(15);
    let lease = store::claim(&fixture.pool, &account, retry, false)
        .await
        .unwrap()
        .unwrap();
    let changes = store::apply(&fixture.pool, &account, &lease, &empty, retry, || Ok(()))
        .await
        .unwrap();
    assert!(!changes.baseline);
    assert!(store::claim(
        &fixture.pool,
        &account,
        at + chrono::Duration::hours(1),
        false
    )
    .await
    .unwrap()
    .is_none());
    // A prior release marked this slot complete before it supported visible calendars.
    sqlx::query("UPDATE canvas_sync_bindings SET sync_version=0")
        .execute(&fixture.pool)
        .await
        .unwrap();
    let lease = store::claim(&fixture.pool, &account, retry, false)
        .await
        .unwrap()
        .unwrap();
    store::apply(&fixture.pool, &account, &lease, &empty, retry, || Ok(()))
        .await
        .unwrap();
    account.epoch += 1;
    store::activate(&fixture.pool, &account).await.unwrap();
    assert!(store::claim(&fixture.pool, &account, retry, false)
        .await
        .unwrap()
        .is_some());
    fixture.finish().await;
}

#[tokio::test]
async fn unknown_courses_and_visible_multiday_events_project_without_weekly_slots() {
    let fixture = Fixture::new().await;
    let account = binding(41);
    let mut snapshot = snapshot(0);
    snapshot.unknown_courses = snapshot.courses.clone();
    snapshot.events=serde_json::from_value(json!([
        {"id":7,"course_id":1,"title":"Course all day","all_day":true,"all_day_date":"2026-12-01","end_date":"2026-12-04"}
    ])).unwrap();
    snapshot.visible_events=serde_json::from_value(json!([
        {"id":7,"context_code":"account_20","title":"School all day","all_day":true,"all_day_date":"2026-12-02"},
        {"id":7,"context_code":"group_20","title":"Group all day","all_day":true,"all_day_date":"2026-12-02"}
    ])).unwrap();
    let result = apply(&fixture.pool, &account, &snapshot).await;
    assert_eq!(result.events, 3);
    assert_eq!(apply(&fixture.pool, &account, &snapshot).await.events, 0);
    let date = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
    let row = calendar_items(&fixture.pool, date).await.unwrap();
    assert_eq!(row.len(), 3);
    assert!(row
        .iter()
        .all(|item| item.all_day && item.start_time.is_empty()));
    assert_eq!(
        row.iter()
            .map(|item| &item.id)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    assert_eq!(
        calendar_items(&fixture.pool, date.succ_opt().unwrap())
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        calendar_items(&fixture.pool, date + chrono::Duration::days(2))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(crate::course::courses_on_date(&fixture.pool, date)
        .await
        .unwrap()
        .is_empty());
    let period: String =
        sqlx::query_scalar("SELECT period FROM canvas_sync_courses WHERE remote_id='1'")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(period, "unknown");
    store::activate(&fixture.pool, &binding(42)).await.unwrap();
    assert!(calendar_items(&fixture.pool, date)
        .await
        .unwrap()
        .is_empty());
    assert!(
        store::calendar_range_for(&fixture.pool, date, date, Some(&account.key()))
            .await
            .unwrap()
            .contains_key(&date.to_string())
    );
    fixture.finish().await;
}

#[tokio::test]
async fn folder_is_created_even_without_any_material_and_cannot_replace_existing_file() {
    let fixture = Fixture::new().await;
    let desktop = fixture.root.join("Empty Desktop");
    assert!(files::materials_directory(&desktop, false).is_err());
    assert!(!desktop.exists());
    let folder = files::materials_directory(&desktop, true).unwrap();
    assert_eq!(folder, desktop.join("小狐狸"));
    assert!(folder.is_dir());
    assert_eq!(files::materials_directory(&desktop, true).unwrap(), folder);
    let blocked = fixture.root.join("Blocked Desktop");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("小狐狸"), b"keep").unwrap();
    assert!(files::materials_directory(&blocked, true).is_err());
    assert_eq!(std::fs::read(blocked.join("小狐狸")).unwrap(), b"keep");
    fixture.finish().await;
}

#[test]
fn slots_merge_sleep_and_restart_without_replaying_each_missed_run() {
    for (time, slot) in [
        ("2026-12-01T07:59:59+08:00", "2026-11-30T18:00"),
        ("2026-12-01T08:00:00+08:00", "2026-12-01T08:00"),
        ("2026-12-01T12:00:00+08:00", "2026-12-01T12:00"),
        ("2026-12-03T23:00:00+08:00", "2026-12-03T18:00"),
    ] {
        assert_eq!(
            latest_slot(DateTime::parse_from_rfc3339(time).unwrap()),
            slot
        );
    }
}

#[tokio::test]
async fn baseline_stress_reconnect_and_completed_deleted_never_resurrect() {
    let f = Fixture::new().await;
    let mut b = binding(10);
    let mut s = snapshot(1500);
    let began = std::time::Instant::now();
    let first = apply(&f.pool, &b, &s).await;
    assert!(first.baseline);
    assert_eq!(first.tasks, 1500);
    assert_eq!(count(&f.pool, "canvas_sync_notices").await, 0);
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM tasks ORDER BY title")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status='done' WHERE id=?")
        .bind(&ids[0])
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tasks WHERE id=?")
        .bind(&ids[1])
        .execute(&f.pool)
        .await
        .unwrap();
    b.epoch += 1;
    s.assignments
        .iter_mut()
        .for_each(|a| a.title.push_str(" changed"));
    let second = apply(&f.pool, &b, &s).await;
    assert!(!second.baseline);
    assert_eq!(count(&f.pool, "tasks").await, 1499);
    let done: (String, String) = sqlx::query_as("SELECT status,title FROM tasks WHERE id=?")
        .bind(&ids[0])
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(done.0, "done");
    assert!(!done.1.ends_with("changed"));
    let third = apply(&f.pool, &b, &s).await;
    assert_eq!(third.tasks, 0);
    assert_eq!(count(&f.pool, "tasks").await, 1499);
    println!(
        "canvas stress: 1500 baseline + reconnect/update + identical replay in {}ms",
        began.elapsed().as_millis()
    );
    f.finish().await;
}

#[tokio::test]
async fn accounts_and_sources_are_independent_and_manual_edits_win() {
    let f = Fixture::new().await;
    let b = binding(10);
    let mut s = snapshot(1);
    apply(&f.pool, &b, &s).await;
    sqlx::query("UPDATE tasks SET title='My edit',deadline=NULL")
        .execute(&f.pool)
        .await
        .unwrap();
    s.assignments[0].title = "Remote edit".into();
    s.assignments[0].due_at = Some((now() + chrono::Duration::days(3)).to_rfc3339());
    apply(&f.pool, &b, &s).await;
    let row: (String, Option<String>) = sqlx::query_as("SELECT title,deadline FROM tasks")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(row, ("My edit".into(), None));
    apply(&f.pool, &binding(11), &s).await;
    let mut other = b.clone();
    other.source = "https://other.example.edu".into();
    apply(&f.pool, &other, &s).await;
    assert_eq!(count(&f.pool, "tasks").await, 3);
    f.finish().await;
}

#[tokio::test]
async fn incomplete_snapshot_and_changed_identity_roll_back_everything() {
    let f = Fixture::new().await;
    let b = binding(10);
    store::activate(&f.pool, &b).await.unwrap();
    let token = store::claim(&f.pool, &b, now(), true)
        .await
        .unwrap()
        .unwrap();
    let mut s = snapshot(5);
    s.complete = false;
    assert!(store::apply(&f.pool, &b, &token, &s, now(), || Ok(()))
        .await
        .is_err());
    assert_eq!(count(&f.pool, "tasks").await, 0);
    s.complete = true;
    let calls = std::cell::Cell::new(0);
    assert!(store::apply(&f.pool, &b, &token, &s, now(), || {
        calls.set(calls.get() + 1);
        if calls.get() > 1 {
            Err("changed".into())
        } else {
            Ok(())
        }
    })
    .await
    .is_err());
    assert_eq!(count(&f.pool, "tasks").await, 0);
    assert_eq!(count(&f.pool, "canvas_sync_tasks").await, 0);
    s.assignments.push(s.assignments[0].clone());
    assert!(store::apply(&f.pool, &b, &token, &s, now(), || Ok(()))
        .await
        .is_err());
    assert_eq!(count(&f.pool, "tasks").await, 0);
    f.finish().await;
}

#[tokio::test]
async fn simultaneous_claims_and_abandoned_lease_recovery() {
    let f = Fixture::new().await;
    let b = binding(10);
    store::activate(&f.pool, &b).await.unwrap();
    let t = now();
    let (a, c) = tokio::join!(
        store::claim(&f.pool, &b, t, false),
        store::claim(&f.pool, &b, t, false)
    );
    assert_eq!(
        usize::from(a.unwrap().is_some()) + usize::from(c.unwrap().is_some()),
        1
    );
    assert!(
        store::claim(&f.pool, &b, t + chrono::Duration::seconds(599), true)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store::claim(&f.pool, &b, t + chrono::Duration::seconds(601), false)
            .await
            .unwrap()
            .is_some()
    );
    f.finish().await;
}

#[tokio::test]
async fn new_and_due_notices_are_once_only_and_closed_tasks_are_silent() {
    let f = Fixture::new().await;
    let b = binding(10);
    let s = snapshot(1);
    apply(&f.pool, &b, &s).await;
    assert!(pending_notices(&f.pool, &b).await.unwrap().is_empty());
    apply(&f.pool, &b, &s).await;
    assert_eq!(pending_notices(&f.pool, &b).await.unwrap().len(), 1);
    sqlx::query("UPDATE canvas_sync_notices SET acknowledged=1")
        .execute(&f.pool)
        .await
        .unwrap();
    apply(&f.pool, &b, &s).await;
    assert!(pending_notices(&f.pool, &b).await.unwrap().is_empty());
    let mut next = s.clone();
    let mut added = s.assignments[0].clone();
    added.id = 2;
    added.title = "New assignment".into();
    next.assignments.push(added);
    let s = next;
    apply(&f.pool, &b, &s).await;
    let notices = pending_notices(&f.pool, &b).await.unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].kind, "new_assignment");
    sqlx::query("UPDATE tasks SET status='done'")
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(pending_notices(&f.pool, &b).await.unwrap().is_empty());
    f.finish().await;
}

#[tokio::test]
async fn submitted_baseline_does_not_create_tasks_and_files_keep_all_associations() {
    let f = Fixture::new().await;
    let b = binding(10);
    let mut s = snapshot(1);
    s.assignments[0].workflow_state = Some("submitted".into());
    s.files=serde_json::from_value(json!([{"id":8,"course_id":1,"assignment_ids":[1,2],"event_ids":[3,4],"display_name":"../CON.txt","size":12,"updated_at":"v1","category":"assignment"}])).unwrap();
    apply(&f.pool, &b, &s).await;
    assert_eq!(count(&f.pool, "tasks").await, 0);
    assert_eq!(count(&f.pool, "canvas_sync_file_assignments").await, 2);
    assert_eq!(count(&f.pool, "canvas_sync_file_events").await, 2);
    apply(&f.pool, &b, &s).await;
    assert_eq!(count(&f.pool, "canvas_sync_files").await, 1);
    s.files[0].updated_at = Some("v2".into());
    apply(&f.pool, &b, &s).await;
    assert_eq!(count(&f.pool, "canvas_sync_files").await, 2);
    assert_eq!(files::list(&f.pool, &b).await.unwrap().len(), 1);
    f.finish().await;
}

#[tokio::test]
async fn dated_events_split_midnight_and_do_not_become_weekly_templates() {
    let f = Fixture::new().await;
    let b = binding(10);
    let mut s = snapshot(0);
    let date = chrono::Local::now().date_naive();
    let offset = chrono::Local::now().format("%:z").to_string();
    s.events=serde_json::from_value(json!([{"id":7,"course_id":1,"title":"Synthetic event","start_at":format!("{date}T23:30:00{offset}"),"end_at":format!("{}T00:30:00{offset}",date.succ_opt().unwrap()),"location_name":"Lab"}])).unwrap();
    apply(&f.pool, &b, &s).await;
    assert_eq!(
        calendar_items(&f.pool, date).await.unwrap()[0].end_time,
        "24:00"
    );
    assert_eq!(
        calendar_items(&f.pool, date.succ_opt().unwrap())
            .await
            .unwrap()[0]
            .start_time,
        "00:00"
    );
    assert!(calendar_items(&f.pool, date + chrono::Duration::days(7))
        .await
        .unwrap()
        .is_empty());
    assert!(crate::course::fetch_all_courses(&f.pool)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        crate::course::courses_on_date(&f.pool, date)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(apply(&f.pool, &b, &s).await.events, 0);
    f.finish().await;
}

#[test]
fn filenames_and_delivery_targets_are_safe() {
    assert_eq!(files::safe_name("CON.txt"), "_CON.txt");
    assert_eq!(files::safe_name("..."), "材料");
    for raw in [
        "../../a.txt",
        "C:\\temp\\bad?.pdf",
        "文件\u{202e}exe.pdf",
        "LPT1",
        "a\n.txt",
    ] {
        let safe = files::safe_name(raw);
        assert!(!safe.contains(['\\', '/', '?', ':', '\n', '\u{202e}']));
        assert!(!safe.ends_with(['.', ' ']));
    }
    let dir = std::env::temp_dir().join("xmission-synthetic-delivery");
    let a = dir.join("a.txt").to_string_lossy().into_owned();
    let b = dir.join("b.txt").to_string_lossy().into_owned();
    assert_eq!(files::delivery_targets(&[a.clone()]), vec![a.clone()]);
    assert_eq!(
        files::delivery_targets(&[a, b]),
        vec![dir.to_string_lossy().into_owned()]
    );
}

#[tokio::test]
async fn file_permission_recovery_establishes_course_baseline_without_new_file_alerts() {
    let f = Fixture::new().await;
    let b = binding(10);
    let mut s = snapshot(1);
    s.course_coverage = vec![CourseCoverage {
        course_id: 1,
        assignments: true,
        events: true,
        files: false,
        files_status: Some(403),
        unavailable_file_ids: vec![99],
    }];
    apply(&f.pool, &b, &s).await;
    assert_eq!(count(&f.pool, "tasks").await, 1);
    s.files=serde_json::from_value(json!([{"id":8,"course_id":1,"display_name":"first.pdf","size":12,"updated_at":"v1","category":"course"}])).unwrap();
    s.course_coverage[0].files = true;
    s.course_coverage[0].files_status = None;
    apply(&f.pool, &b, &s).await;
    assert!(files::list(&f.pool, &b).await.unwrap()[0].silent);
    let mut added = s.files[0].clone();
    added.id = 9;
    added.display_name = "later.pdf".into();
    s.files.push(added);
    apply(&f.pool, &b, &s).await;
    assert!(
        !files::list(&f.pool, &b)
            .await
            .unwrap()
            .iter()
            .find(|file| file.remote_id == "9")
            .unwrap()
            .silent
    );
    s.course_coverage[0].files = false;
    s.files.clear();
    apply(&f.pool, &b, &s).await;
    assert_eq!(files::list(&f.pool, &b).await.unwrap().len(), 2);
    f.finish().await;
}

#[test]
fn interrupted_file_publish_retries_and_never_overwrites_existing_content() {
    let root = std::env::temp_dir().join(format!(
        "xmission-canvas-synthetic-{}",
        uuid::Uuid::new_v4()
    ));
    let path = root.join("材料.pdf");
    let calls = std::cell::Cell::new(0);
    assert!(files::publish(&path, b"complete-content", &|| {
        calls.set(calls.get() + 1);
        if calls.get() > 1 {
            Err("disconnect".into())
        } else {
            Ok(())
        }
    })
    .is_err());
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    files::publish(&path, b"complete-content", &|| Ok(())).unwrap();
    files::publish(&path, b"complete-content", &|| Ok(())).unwrap();
    assert!(files::publish(&path, b"different", &|| Ok(())).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"complete-content");
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("xmission-canvas-synthetic-"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn explicit_remote_files_use_same_delivery_and_validate_scope_without_overwriting() {
    let f = Fixture::new().await;
    let b = binding(10);
    store::activate(&f.pool, &b).await.unwrap();
    let desktop = f.root.join("Desktop");
    let meta = json!({"id":8,"course_id":99,"display_name":"../../../same.pdf","size":4,"updated_at":"v1","category":"course"});
    let first = files::save_remote(&f.pool, &b, 99, 8, &meta, b"data", &desktop, &|| Ok(()))
        .await
        .unwrap();
    let second = files::save_remote(&f.pool, &b, 99, 8, &meta, b"data", &desktop, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(first["paths"], second["paths"]);
    assert_eq!(count(&f.pool, "canvas_sync_files").await, 1);
    let path = std::path::PathBuf::from(first["paths"][0].as_str().unwrap());
    assert!(path.starts_with(desktop.join("小狐狸")));
    assert!(
        files::save_remote(&f.pool, &b, 100, 8, &meta, b"data", &desktop, &|| Ok(()))
            .await
            .is_err()
    );
    assert!(
        files::save_remote(&f.pool, &b, 99, 8, &meta, b"edit", &desktop, &|| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"data");
    let mut same_name = meta.clone();
    same_name["id"] = json!(9);
    let other = files::save_remote(
        &f.pool,
        &b,
        99,
        9,
        &same_name,
        b"data",
        &desktop,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_ne!(first["paths"], other["paths"]);
    let other_account = binding(11);
    store::activate(&f.pool, &other_account).await.unwrap();
    let isolated = files::save_remote(
        &f.pool,
        &other_account,
        99,
        8,
        &meta,
        b"data",
        &desktop,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_ne!(first["paths"], isolated["paths"]);
    let mut newer = meta.clone();
    newer["updated_at"] = json!("v2");
    let new_version = files::save_remote(&f.pool, &b, 99, 8, &newer, b"edit", &desktop, &|| Ok(()))
        .await
        .unwrap();
    assert_ne!(first["paths"], new_version["paths"]);
    let reused = files::save_remote(&f.pool, &b, 99, 8, &newer, b"edit", &desktop, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reused["paths"], new_version["paths"]);
    assert_eq!(std::fs::read(&path).unwrap(), b"data");
    let mut locked = meta.clone();
    locked["id"] = json!(10);
    locked["locked_for_user"] = json!(true);
    assert!(
        files::save_remote(&f.pool, &b, 99, 10, &locked, b"data", &desktop, &|| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(count(&f.pool, "canvas_sync_files").await, 4);
    f.finish().await;
}
