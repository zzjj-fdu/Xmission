use super::{pages_at, Credential, ORIGIN};
use chrono::{DateTime, FixedOffset, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(super) async fn read(
    credential: &Credential,
    start: NaiveDate,
    end: NaiveDate,
    now: DateTime<Utc>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(Vec<Value>, Option<u16>), String> {
    let zone = FixedOffset::east_opt(8 * 3600).unwrap();
    let midnight = |day: NaiveDate| {
        zone.from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let from = now.max(midnight(start));
    let Some(day_after_end) = end.succ_opt() else {
        return Err("校园待办日期无效".into());
    };
    let until = midnight(day_after_end);
    if from >= until {
        return Ok((Vec::new(), None));
    }
    read_at(credential, ORIGIN, from, until, check).await
}

async fn read_at(
    credential: &Credential,
    origin: &str,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(Vec<Value>, Option<u16>), String> {
    // Canvas Planner uses bookmark pagination. Leave the first page at the API default.
    let url = format!(
        "{origin}/api/v1/planner/items?start_date={}&end_date={}&filter=incomplete_items&per_page=50",
        from.to_rfc3339_opts(SecondsFormat::Secs, true),
        until.to_rfc3339_opts(SecondsFormat::Secs, true),
    );
    let pages = pages_at(credential, url, check, true).await?;
    if let Some(status) = pages.unavailable {
        return Ok((Vec::new(), Some(status)));
    }
    let mut seen = HashSet::new();
    let items = pages
        .items
        .iter()
        .filter_map(|row| {
            let item = normalize(row, from, until)?;
            let key = (
                item["kind"].as_str()?.to_owned(),
                item["course_id"].as_u64(),
                item["id"].as_u64()?,
            );
            seen.insert(key).then_some(item)
        })
        .collect();
    Ok((items, None))
}

fn id(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|id| *id > 0)
}

fn normalize(row: &Value, from: DateTime<Utc>, until: DateTime<Utc>) -> Option<Value> {
    let kind = row["plannable_type"].as_str()?;
    let object = &row["plannable"];
    if row["planner_override"]["marked_complete"] == true || object["workflow_state"] == "deleted" {
        return None;
    }
    let date = match kind {
        // For notes and ungraded content plannable_date may be created_at or posted_at.
        "planner_note" | "wiki_page" => object["todo_date"].as_str(),
        "discussion_topic" => object["due_at"]
            .as_str()
            .or_else(|| object["todo_date"].as_str()),
        "quiz" | "sub_assignment" | "assessment_request" => row["plannable_date"]
            .as_str()
            .or_else(|| object["due_at"].as_str())
            .or_else(|| object["todo_date"].as_str()),
        // Course assignments and timed calendar events already have their own import paths.
        _ => return None,
    }?;
    let due = DateTime::parse_from_rfc3339(date).ok()?.with_timezone(&Utc);
    if due < from || due >= until {
        return None;
    }
    let title = object["title"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    Some(json!({
        "id": id(&object["id"]).or_else(|| id(&row["plannable_id"]))?,
        "kind": kind,
        "course_id": id(&row["course_id"]).or_else(|| id(&object["course_id"])),
        "title": title,
        "due_at": date,
        "assignment_id": id(&object["assignment_id"]).or_else(|| id(&row["planner_override"]["assignment_id"]))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_sync::PlannerItem;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn planner_reads_bookmarks_and_preserves_store_contract() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let date = "2026-12-05T09:00:00+08:00";
        let personal = json!({"plannable_type":"planner_note", "plannable_id":"19", "plannable":{
            "title":"合成计划", "todo_date":date, "details":"不进入快照"
        }});
        let first = json!([
            personal,
            {"plannable_type":"wiki_page", "plannable_id":"22", "plannable_date":date,
                "plannable":{"title":"刚创建，没有截止时间"}},
            {"plannable_type":"calendar_event", "plannable_id":"32", "plannable_date":date,
                "plannable":{"title":"由日历处理"}}
        ]);
        let second = json!([
            personal,
            {"plannable_type":"quiz", "plannable_id":"28", "plannable_date":date, "course_id":"7",
                "plannable":{"title":"合成测验", "assignment_id":"17", "due_at":"2026-12-04T01:00:00Z"}},
            {"plannable_type":"planner_note", "plannable_id":"20", "planner_override":{"marked_complete":true},
                "plannable":{"title":"已完成", "todo_date":date}},
            {"plannable_type":"planner_note", "plannable_id":"21",
                "plannable":{"title":"范围外", "todo_date":"2026-12-06T00:00:00Z"}}
        ]);
        let server = tokio::spawn(async move {
            let first_path = "/api/v1/planner/items?start_date=2026-12-02T00:00:00Z&end_date=2026-12-06T00:00:00Z&filter=incomplete_items&per_page=50";
            for (path, status, link, body) in [
                (
                    first_path,
                    "200 OK",
                    "Link: </api/v1/planner/items?page=synthetic-bookmark>; rel=\"next\"\r\n",
                    first,
                ),
                (
                    "/api/v1/planner/items?page=synthetic-bookmark",
                    "200 OK",
                    "",
                    second,
                ),
                (first_path, "404 Not Found", "", json!({})),
                (first_path, "401 Unauthorized", "", json!({})),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    assert!(request.len() < 8192);
                    request.push(socket.read_u8().await.unwrap());
                }
                let request = String::from_utf8(request).unwrap();
                assert!(request.starts_with(&format!("GET {path} HTTP/1.1\r\n")));
                assert!(request
                    .to_ascii_lowercase()
                    .contains("cookie: synthetic=x\r\n"));
                let body = body.to_string();
                socket.write_all(format!("HTTP/1.1 {status}\r\n{link}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let credential = Credential {
            cookie: "synthetic=x".into(),
            csrf: String::new(),
            canvas_id: 1,
        };
        let from = "2026-12-02T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let until = "2026-12-06T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let (rows, status) = read_at(&credential, &origin, from, until, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(status, None);
        let items: Vec<PlannerItem> = serde_json::from_value(json!(rows)).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            (items[0].id, items[0].kind.as_str(), items[0].course_id),
            (19, "planner_note", None)
        );
        assert_eq!(items[0].due_at.as_deref(), Some(date));
        assert_eq!(
            (items[1].id, items[1].course_id, items[1].assignment_id),
            (28, Some(7), Some(17))
        );
        assert_eq!(items[1].due_at.as_deref(), Some(date));
        assert_eq!(
            read_at(&credential, &origin, from, until, &|| Ok(()))
                .await
                .unwrap(),
            (Vec::new(), Some(404))
        );
        assert!(read_at(&credential, &origin, from, until, &|| Ok(()))
            .await
            .unwrap_err()
            .starts_with("CANVAS_LOGIN_REQUIRED:"));
        server.await.unwrap();
    }
}
