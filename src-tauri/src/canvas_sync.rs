//! Original-product Canvas synchronization and durable local delivery.
mod files;
pub(crate) mod runtime;
mod schedule;
mod store;
#[cfg(test)]
mod tests;

use chrono::{DateTime, FixedOffset, Timelike};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub use runtime::start;
pub use store::{calendar_items, calendar_range, init};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub source: String,
    pub account_id: u64,
    pub epoch: u64,
}

impl Binding {
    pub fn key(&self) -> String {
        serde_json::to_string(&(&self.source, self.account_id))
            .expect("string and integer serialize")
    }
    fn validate(&self) -> Result<(), String> {
        let url = reqwest::Url::parse(&self.source).map_err(|_| "学校来源无效")?;
        if url.scheme() != "https"
            || url.origin().ascii_serialization() != self.source
            || !url.username().is_empty()
            || url.password().is_some()
            || self.account_id == 0
        {
            return Err("学校来源或账号无效".into());
        }
        Ok(())
    }
}

/// Slots use local civil time, so one run catches up all missed slots after sleep.
pub fn latest_slot(now: DateTime<FixedOffset>) -> String {
    let hour = now.hour();
    let (date, slot) = if hour >= 18 {
        (now.date_naive(), 18)
    } else if hour >= 12 {
        (now.date_naive(), 12)
    } else if hour >= 8 {
        (now.date_naive(), 8)
    } else {
        (now.date_naive().pred_opt().unwrap_or(now.date_naive()), 18)
    };
    format!("{date}T{slot:02}:00")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Assignment {
    pub id: u64,
    pub course_id: u64,
    pub title: String,
    pub due_at: Option<String>,
    pub submitted_at: Option<String>,
    #[serde(default)]
    pub workflow_state: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event {
    pub id: u64,
    #[serde(default)]
    pub course_id: u64,
    pub title: String,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub location_name: Option<String>,
    #[serde(default)]
    pub all_day: bool,
    pub all_day_date: Option<String>,
    pub end_date: Option<String>,
    pub context_code: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct File {
    pub id: u64,
    pub course_id: u64,
    pub assignment_id: Option<u64>,
    pub event_id: Option<u64>,
    #[serde(default)]
    pub assignment_ids: Vec<u64>,
    #[serde(default)]
    pub event_ids: Vec<u64>,
    pub display_name: String,
    pub size: u64,
    pub updated_at: Option<String>,
    pub category: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Snapshot {
    pub complete: bool,
    #[serde(default)]
    pub courses: Vec<serde_json::Value>,
    #[serde(default, rename = "unknownCourses")]
    pub unknown_courses: Vec<serde_json::Value>,
    #[serde(default, rename = "courseCoverage")]
    pub course_coverage: Vec<CourseCoverage>,
    #[serde(default, rename = "unavailableCourses")]
    pub unavailable_courses: Vec<UnavailableCourse>,
    /// Complete active student roster, before any filtering by term or permissions.
    #[serde(default, rename = "activeCourseIds")]
    pub active_course_ids: Option<Vec<u64>>,
    #[serde(default, rename = "eventCoverage")]
    pub event_coverage: Vec<CourseEventCoverage>,
    #[serde(default, rename = "calendarCoverage")]
    pub calendar_coverage: Vec<CalendarCoverage>,
    pub assignments: Vec<Assignment>,
    pub events: Vec<Event>,
    #[serde(default, rename = "visibleEvents")]
    pub visible_events: Vec<Event>,
    #[serde(default, rename = "plannerItems")]
    pub planner_items: Vec<PlannerItem>,
    #[serde(deserialize_with = "read_available_files")]
    pub files: Vec<File>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CourseEventCoverage {
    pub course_id: u64,
    pub start: String,
    pub end: String,
    pub basis: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CalendarCoverage {
    pub scope: String,
    pub start: Option<String>,
    pub end: Option<String>,
    pub complete: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UnavailableCourse {
    pub course_id: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PlannerItem {
    pub id: u64,
    pub kind: String,
    pub course_id: Option<u64>,
    pub title: String,
    pub due_at: Option<String>,
    pub assignment_id: Option<u64>,
}

fn read_available_files<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<File>, D::Error> {
    let rows = Vec::<serde_json::Value>::deserialize(deserializer)?;
    if rows.len() > 20000 {
        return Err(serde::de::Error::custom("附件记录超过同步上限"));
    }
    Ok(rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<File>(row).ok())
        .filter(|file| file.id > 0 && file.course_id > 0 && file.size <= i64::MAX as u64)
        .collect())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CourseCoverage {
    pub course_id: u64,
    pub assignments: bool,
    pub events: bool,
    pub files: bool,
    #[serde(default, rename = "filesStatus")]
    pub files_status: Option<u16>,
    #[serde(default, rename = "unavailableFileIds")]
    pub unavailable_file_ids: Vec<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub task_id: Option<String>,
    pub course_id: Option<String>,
    pub paths: Vec<String>,
}

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub baseline: bool,
    pub tasks: usize,
    pub events: usize,
    pub files: usize,
}

pub async fn pending_notices(pool: &SqlitePool, binding: &Binding) -> Result<Vec<Notice>, String> {
    store::pending_notices(pool, binding).await
}
