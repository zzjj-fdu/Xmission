use super::{Binding, Snapshot};
use chrono::NaiveDate;
use serde_json::{json, Value};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::collections::{HashMap, HashSet};

type DateRange = (NaiveDate, NaiveDate);

fn date(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

fn context(value: &str) -> Option<(&str, u64)> {
    let (kind, id) = value.split_once('_')?;
    let id = id.parse().ok()?;
    (id > 0 && matches!(kind, "course" | "user" | "group" | "account")).then_some((kind, id))
}

/// Absent items are eligible only in matching completed calendar scopes.
/// Term names and a partial course list are never used as enrollment evidence.
pub(super) async fn reconcile(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &Binding,
    snapshot: &Snapshot,
    received: &HashSet<(String, String)>,
    today: NaiveDate,
) -> Result<usize, String> {
    let key = binding.key();
    let eligible: HashSet<u64> = snapshot
        .courses
        .iter()
        .chain(&snapshot.unknown_courses)
        .filter_map(|course| course["id"].as_u64())
        .collect();
    let unavailable: HashSet<u64> = snapshot
        .unavailable_courses
        .iter()
        .map(|course| course.course_id)
        .collect();
    let roster = snapshot
        .active_course_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect::<HashSet<_>>())
        .filter(|ids| !ids.contains(&0) && eligible.union(&unavailable).all(|id| ids.contains(id)));
    let reviewed: HashSet<u64> = snapshot
        .course_coverage
        .iter()
        .filter(|row| row.events)
        .map(|row| row.course_id)
        .collect();
    let mut windows: HashMap<String, Vec<DateRange>> = HashMap::new();
    let mut partial = roster.is_none() || !unavailable.is_empty();
    for row in &snapshot.event_coverage {
        if !eligible.contains(&row.course_id)
            || unavailable.contains(&row.course_id)
            || !reviewed.contains(&row.course_id)
        {
            continue;
        }
        if !matches!(
            row.basis.as_str(),
            "official_term_dates" | "requested_window_unknown_term"
        ) {
            partial = true;
            continue;
        }
        if let (Some(start), Some(end)) = (date(&row.start), date(&row.end)) {
            if start <= end {
                windows
                    .entry(format!("course_{}", row.course_id))
                    .or_default()
                    .push((start, end));
            }
        }
    }
    for row in &snapshot.calendar_coverage {
        if !row.complete {
            partial = true;
            continue;
        }
        if !matches!(context(&row.scope), Some(("user" | "group" | "account", _))) {
            continue;
        }
        if let (Some(start), Some(end)) = (
            row.start.as_deref().and_then(date),
            row.end.as_deref().and_then(date),
        ) {
            if start <= end {
                windows
                    .entry(row.scope.clone())
                    .or_default()
                    .push((start, end));
            }
        }
    }
    for ranges in windows.values_mut() {
        ranges.sort_unstable();
        let mut joined: Vec<DateRange> = Vec::new();
        for (start, end) in ranges.drain(..) {
            if let Some(last) = joined.last_mut() {
                if start <= last.1.succ_opt().unwrap_or(last.1) {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            joined.push((start, end));
        }
        *ranges = joined;
    }
    partial |= eligible
        .iter()
        .any(|course| !windows.contains_key(&format!("course_{course}")));
    sqlx::query(
        "INSERT INTO canvas_sync_schedule_receipts(binding,partial) VALUES(?,?)
        ON CONFLICT(binding) DO UPDATE SET partial=excluded.partial",
    )
    .bind(&key)
    .bind(partial)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    let stored: Vec<(String, String, String, String, bool)> = sqlx::query_as(
        "SELECT context_code,remote_id,starts_at,ends_at,all_day FROM canvas_sync_calendar
         WHERE binding=?",
    )
    .bind(&key)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    let mut changes = 0;
    for (scope, id, start, end, all_day) in stored {
        if received.contains(&(scope.clone(), id.clone())) {
            changes+=sqlx::query("DELETE FROM canvas_sync_calendar_retired WHERE binding=? AND context_code=? AND remote_id=?")
                .bind(&key).bind(&scope).bind(&id).execute(&mut **tx).await.map_err(|e|e.to_string())?.rows_affected() as usize;
            continue;
        }
        let Some(first) = start.get(..10).and_then(date) else {
            continue;
        };
        let Some(last) = end.get(..10).and_then(date) else {
            continue;
        };
        let dropped = matches!(context(&scope),Some(("course",course)) if roster.as_ref().is_some_and(|ids|!ids.contains(&course)))
            && (last > today || last == today && !all_day);
        // For timed events, leave a one-day margin at both boundaries because
        // the campus timezone used in the query can differ from the device.
        // All-day dates already use the school's civil date.
        let covered = windows.get(&scope).is_some_and(|ranges| {
            ranges.iter().any(|(from, to)| {
                if all_day {
                    *from <= first && first <= *to
                } else {
                    *from < first && first < *to
                }
            })
        });
        if dropped || covered {
            changes+=sqlx::query("INSERT OR IGNORE INTO canvas_sync_calendar_retired(binding,context_code,remote_id) VALUES(?,?,?)")
                .bind(&key).bind(&scope).bind(&id).execute(&mut **tx).await.map_err(|e|e.to_string())?.rows_affected() as usize;
        }
    }
    Ok(changes)
}

pub async fn review(pool: &SqlitePool, binding: &Binding) -> Result<Value, String> {
    let row:(bool,i64,Option<bool>,Option<i64>,Option<String>)=sqlx::query_as(
        "SELECT COALESCE(p.enabled,1),
          (SELECT COUNT(*) FROM canvas_sync_schedule_hidden h WHERE h.binding=b.binding),
          r.partial,b.last_success,b.last_error
         FROM canvas_sync_bindings b LEFT JOIN canvas_sync_schedule_preferences p ON p.binding=b.binding
         LEFT JOIN canvas_sync_schedule_receipts r ON r.binding=b.binding WHERE b.binding=?"
    ).bind(binding.key()).fetch_optional(pool).await.map_err(|e|e.to_string())?
        .unwrap_or((true,0,None,None,None));
    let phase = if row.4.is_some() {
        "cached"
    } else {
        match row.2 {
            Some(false) => "current",
            Some(true) => "partial",
            None => "pending",
        }
    };
    Ok(
        json!({"connected":true,"enabled":row.0,"hiddenCount":row.1,"phase":phase,"lastSuccess":row.3}),
    )
}

pub async fn set_enabled(
    pool: &SqlitePool,
    binding: &Binding,
    enabled: bool,
    current: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    sqlx::query(
        "INSERT INTO canvas_sync_schedule_preferences(binding,enabled) VALUES(?,?)
        ON CONFLICT(binding) DO UPDATE SET enabled=excluded.enabled",
    )
    .bind(binding.key())
    .bind(enabled)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    current()?;
    tx.commit().await.map_err(|e| e.to_string())
}

pub async fn set_hidden(
    pool: &SqlitePool,
    binding: &Binding,
    id: &str,
    current: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    if id.len() > 512 {
        return Err("学校日程标识无效".into());
    }
    let (key, scope, remote): (String, String, String) =
        serde_json::from_str(id.strip_prefix("canvas:").ok_or("学校日程标识无效")?)
            .map_err(|_| "学校日程标识无效")?;
    if key != binding.key() {
        return Err("学校账号已变化".into());
    }
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    let inserted=sqlx::query("INSERT OR IGNORE INTO canvas_sync_schedule_hidden(binding,context_code,remote_id)
        SELECT binding,context_code,remote_id FROM canvas_sync_calendar WHERE binding=? AND context_code=? AND remote_id=?")
        .bind(key).bind(scope).bind(remote).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    if inserted.rows_affected() == 0 {
        return Err("学校日程已隐藏或已变化".into());
    }
    current()?;
    tx.commit().await.map_err(|e| e.to_string())
}

pub async fn restore_hidden(
    pool: &SqlitePool,
    binding: &Binding,
    current: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    sqlx::query("DELETE FROM canvas_sync_schedule_hidden WHERE binding=?")
        .bind(binding.key())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    current()?;
    tx.commit().await.map_err(|e| e.to_string())
}
