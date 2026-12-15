//! Read-only widget ordering. No time slots, task copies, DDL edits or LLM calls.
use super::{compute_schedule_fit, parse_deadline, score_task};
use crate::models::{Course, PreparationNeed, RankedTask, Step, Task};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};

const ASSESSMENT: &[&str] = &[
    "quiz",
    "midterm",
    "final exam",
    "exam",
    "期中",
    "期末",
    "测验",
    "小测",
    "考试",
];
const REVIEW: &[&str] = &[
    "复习", "预习", "备考", "准备", "刷题", "错题", "练习", "review", "revision", "revise",
    "practice", "study", "prepare", "prep",
];
fn contains(text: &str, terms: &[&str]) -> bool {
    let text = text.to_lowercase();
    terms.iter().any(|term| text.contains(term))
}
fn assessment(task: &Task) -> bool {
    task.recurrence == "none" && contains(&task.title, ASSESSMENT)
}
fn assessment_action(task: &Task) -> bool {
    task.time_kind != "event"
        && (task.time_kind == "deadline"
            || reviewing(&task.title)
            || contains(
                &task.title,
                &[
                    "完成",
                    "提交",
                    "作答",
                    "答题",
                    "撰写",
                    "购买",
                    "预订",
                    "订票",
                    "之前",
                    "以前",
                    "前完成",
                    "finish",
                    "submit",
                    "complete",
                ],
            ))
}
fn fixed_event(task: &Task) -> bool {
    task.time_kind == "event"
        || task.time_kind != "deadline"
            && !assessment_action(task)
            && (assessment(task)
                || contains(
                    &task.title,
                    &[
                        "出发",
                        "出差",
                        "乘坐",
                        "搭乘",
                        "航班",
                        "赴约",
                        "赴宴",
                        "看医生",
                        "就诊",
                        "体检",
                        "参加会议",
                        "开会",
                        "参加面试",
                        "参加婚礼",
                    ],
                ))
}
fn reviewing(title: &str) -> bool {
    contains(title, REVIEW)
}
fn active(task: &Task) -> bool {
    matches!(task.status.as_str(), "open" | "doing" | "overdue") && !task.done_today
}
fn normalized(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}
fn topic(text: &str) -> String {
    let mut clean = text.to_lowercase();
    for term in ASSESSMENT.iter().chain(REVIEW).chain(
        [
            "周一",
            "周二",
            "周三",
            "周四",
            "周五",
            "周六",
            "周日",
            "周末",
            "期末",
            "期中",
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
            "chapter",
            "for",
            "the",
        ]
        .iter(),
    ) {
        clean = clean.replace(term, " ");
    }
    if let Some((prefix, suffix)) = clean.rsplit_once('第') {
        if suffix.ends_with('章') || suffix.ends_with('节') {
            clean = prefix.into();
        }
    }
    clean
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty() && !part.chars().all(|c| c.is_ascii_digit()))
        .map(|part| {
            if part.chars().any(|c| !c.is_ascii()) {
                part.trim_end_matches(|c: char| c.is_ascii_digit())
            } else {
                part
            }
        })
        .collect()
}
fn marker(title: &str) -> Option<(&'static str, Option<String>)> {
    let text = title.to_lowercase();
    for (term, family) in [
        ("quiz", "quiz"),
        ("小测", "quiz"),
        ("测验", "quiz"),
        ("midterm", "midterm"),
        ("期中", "midterm"),
        ("final", "final"),
        ("期末", "final"),
        ("exam", "exam"),
        ("考试", "exam"),
    ] {
        if let Some(at) = text.find(term) {
            let suffix = text[at + term.len()..].trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '#' | '第' | ':' | '：')
            });
            let ordinal: String = suffix.chars().take_while(|c| c.is_ascii_digit()).collect();
            return Some((family, (!ordinal.is_empty()).then_some(ordinal)));
        }
    }
    None
}
fn compatible(review: &str, event: &str) -> bool {
    match (marker(review), marker(event)) {
        (Some((a, n)), Some((b, m))) => {
            (a == b || a == "exam" || b == "exam") && (n.is_none() || n == m)
        }
        _ => true,
    }
}
fn course_names(text: &str, courses: &[Course]) -> HashSet<String> {
    let text = normalized(text);
    courses
        .iter()
        .filter_map(|c| {
            let name = normalized(&c.name);
            (name.chars().count() >= 3 && text.contains(&name)).then_some(c.id.clone())
        })
        .collect()
}
fn task_courses(task: &Task, tasks: &[Task], courses: &[Course]) -> HashSet<String> {
    let mut context = String::new();
    let mut current = Some(task);
    let mut seen = HashSet::new();
    for _ in 0..8 {
        let Some(t) = current else { break };
        if !seen.insert(t.id.as_str()) {
            break;
        }
        context.push_str(&t.title);
        context.push(' ');
        if let Some(notes) = &t.notes {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(notes) {
                if let Some(id) = value
                    .get("courseId")
                    .and_then(|v| v.as_str())
                    .filter(|id| courses.iter().any(|c| c.id == *id))
                {
                    return [id.to_string()].into();
                }
            }
            if contains(notes, &["课程", "科目", "course", "subject"]) {
                context.extend(notes.chars().take(5000));
            }
        }
        current = t
            .parent_id
            .as_ref()
            .and_then(|id| tasks.iter().find(|p| &p.id == id));
    }
    course_names(&context, courses)
}
fn planned_date<'a>(task: &'a Task, tasks: &'a [Task]) -> Option<&'a str> {
    let mut current = Some(task);
    let mut seen = HashSet::new();
    for _ in 0..8 {
        let t = current?;
        if !seen.insert(t.id.as_str()) {
            return None;
        }
        if let Some(date) = t.planned_date.as_deref() {
            return Some(date);
        }
        current = t
            .parent_id
            .as_ref()
            .and_then(|id| tasks.iter().find(|p| &p.id == id));
    }
    None
}
fn related(
    review: &Task,
    event: &Task,
    tasks: &[Task],
    courses: &[Course],
    now: DateTime<Local>,
) -> bool {
    if !compatible(&review.title, &event.title) {
        return false;
    }
    if review.id == event.id || review.parent_id.as_deref() == Some(event.id.as_str()) {
        return true;
    }
    let mut name = review.title.clone();
    if topic(&name).chars().count() < 3 {
        if let Some(parent) = tasks
            .iter()
            .find(|t| Some(&t.id) == review.parent_id.as_ref())
        {
            name = format!("{} {}", parent.title, name)
        }
    }
    let a = task_courses(review, tasks, courses);
    let b = task_courses(event, tasks, courses);
    let topic_match = if a.len() == 1 && b.len() == 1 {
        a == b
    } else if a.len() > 1 || b.len() > 1 {
        false
    } else {
        let a = topic(&name);
        let mut b = topic(&event.title);
        if b.chars().count() < 3 {
            if let Some(parent) = event
                .parent_id
                .as_ref()
                .and_then(|id| tasks.iter().find(|t| &t.id == id))
            {
                b = topic(&parent.title)
            }
        }
        a.chars().count() >= 3 && a == b
    };
    if !topic_match {
        return false;
    }
    // An explicitly dated review belongs to that assessment, not another quiz in the same class.
    if let (Some(review_at), Some(event_at)) = (
        parse_deadline(&review.deadline, &now),
        parse_deadline(&event.deadline, &now),
    ) {
        let difference = (review_at.date_naive() - event_at.date_naive()).num_days();
        if difference > 0 || difference < -7 {
            return false;
        }
    }
    true
}
fn action_minutes(task: &Task, steps: &[Step]) -> Option<i64> {
    if let Some(m) = task.estimated_min.filter(|m| *m > 0) {
        return Some(m);
    }
    let own: Vec<_> = steps
        .iter()
        .filter(|s| s.task_id == task.id && s.status != "done" && s.completed_at.is_none())
        .collect();
    let leaves: Vec<_> = own
        .iter()
        .filter(|s| {
            !own.iter()
                .any(|child| child.parent_step_id.as_ref() == Some(&s.id))
        })
        .collect();
    if leaves.is_empty()
        || leaves
            .iter()
            .any(|s| s.estimated_min.is_none_or(|m| m <= 0))
    {
        None
    } else {
        Some(leaves.iter().map(|s| s.estimated_min.unwrap()).sum())
    }
}
#[derive(Default)]
pub struct Availability {
    pub busy: HashMap<NaiveDate, Vec<(i64, i64)>>,
    pub committed: HashMap<NaiveDate, i64>,
    pub daily_budget: i64,
}
fn free_segments(mut busy: Vec<(i64, i64)>, from: i64, to: i64) -> Vec<(i64, i64)> {
    if from >= to {
        return vec![];
    }
    busy.sort();
    let mut cursor = from;
    let mut gaps = vec![];
    for (a, b) in busy {
        let a = a.clamp(from, to);
        let b = b.clamp(from, to);
        if a > cursor {
            gaps.push((cursor, a))
        }
        cursor = cursor.max(b)
    }
    if cursor < to {
        gaps.push((cursor, to))
    }
    gaps
}
impl Availability {
    fn today(&self, now: DateTime<Local>) -> (i64, i64) {
        let from = (now.hour() as i64 * 60 + now.minute() as i64).max(480);
        let gaps = free_segments(
            self.busy
                .get(&now.date_naive())
                .cloned()
                .unwrap_or_default(),
            from,
            1320,
        );
        let current = if now.hour() < 8 || now.hour() >= 22 {
            0
        } else {
            gaps.first()
                .filter(|(a, _)| *a == from)
                .map(|(a, b)| b - a)
                .unwrap_or(0)
        };
        let remaining = (gaps
            .iter()
            .map(|(a, b)| b - a)
            .sum::<i64>()
            .min(self.daily_budget)
            - self.committed.get(&now.date_naive()).copied().unwrap_or(0))
        .max(0);
        (current.min(remaining), remaining)
    }
    fn before(&self, now: DateTime<Local>, at: DateTime<Local>) -> i64 {
        let mut date = now.date_naive();
        let mut minutes = 0;
        while date <= at.date_naive() {
            let from = if date == now.date_naive() {
                (now.hour() as i64 * 60 + now.minute() as i64).max(480)
            } else {
                480
            };
            let to = if date == at.date_naive() {
                (at.hour() as i64 * 60 + at.minute() as i64).min(1320)
            } else {
                1320
            };
            minutes += (free_segments(self.busy.get(&date).cloned().unwrap_or_default(), from, to)
                .iter()
                .map(|(a, b)| b - a)
                .sum::<i64>()
                .min(self.daily_budget)
                - self.committed.get(&date).copied().unwrap_or(0))
            .max(0);
            date += Duration::days(1);
        }
        minutes
    }
}
#[derive(Default)]
pub struct Controls {
    pub enabled: bool,
    pub manual_order: Vec<String>,
    pub skip: HashSet<String>,
    pub manual_today: HashSet<String>,
}

pub fn rank(
    mut tasks: Vec<Task>,
    steps: &[Step],
    courses: &[Course],
    now: DateTime<Local>,
    availability: &Availability,
    controls: &Controls,
) -> Vec<RankedTask> {
    let day = crate::gamification::task_day(now);
    let day_string = day.to_string();
    for task in &mut tasks {
        crate::recurring::fill_done_today(task, day)
    }
    let mut events: Vec<_> = tasks
        .iter()
        .filter(|t| active(t) && assessment(t))
        .filter_map(|t| {
            let at = parse_deadline(&t.deadline, &now)?;
            let lead = if contains(
                &t.title,
                &["期中", "期末", "midterm", "final", "考试", "exam"],
            ) {
                7
            } else {
                3
            };
            (at >= now && (at.date_naive() - now.date_naive()).num_days() <= lead)
                .then_some((t, at))
        })
        .collect();
    events.sort_by_key(|(_, at)| *at);
    let (current_gap, remaining_today) = availability.today(now);
    let mut preparation = HashMap::<String, PreparationNeed>::new();
    let mut assigned = HashSet::new();
    if controls.enabled {
        for (event, at) in events {
            let mut found = false;
            let mut suppressed = false;
            for task in &tasks {
                let matching_steps: Vec<_> = steps
                    .iter()
                    .filter(|s| {
                        s.task_id == task.id
                            && reviewing(&s.title)
                            && s.status != "done"
                            && s.completed_at.is_none()
                    })
                    .collect();
                let broad_container = task.form == "main_quest"
                    && (tasks
                        .iter()
                        .any(|c| c.parent_id.as_ref() == Some(&task.id) && active(c))
                        || task
                            .estimated_min
                            .is_none_or(|m| m > availability.daily_budget));
                if broad_container
                    && matching_steps.is_empty()
                    && task.id != event.id
                    && task.parent_id.as_deref() != Some(event.id.as_str())
                {
                    continue;
                }
                let mut candidate = task.clone();
                let mut review_key = task.id.clone();
                let mut step_estimate = None;
                if !reviewing(&task.title) && !matching_steps.is_empty() {
                    // Match the actual named review step with its parent's course context.
                    let step = matching_steps.iter().find(|s| {
                        let mut c = task.clone();
                        c.title = if topic(&s.title).chars().count() >= 3 {
                            s.title.clone()
                        } else {
                            format!("{} {}", task.title, s.title)
                        };
                        c.deadline = s.deadline.clone().or(task.deadline.clone());
                        related(&c, event, &tasks, courses, now)
                    });
                    if let Some(step) = step {
                        candidate.title = if topic(&step.title).chars().count() >= 3 {
                            step.title.clone()
                        } else {
                            format!("{} {}", task.title, step.title)
                        };
                        candidate.deadline = step.deadline.clone().or(task.deadline.clone());
                        review_key = format!("step:{}", step.id);
                        step_estimate = step.estimated_min.filter(|m| *m > 0)
                    } else {
                        continue;
                    }
                } else if !reviewing(&task.title)
                    && !(task.id == event.id && assessment_action(task))
                {
                    continue;
                }
                if !related(&candidate, event, &tasks, courses, now) {
                    continue;
                }
                let explicit = task.parent_id.as_deref() == Some(event.id.as_str())
                    || parse_deadline(&candidate.deadline, &now)
                        .is_some_and(|d| d.date_naive() == at.date_naive());
                if !active(task) {
                    if explicit {
                        suppressed = true
                    }
                    continue;
                }
                if planned_date(task, &tasks).is_some_and(|d| d > day_string.as_str())
                    || controls.skip.contains(&task.id)
                {
                    suppressed = true;
                    continue;
                }
                if task.recurrence != "none"
                    && !crate::recurring::due_on(&task.recurrence, &task.recur_days, day)
                {
                    continue;
                }
                if assigned.contains(&review_key) {
                    continue;
                }
                let estimate = if reviewing(&task.title) || assessment_action(task) {
                    action_minutes(task, steps)
                } else {
                    step_estimate
                };
                preparation
                    .entry(task.id.clone())
                    .or_insert_with(|| PreparationNeed {
                        event_id: event.id.clone(),
                        event_title: event.title.clone(),
                        event_at: at.to_rfc3339(),
                        missing_task: false,
                        current_gap_minutes: current_gap,
                        available_before_minutes: availability.before(now, at),
                        estimated_minutes: estimate,
                    });
                assigned.insert(review_key);
                found = true;
            }
            if !found && !suppressed && !controls.skip.contains(&event.id) {
                preparation.insert(
                    event.id.clone(),
                    PreparationNeed {
                        event_id: event.id.clone(),
                        event_title: event.title.clone(),
                        event_at: at.to_rfc3339(),
                        missing_task: true,
                        current_gap_minutes: current_gap,
                        available_before_minutes: availability.before(now, at),
                        estimated_minutes: None,
                    },
                );
            }
        }
    }
    let order: HashMap<_, _> = controls
        .manual_order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut ranked = vec![];
    for task in &tasks {
        if !matches!(task.status.as_str(), "open" | "doing" | "overdue") {
            continue;
        }
        if task.recurrence != "none"
            && !crate::recurring::due_on(&task.recurrence, &task.recur_days, day)
        {
            continue;
        }
        let need = preparation.remove(&task.id);
        let estimated = action_minutes(task, steps);
        let fit = compute_schedule_fit(estimated, Some(current_gap));
        let (mut score, mut reasons) = score_task(
            task,
            now,
            fit,
            availability
                .busy
                .get(&now.date_naive())
                .is_some_and(|v| !v.is_empty()),
        );
        let due = parse_deadline(&task.deadline, &now);
        let hours = due.map(|d| (d - now).num_hours());
        let manual = order.get(task.id.as_str()).copied();
        let planned = planned_date(task, &tasks) == Some(day_string.as_str())
            || controls.manual_today.contains(&task.id);
        let future_plan =
            planned_date(task, &tasks).is_some_and(|d| d > day_string.as_str()) && need.is_none();
        let fixed = fixed_event(task) && !(need.as_ref().is_some_and(|n| n.missing_task));
        let group = if task.done_today {
            9
        } else if manual.is_some() || planned || task.status == "doing" {
            0
        } else if future_plan {
            8
        } else if hours.is_some_and(|h| (-24..24).contains(&h)) && !fixed {
            1
        } else if need.is_some() {
            2
        } else if controls.enabled && hours.is_some_and(|h| (24..=168).contains(&h)) && !fixed {
            3
        } else if due.is_some_and(|d| d < now) {
            7
        } else if task.form == "main_quest"
            && tasks
                .iter()
                .any(|c| c.parent_id.as_ref() == Some(&task.id) && active(c))
        {
            6
        } else {
            4
        };
        if let Some(n) = &need {
            score += 1.0 + (1.0 - n.available_before_minutes.min(1440) as f64 / 1440.0);
            if let Some(estimate) = n.estimated_minutes {
                score += (estimate as f64 / n.available_before_minutes.max(1) as f64).min(2.0)
            }
            reasons.insert(0, format!("提前准备：{}", n.event_title));
            if current_gap == 0 {
                reasons.push("当前暂无可用空档，下一空档优先准备".into())
            } else if n.estimated_minutes.is_some_and(|m| m > current_gap) {
                reasons.push("当前空档不足完整复习，需保留后续空档".into())
            }
            if n.estimated_minutes.is_none() {
                reasons.push("尚无明确复习估时，不虚构时长".into())
            }
        }
        if estimated.is_some_and(|m| m > remaining_today) {
            score -= 0.25;
            reasons.push("剩余可用时间不足完整任务".into())
        }
        if planned {
            reasons.insert(0, "尊重今日手动安排".into())
        }
        if controls.skip.contains(&task.id) || task.parent_id.as_ref().is_some_and(|id|controls.skip.contains(id)) {
            reasons.push("今日暂缓".into());
        }
        if !controls.enabled {
            reasons.retain(|s| !s.starts_with("提前准备"))
        }
        ranked.push((
            group,
            manual.unwrap_or(usize::MAX),
            RankedTask {
                task: task.clone(),
                score,
                reasons,
                preparation: need,
            },
        ));
    }
    ranked.sort_by(|(a, am, ar), (b, bm, br)| {
        a.cmp(b)
            .then(am.cmp(bm))
            .then_with(|| br.score.total_cmp(&ar.score))
            .then(ar.task.id.cmp(&br.task.id))
    });
    ranked.into_iter().map(|(_, _, r)| r).collect()
}

pub async fn rank_db(pool: &SqlitePool, now: DateTime<Local>) -> Result<Vec<RankedTask>, String> {
    let err = |e: sqlx::Error| e.to_string();
    let mut tasks: Vec<Task> =
        sqlx::query_as("SELECT * FROM tasks WHERE status IN ('open','doing','overdue','done')")
            .fetch_all(pool)
            .await
            .map_err(err)?;
    for task in &mut tasks {
        crate::recurring::fill_done_today(task, crate::gamification::task_day(now))
    }
    let steps: Vec<Step> = sqlx::query_as("SELECT * FROM task_steps")
        .fetch_all(pool)
        .await
        .map_err(err)?;
    let settings:HashMap<String,String>=sqlx::query_as("SELECT key,value FROM settings WHERE key IN ('auto_schedule_enabled','daily_capacity_min','widget_task_order') OR key LIKE 'auto_schedule_skip:%' OR key LIKE 'auto_schedule_manual:%'").fetch_all(pool).await.map_err(err)?.into_iter().collect();
    let day = crate::gamification::task_day(now).to_string();
    let mut controls = Controls {
        enabled: settings
            .get("auto_schedule_enabled")
            .is_none_or(|s| s != "false"),
        ..Default::default()
    };
    controls.manual_order = settings
        .get("widget_task_order")
        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default();
    if controls.manual_order.is_empty() {
        let legacy: Vec<(String, i64)> = sqlx::query_as(
            "SELECT task_id,manual_order FROM goal_preferences ORDER BY manual_order,task_id",
        )
        .fetch_all(pool)
        .await
        .map_err(err)?;
        if legacy.iter().any(|(_, i)| *i > 0) {
            controls.manual_order = legacy.into_iter().map(|(id, _)| id).collect()
        }
    }
    for (k, v) in &settings {
        if v == &day {
            if let Some(id) = k.strip_prefix("auto_schedule_skip:") {
                controls.skip.insert(id.to_string());
            }
        }
        if v.starts_with(&format!("{day} ")) {
            if let Some(id) = k.strip_prefix("auto_schedule_manual:") {
                controls.manual_today.insert(id.to_string());
            }
        }
    }
    let mut availability = Availability {
        daily_budget: settings
            .get("daily_capacity_min")
            .and_then(|s| s.parse().ok())
            .unwrap_or(240)
            .clamp(30, 720),
        ..Default::default()
    };
    let courses = crate::course::fetch_all_courses(pool).await?;
    let semester = crate::course::semester_start(pool).await?;
    let fixed: Vec<(String, String)> = sqlx::query_as(
        "SELECT starts_at,ends_at FROM planning_schedule WHERE entity_key NOT LIKE 'auto:%'",
    )
    .fetch_all(pool)
    .await
    .map_err(err)?;
    for offset in 0..=7 {
        let date = now.date_naive() + Duration::days(offset);
        let week = semester
            .map(|s| crate::course::teaching_week(date, s))
            .unwrap_or(0);
        let mut busy = vec![];
        for c in crate::course::apply_week_filter(courses.clone(), week, semester.is_some()) {
            for s in c.slots {
                if s.weekday == date.weekday().number_from_monday() as i64 {
                    if let Some((a, b)) = crate::course::time_to_min(&s.start_time)
                        .zip(crate::course::time_to_min(&s.end_time))
                    {
                        busy.push((a, b))
                    }
                }
            }
        }
        for t in &tasks {
            if active(t) && fixed_event(t) {
                if let Some(at) =
                    parse_deadline(&t.deadline, &now).filter(|d| d.date_naive() == date)
                {
                    if t.deadline.as_ref().is_some_and(|s| s.len() == 10) {
                        busy.push((480, 1320))
                    } else {
                        let a = at.hour() as i64 * 60 + at.minute() as i64;
                        busy.push((a, a + t.estimated_min.unwrap_or(60).clamp(1, 1440)))
                    }
                }
            }
        }
        for (a, b) in &fixed {
            if a.get(..10) == Some(date.to_string().as_str()) {
                if let Some(pair) = a
                    .get(11..16)
                    .and_then(crate::course::time_to_min)
                    .zip(b.get(11..16).and_then(crate::course::time_to_min))
                {
                    busy.push(pair)
                }
            }
        }
        // Explicitly planned workload consumes study capacity; unknown effort is not a made-up 25m slot.
        let committed: i64 = tasks
            .iter()
            .filter(|t| {
                active(t)
                    && t.time_kind != "event"
                    && (planned_date(t, &tasks) == Some(date.to_string().as_str())
                        || date == now.date_naive() && t.status == "doing")
            })
            .filter(|t| {
                !tasks
                    .iter()
                    .any(|c| c.parent_id.as_ref() == Some(&t.id) && active(c))
            })
            .filter_map(|t| action_minutes(t, &steps))
            .sum();
        availability.committed.insert(date, committed);
        availability.busy.insert(date, busy);
    }
    Ok(rank(tasks, &steps, &courses, now, &availability, &controls))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_engine::create_task_tx;
    use chrono::TimeZone;
    fn time(day: u32, hour: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, day, hour, 0, 0).unwrap()
    }
    fn task(id: &str, title: &str) -> Task {
        serde_json::from_value(serde_json::json!({"id":id,"title":title,"notes":null,"form":"encounter","importance":3,"urgency":3,"deadline":null,"timeKind":"auto","estimatedMin":null,"status":"open","parentId":null,"xpValue":10,"createdAt":"2026-11-01T00:00:00Z","completedAt":null,"recurrence":"none","recurDays":null,"lastDoneDate":null,"streak":0,"icon":"","plannedDate":null,"doneToday":false})).unwrap()
    }
    fn settings() -> Controls {
        Controls {
            enabled: true,
            ..Default::default()
        }
    }
    fn availability() -> Availability {
        Availability {
            daily_budget: 240,
            ..Default::default()
        }
    }
    fn quiz(id: &str, title: &str, day: u32) -> Task {
        let mut t = task(id, title);
        t.time_kind = "event".into();
        t.deadline = Some(time(day, 9).to_rfc3339());
        t.estimated_min = Some(45);
        t
    }
    #[test]
    fn saturday_and_sunday_prioritize_existing_review_over_long_projects_and_stale_overdue() {
        for day in [28, 29] {
            let q = quiz("quiz", "数据结构 Quiz 1", 30);
            let mut review = task("review", "数据结构复习");
            review.estimated_min = Some(90);
            let mut tasks = vec![q, review];
            for i in 0..20 {
                let mut t = task(&format!("project-{i}"), "长期研究项目");
                t.form = "main_quest".into();
                t.importance = 5;
                t.urgency = 5;
                tasks.push(t)
            }
            let mut old = task("stale", "已过期旧事项");
            old.status = "overdue".into();
            old.importance = 5;
            old.deadline = Some("2020-01-01".into());
            tasks.push(old);
            let list = rank(tasks, &[], &[], time(day, 10), &availability(), &settings());
            assert_eq!(list[0].task.id, "review");
            let prep = list[0].preparation.as_ref().unwrap();
            assert!(!prep.missing_task);
            assert_eq!(prep.estimated_minutes, Some(90));
            assert_eq!(prep.event_id, "quiz");
        }
    }
    #[test]
    fn no_estimate_is_invented_and_missing_review_is_only_context_on_the_real_event() {
        let mut q = quiz("quiz", "数据结构 Quiz", 30);
        q.planned_date = Some("2026-11-30".into());
        let tasks = vec![q];
        let before = serde_json::to_string(&tasks).unwrap();
        let list = rank(
            tasks.clone(),
            &[],
            &[],
            time(28, 10),
            &availability(),
            &settings(),
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].task.id, "quiz");
        let need = list[0].preparation.as_ref().unwrap();
        assert!(need.missing_task);
        assert_eq!(need.estimated_minutes, None);
        assert_eq!(list[0].task.deadline, tasks[0].deadline);
        assert_eq!(serde_json::to_string(&tasks).unwrap(), before);
        assert_eq!(
            list[0].preparation.as_ref().unwrap().event_at,
            rank(tasks, &[], &[], time(28, 10), &availability(), &settings())[0]
                .preparation
                .as_ref()
                .unwrap()
                .event_at
        );
    }
    #[test]
    fn class_in_progress_has_zero_current_gap_and_busy_sunday_consumes_available_preparation_time()
    {
        let mut a = availability();
        a.busy.insert(time(28, 10).date_naive(), vec![(480, 720)]);
        a.busy.insert(time(29, 10).date_naive(), vec![(480, 1320)]);
        a.busy.insert(time(30, 9).date_naive(), vec![(480, 540)]);
        let list = rank(
            vec![quiz("quiz", "数据结构 Quiz", 30)],
            &[],
            &[],
            time(28, 10),
            &a,
            &settings(),
        );
        let n = list[0].preparation.as_ref().unwrap();
        assert_eq!(n.current_gap_minutes, 0);
        assert_eq!(n.available_before_minutes, 240);
        assert!(list[0].reasons.iter().any(|s| s.contains("下一空档")));
        assert_eq!(a.busy[&time(28, 10).date_naive()], vec![(480, 720)]);
    }
    #[test]
    fn manual_future_review_and_opt_out_are_respected() {
        let q = quiz("quiz", "数据结构 Quiz", 30);
        let mut review = task("review", "数据结构复习");
        review.planned_date = Some("2026-12-01".into());
        let list = rank(
            vec![q.clone(), review.clone()],
            &[],
            &[],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert!(list.iter().all(|r| r.preparation.is_none()));
        assert_eq!(
            list.iter()
                .find(|r| r.task.id == "review")
                .unwrap()
                .task
                .planned_date,
            review.planned_date
        );
        review.planned_date = None;
        let mut off = settings();
        off.enabled = false;
        assert!(rank(
            vec![q.clone(), review],
            &[],
            &[],
            time(29, 10),
            &availability(),
            &off
        )
        .iter()
        .all(|r| r.preparation.is_none()));
        let mut manual = settings();
        manual.manual_order = vec!["project".into()];
        let mut p = task("project", "我手动置顶的事项");
        p.importance = 1;
        assert_eq!(
            rank(vec![q, p], &[], &[], time(29, 10), &availability(), &manual)[0]
                .task
                .id,
            "project"
        );
    }
    #[test]
    fn distinct_quizzes_keep_identity_and_completed_assessments_do_not_generate_needs() {
        let mut q1 = quiz("quiz-1", "CS101 Quiz 1", 30);
        q1.status = "done".into();
        let q2 = quiz("quiz-2", "CS101 Quiz 2", 30);
        let biology = quiz("biology", "Biology Quiz 1", 30);
        let review = task("review", "CS101 Quiz 2 review");
        let list = rank(
            vec![q1, q2, biology, review],
            &[],
            &[],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert!(!list.iter().any(|r| r.task.id == "quiz-1"));
        let prep = list
            .iter()
            .find(|r| r.task.id == "review")
            .unwrap()
            .preparation
            .as_ref()
            .unwrap();
        assert_eq!(prep.event_id, "quiz-2");
        assert!(!prep.missing_task);
        assert!(
            list.iter()
                .find(|r| r.task.id == "biology")
                .unwrap()
                .preparation
                .as_ref()
                .unwrap()
                .missing_task
        );
    }
    #[test]
    fn a_review_step_is_used_without_copying_a_parent_or_an_assessment() {
        let q = quiz("quiz", "数据结构 Quiz", 30);
        let mut parent = task("course", "数据结构");
        parent.form = "main_quest".into();
        let step = Step {
            id: "review-step".into(),
            task_id: "course".into(),
            parent_step_id: None,
            title: "复习第三章".into(),
            order_index: 0,
            deadline: None,
            estimated_min: Some(70),
            surface_days: None,
            status: "open".into(),
            completed_at: None,
        };
        let list = rank(
            vec![q, parent],
            &[step],
            &[],
            time(29, 10),
            &availability(),
            &settings(),
        );
        let review = list
            .iter()
            .find(|r| r.task.id == "course")
            .unwrap()
            .preparation
            .as_ref()
            .unwrap();
        assert_eq!(review.event_id, "quiz");
        assert_eq!(review.estimated_minutes, Some(70));
        assert!(!list
            .iter()
            .any(|r| r.preparation.as_ref().is_some_and(|p| p.missing_task)));
    }
    #[test]
    fn unknown_large_project_does_not_get_a_fake_short_slot_and_real_short_tasks_fit_current_gap() {
        let mut a = availability();
        a.busy.insert(time(29, 10).date_naive(), vec![(615, 1320)]);
        let unknown = task("unknown", "长期泛项目");
        let mut short = task("short", "明确十分钟的小事");
        short.estimated_min = Some(10);
        assert_eq!(action_minutes(&unknown, &[]), None);
        let list = rank(
            vec![unknown, short],
            &[],
            &[],
            time(29, 10),
            &a,
            &settings(),
        );
        assert_eq!(a.today(time(29, 10)).0, 15);
        assert_eq!(list[0].task.id, "short");
    }
    #[test]
    fn legacy_quiz_is_an_appointment_but_explicit_deliverable_keeps_its_real_action() {
        let mut q = quiz("quiz", "数据结构 Quiz", 30);
        q.time_kind = "auto".into();
        let review = task("review", "数据结构复习");
        let now = time(29, 20);
        let list = rank(
            vec![q.clone(), review.clone()],
            &[],
            &[],
            now,
            &availability(),
            &settings(),
        );
        assert_eq!(list[0].task.id, "review");
        assert!(fixed_event(&q));
        q.time_kind = "deadline".into();
        assert!(!fixed_event(&q));
        let list = rank(vec![q, review], &[], &[], now, &availability(), &settings());
        assert_eq!(list[0].task.id, "quiz");
        assert!(!list[0].preparation.as_ref().unwrap().missing_task);
    }
    #[test]
    fn a_course_wide_review_project_does_not_replace_concrete_quiz_revision() {
        let mut broad = task("broad", "数据结构长期复习计划");
        broad.form = "main_quest".into();
        broad.importance = 5;
        let mut review = task("review", "数据结构复习第三章");
        review.estimated_min = Some(90);
        let course = Course {
            id: "c".into(),
            name: "数据结构".into(),
            teacher: None,
            location: None,
            color: None,
            weeks_mask: "1-30".into(),
            week_parity: "all".into(),
            slots: vec![],
        };
        let list = rank(
            vec![quiz("quiz", "数据结构 Quiz", 30), broad, review],
            &[],
            &[course],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert_eq!(list[0].task.id, "review");
        assert!(list
            .iter()
            .find(|r| r.task.id == "broad")
            .unwrap()
            .preparation
            .is_none());
    }
    #[test]
    fn generic_quiz_uses_its_course_parent_or_explicit_course_metadata() {
        let mut parent = task("course", "数据结构");
        parent.form = "main_quest".into();
        let mut q = quiz("quiz", "Quiz 1", 30);
        q.parent_id = Some("course".into());
        let mut review = task("review", "复习第三章");
        review.parent_id = Some("course".into());
        let course = Course {
            id: "c".into(),
            name: "数据结构".into(),
            teacher: None,
            location: None,
            color: None,
            weeks_mask: "1-30".into(),
            week_parity: "all".into(),
            slots: vec![],
        };
        let list = rank(
            vec![parent.clone(), q.clone(), review.clone()],
            &[],
            &[course.clone()],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert_eq!(list[0].task.id, "review");
        assert_eq!(list[0].preparation.as_ref().unwrap().event_id, "quiz");
        q.parent_id = None;
        q.notes = Some(r#"{"courseId":"c"}"#.into());
        review.parent_id = None;
        review.notes = q.notes.clone();
        let list = rank(
            vec![q, review],
            &[],
            &[course],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert_eq!(list[0].task.id, "review");
        assert!(!list[0].preparation.as_ref().unwrap().missing_task);
    }
    #[test]
    fn a_manually_deferred_parent_does_not_get_reopened_by_an_automatic_child_boost() {
        let mut parent = task("course", "数据结构");
        parent.form = "main_quest".into();
        parent.planned_date = Some("2026-12-01".into());
        let mut review = task("review", "数据结构复习");
        review.parent_id = Some("course".into());
        let list = rank(
            vec![quiz("quiz", "数据结构 Quiz", 30), parent, review],
            &[],
            &[],
            time(29, 10),
            &availability(),
            &settings(),
        );
        assert!(list.iter().all(|r| r.preparation.is_none()));
    }
    #[tokio::test]
    async fn actual_widget_data_chain_is_read_only_and_exports_weekend_fixtures() {
        let root =
            std::env::temp_dir().join(format!("xmission-widget-rank-{}", uuid::Uuid::new_v4()));
        let pool = crate::db::init_pool(&root).await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        let create = |title: &str,
                      form: &str,
                      importance: i64,
                      deadline: Option<String>,
                      kind: &str,
                      estimated: Option<i64>| {
            serde_json::from_value(serde_json::json!({"title":title,"form":form,"importance":importance,"deadline":deadline,"timeKind":kind,"estimatedMin":estimated})).unwrap()
        };
        let q = create_task_tx(
            &mut tx,
            create(
                "数据结构 Quiz 1",
                "encounter",
                4,
                Some(time(30, 9).to_rfc3339()),
                "event",
                Some(45),
            ),
        )
        .await
        .unwrap();
        let review = create_task_tx(
            &mut tx,
            create("数据结构复习", "side_quest", 3, None, "auto", Some(90)),
        )
        .await
        .unwrap();
        for i in 0..8 {
            create_task_tx(
                &mut tx,
                create(
                    &format!("长期高重要项目 {i}"),
                    "main_quest",
                    5,
                    None,
                    "auto",
                    None,
                ),
            )
            .await
            .unwrap();
        }
        let stale = create_task_tx(
            &mut tx,
            create(
                "两年前的过期事项",
                "encounter",
                5,
                Some("2024-01-01".into()),
                "deadline",
                Some(120),
            ),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sqlx::query("UPDATE tasks SET status='overdue' WHERE id=?")
            .bind(stale.id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO courses(id,name,weeks_mask,week_parity,created_at)VALUES('fixed-course','不可挪课程','1-30','all','2026-11-01T00:00:00Z')").execute(&pool).await.unwrap();
        for (day, a, b) in [
            (6, "08:00", "12:00"),
            (7, "13:00", "18:00"),
            (1, "08:00", "09:00"),
        ] {
            sqlx::query("INSERT INTO course_slots(id,course_id,weekday,start_time,end_time)VALUES(?,'fixed-course',?,?,?)").bind(uuid::Uuid::new_v4().to_string()).bind(day).bind(a).bind(b).execute(&pool).await.unwrap();
        }
        let before: Vec<Task> = sqlx::query_as("SELECT * FROM tasks ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let mut fixtures = vec![];
        for day in [28, 29] {
            let now = time(day, 10);
            let ranked = rank_db(&pool, now).await.unwrap();
            assert_eq!(ranked[0].task.id, review.id);
            assert_eq!(ranked[0].preparation.as_ref().unwrap().event_id, q.id);
            let ranked_again = rank_db(&pool, now).await.unwrap();
            assert_eq!(
                serde_json::to_value(&ranked).unwrap(),
                serde_json::to_value(ranked_again).unwrap()
            );
            let courses=crate::course::courses_on_date(&pool,now.date_naive()).await.unwrap().into_iter().flat_map(|c|c.slots.into_iter().filter(move |s|s.weekday==now.weekday().number_from_monday() as i64).map(move |s|serde_json::json!({"id":c.id,"name":c.name,"startTime":s.start_time,"endTime":s.end_time,"location":null}))).collect::<Vec<_>>();
            fixtures.push(serde_json::json!({"name":format!("weekend-{day}"),"now":now.to_rfc3339(),"tasks":before,"ranked":ranked,"courses":courses}));
        }
        sqlx::query("DELETE FROM tasks WHERE id=?")
            .bind(&review.id)
            .execute(&pool)
            .await
            .unwrap();
        let no_review: Vec<Task> = sqlx::query_as("SELECT * FROM tasks ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let ranked = rank_db(&pool, time(28, 10)).await.unwrap();
        assert!(
            ranked
                .iter()
                .find(|r| r.task.id == q.id)
                .unwrap()
                .preparation
                .as_ref()
                .unwrap()
                .missing_task
        );
        fixtures.push(serde_json::json!({"name":"weekend-missing-review","now":time(28,10).to_rfc3339(),"tasks":no_review,"ranked":ranked,"courses":[{"id":"fixed-course","name":"不可挪课程","startTime":"08:00","endTime":"12:00","location":null}]}));
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM planning_schedule")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 0);
        let reward: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM xp_ledger")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(reward, 0);
        let after: Vec<Task> = sqlx::query_as("SELECT * FROM tasks ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&after).unwrap(),
            serde_json::to_value(&no_review).unwrap()
        );
        if let Some(path) = std::env::var_os("XMISSION_WIDGET_FIXTURE_OUT") {
            std::fs::write(path, serde_json::to_vec_pretty(&fixtures).unwrap()).unwrap()
        }
        pool.close().await;
        let _ = std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn withdrawal_only_cleans_automatic_schedule_rows_preserving_manual_calendar_and_tasks() {
        let root =
            std::env::temp_dir().join(format!("xmission-widget-retire-{}", uuid::Uuid::new_v4()));
        let pool = crate::db::init_pool(&root).await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        let t=create_task_tx(&mut tx,serde_json::from_value(serde_json::json!({"title":"人工计划","form":"encounter","deadline":"2026-11-30","timeKind":"deadline"})).unwrap()).await.unwrap();
        tx.commit().await.unwrap();
        for key in ["auto:old-generated", "task:manually-adopted"] {
            sqlx::query("INSERT INTO planning_schedule(entity_key,task_id,starts_at,ends_at,signature,created_at)VALUES(?,?,'2026-11-29T10:00:00','2026-11-29T11:00:00','test','test')").bind(key).bind(&t.id).execute(&pool).await.unwrap();
        }
        super::super::retire_automatic_slots(&pool).await.unwrap();
        let keys: Vec<String> = sqlx::query_scalar("SELECT entity_key FROM planning_schedule")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(keys, vec!["task:manually-adopted"]);
        let deadline: Option<String> = sqlx::query_scalar("SELECT deadline FROM tasks WHERE id=?")
            .bind(&t.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(deadline, Some("2026-11-30".into()));
        pool.close().await;
        let _ = std::fs::remove_dir_all(root);
    }
}
