use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;

const TTL_MS: i64 = 5 * 60 * 1000;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    task_id: String,
    title: String,
    start_minute: u16,
    end_minute: u16,
    kind: Kind,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Scheduled,
    Suggested,
}

fn valid_time(day: &str, generated: i64, now: &DateTime<Local>) -> bool {
    day == now.date_naive().to_string()
        && DateTime::from_timestamp_millis(generated)
            .is_some_and(|instant| instant.with_timezone(&Local).date_naive() == now.date_naive())
        && generated <= now.timestamp_millis()
        && generated > now.timestamp_millis() - TTL_MS
}

#[cfg(not(test))]
#[tauri::command]
pub async fn publish_daily_agenda(
    state: tauri::State<'_, SqlitePool>,
    window: tauri::WebviewWindow,
    date: String,
    generated_at_ms: i64,
    entries: Vec<Entry>,
) -> Result<(), String> {
    if crate::product::OFFICE || !matches!(window.label(), "main" | "widget") {
        return Err("仅原版任务窗口可发布今日安排".into());
    }
    publish(state.inner(), &date, generated_at_ms, entries, Local::now()).await
}

async fn publish(
    pool: &SqlitePool,
    date: &str,
    generated: i64,
    mut entries: Vec<Entry>,
    now: DateTime<Local>,
) -> Result<(), String> {
    if !valid_time(date, generated, &now) {
        return Ok(());
    }
    if entries.len() > 1000
        || entries.iter().any(|entry| {
            entry.task_id.is_empty()
                || entry.task_id.len() > 128
                || entry.title.len() > 16384
                || entry.start_minute >= entry.end_minute
                || entry.end_minute > 1440
        })
    {
        return Err("今日安排行无效".into());
    }
    entries.sort_by_key(|entry| entry.start_minute);
    let encoded = serde_json::to_string(&entries).map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO daily_agenda_snapshot(id,day,generated_at_ms,entries) VALUES(1,?,?,?)
        ON CONFLICT(id) DO UPDATE SET day=excluded.day, generated_at_ms=excluded.generated_at_ms,
        entries=excluded.entries
        WHERE excluded.generated_at_ms > daily_agenda_snapshot.generated_at_ms
           OR daily_agenda_snapshot.generated_at_ms > ?",
    )
    .bind(date)
    .bind(generated)
    .bind(encoded)
    .bind(now.timestamp_millis())
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) async fn read(pool: &SqlitePool, now: DateTime<Local>) -> Result<Value, String> {
    let day = now.date_naive().to_string();
    let unavailable = || json!({"date":day,"entries":[],"snapshotAvailable":false});
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    // The standalone Agent can open a pre-upgrade database before the UI runs migrations.
    let has_snapshot_table: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='daily_agenda_snapshot')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if !has_snapshot_table {
        return Ok(unavailable());
    }
    let snapshot: Option<(String, i64, String)> =
        sqlx::query_as("SELECT day,generated_at_ms,entries FROM daily_agenda_snapshot WHERE id=1")
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    let Some((_, _, encoded)) =
        snapshot.filter(|(date, generated, _)| valid_time(date, *generated, &now))
    else {
        return Ok(unavailable());
    };
    let mut entries: Vec<Entry> = serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
    let active: Vec<crate::models::Task> = sqlx::query_as(
        "SELECT * FROM tasks WHERE id IN (SELECT json_extract(value,'$.taskId') FROM json_each(?))
         AND status IN ('open','doing','overdue')",
    )
    .bind(&encoded)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let recommendations_enabled: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM settings WHERE key='auto_schedule_enabled' AND value='false')")
        .fetch_one(&mut *tx).await.map_err(|e| e.to_string())?;
    let task_day = crate::gamification::task_day(now);
    let minute = (now.hour() * 60 + now.minute()) as u16;
    entries.retain_mut(|entry| {
        if entry.end_minute <= minute
            || (!recommendations_enabled && matches!(entry.kind, Kind::Suggested))
        {
            return false;
        }
        let Some(task) = active.iter().find(|task| task.id == entry.task_id) else {
            return false;
        };
        if crate::recurring::compute_done_today(task, task_day) {
            return false;
        }
        entry.title.clone_from(&task.title);
        true
    });
    Ok(json!({"date":day,"entries":entries,"snapshotAvailable":true}))
}

#[cfg(all(test, not(feature = "office")))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn agent_context_reads_latest_active_rows_from_its_own_database() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        let now = Local::now();
        let day = now.date_naive().to_string();
        let generated = now.timestamp_millis();
        let task = crate::agent_tools::call(
            &pool,
            "xmission_create_task",
            json!({"requestId":"agenda-fixture","input":{"title":"合成排程测试"}}),
        )
        .await
        .unwrap();
        let id = task["task"]["id"].as_str().unwrap();
        let rows = vec![
            Entry {
                task_id: id.into(),
                title: "合成排程测试".into(),
                start_minute: 0,
                end_minute: 1440,
                kind: Kind::Suggested,
            },
            Entry {
                task_id: id.into(),
                title: "合成排程测试".into(),
                start_minute: 0,
                end_minute: 1440,
                kind: Kind::Scheduled,
            },
        ];
        publish(&pool, &day, generated, rows, now).await.unwrap();
        publish(&pool, &day, generated - 100, vec![], now)
            .await
            .unwrap();
        let result = crate::agent_tools::call(&pool, "xmission_get_context", json!({}))
            .await
            .unwrap();
        assert_eq!(result["dailyAgenda"]["snapshotAvailable"], true);
        assert_eq!(result["dailyAgenda"]["entries"][0]["taskId"], id);
        assert_eq!(result["dailyAgenda"]["entries"][0]["kind"], "suggested");
        assert_eq!(result["dailyAgenda"]["entries"][1]["kind"], "scheduled");
        sqlx::query("UPDATE tasks SET status='done' WHERE id=?")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(read(&pool, now).await.unwrap()["entries"], json!([]));
        assert_eq!(
            read(&pool, now + chrono::Duration::minutes(6))
                .await
                .unwrap()["snapshotAvailable"],
            false
        );
        let other = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&other).await.unwrap();
        assert_eq!(read(&other, now).await.unwrap()["snapshotAvailable"], false);
    }
}
