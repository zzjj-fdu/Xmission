use super::*;
use crate::diagnostics::{ErrorCode, Module, Span, Step, Window};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Listener, Manager, State, WebviewWindow};

static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static STARTED: AtomicBool = AtomicBool::new(false);
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
static DIRECTORY_FAILURE: std::sync::Mutex<Option<(std::path::PathBuf, String)>> =
    std::sync::Mutex::new(None);

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Status {},
    Sync {},
    Notices {},
    Ack { ids: Vec<String> },
    Files {},
    Summary {},
    OpenDirectory {},
    Download { ids: Vec<String> },
    DownloadRemote { course_id: u64, file_id: u64 },
    Calendar { start: String, end: String },
    ScheduleReview {},
    SetScheduleEnabled { enabled: bool },
    HideScheduleEvent { id: String },
    RestoreScheduleEvents {},
}

#[cfg(test)]
#[test]
fn request_does_not_accept_arbitrary_paths_or_account_overrides() {
    for value in [
        json!({"type":"download","ids":["id"],"path":"C:/outside"}),
        json!({"type":"sync","accountId":12}),
        json!({"type":"files","source":"https://other.example"}),
        json!({"type":"openDirectory","path":"C:/outside"}),
        json!({"type":"summary","accountId":12}),
    ] {
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
}

fn local(b: &crate::original_fudan::CanvasBinding) -> Binding {
    Binding {
        source: b.source.clone(),
        account_id: b.account_id,
        epoch: b.epoch,
    }
}

pub(super) fn session_failed(error: &str) -> bool {
    error.starts_with("CANVAS_LOGIN_REQUIRED:")
        || matches!(
            error,
            "校方会话已过期，请重新登录" | "校方账号已变化，请重新连接" | "校方连接已失效"
        )
}

async fn run(app: &AppHandle, pool: &SqlitePool, force: bool) -> Result<Value, String> {
    let guard = RUNNING.try_lock().map_err(|_| "同步正在进行")?;
    let Some(remote) = crate::original_fudan::canvas_binding(app)? else {
        let changed = sqlx::query(
            "UPDATE canvas_sync_active SET binding=NULL WHERE id=1 AND binding IS NOT NULL",
        )
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
        if changed.rows_affected() > 0 {
            let _ = app.emit("courses-changed", ());
        }
        return Ok(json!({"connected":false}));
    };
    let binding = local(&remote);
    crate::original_fudan::canvas_binding_current(&remote)?;
    let directory = dirs::desktop_dir()
        .ok_or_else(|| "找不到系统桌面".to_string())
        .and_then(|desktop| ensure_materials_directory(&desktop));
    let previous: Option<String> =
        sqlx::query_scalar("SELECT binding FROM canvas_sync_active WHERE id=1")
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?
            .flatten();
    store::activate(pool, &binding).await?;
    if previous.as_deref() != Some(&binding.key()) {
        let _ = app.emit("courses-changed", ());
    }
    let now = chrono::Local::now().fixed_offset();
    let mut changes = Changes::default();
    if let Some(token) = store::claim(pool, &binding, now, force).await? {
        let span = Span::begin(Window::Background, Module::Sync, Step::SyncPull);
        let result = async {
            let date = now.date_naive();
            let start = (date - chrono::Duration::days(92)).to_string();
            let end = (date + chrono::Duration::days(92)).to_string();
            let snapshot = crate::original_fudan::canvas_snapshot(&remote, &start, &end).await?;
            span.checkpoint(Step::CourseSync, None);
            let snapshot: Snapshot = serde_json::from_value(snapshot).map_err(|_| {
                span.checkpoint(Step::SyncApply, Some(ErrorCode::InvalidResponse));
                "学校同步数据格式无效"
            })?;
            store::apply(pool, &binding, &token, &snapshot, now, || {
                crate::original_fudan::canvas_binding_current(&remote)
            })
            .await.inspect_err(|_| span.checkpoint(Step::SyncApply, Some(ErrorCode::StorageFailed)))
        };
        match tokio::time::timeout(std::time::Duration::from_secs(240), result).await {
            Ok(Ok(value)) => {
                changes = value;
                span.finish(None);
            }
            failure => {
                let needs_login = matches!(failure, Ok(Err(ref error)) if session_failed(error));
                store::failed(
                    pool,
                    &binding,
                    &token,
                    chrono::Utc::now().timestamp(),
                    needs_login,
                )
                .await?;
                if let Ok(root) = &directory {
                    if let Some(desktop) = root.parent() {
                        let _ =
                            files::ensure_assignment_directories(pool, &binding, desktop, &|| {
                                crate::original_fudan::canvas_binding_current(&remote)
                            })
                            .await;
                    }
                }
                let code = match &failure {
                    _ if needs_login => ErrorCode::SessionUnavailable,
                    Err(_) => ErrorCode::NetworkTimeout,
                    Ok(Err(e)) if e.contains("超时") => ErrorCode::NetworkTimeout,
                    Ok(Err(e)) if e.contains("网络") || e.contains("连接失败") => ErrorCode::ConnectionFailed,
                    Ok(Err(e)) if e.contains("格式") || e.contains("响应") => ErrorCode::InvalidResponse,
                    Ok(Err(e)) if e.contains("权限") => ErrorCode::AccessDenied,
                    _ => ErrorCode::OperationFailed,
                };
                span.finish(Some(code));
                drop(guard);
                let _ = app.emit("canvas-sync-changed", json!({"state":"failed"}));
                return Err(if needs_login {
                    "校园登录已失效，请重新连接"
                } else {
                    "同步未完成，已保留现有任务和材料，请稍后重试"
                }
                .into());
            }
        }
    }
    if changes.tasks > 0 {
        let _ = app.emit("tasks-changed", ());
    }
    if changes.events > 0 {
        let _ = app.emit("courses-changed", ());
    }
    let needs_login: bool =
        sqlx::query_scalar("SELECT needs_login FROM canvas_sync_bindings WHERE binding=?")
            .bind(binding.key())
            .fetch_one(pool)
            .await
            .map_err(|e| e.to_string())?;
    let delivery = match directory {
        Ok(root) => {
            let desktop = root.parent().ok_or("系统桌面目录不可用")?;
            files::ensure_assignment_directories(pool, &binding, desktop, &|| {
                crate::original_fudan::canvas_binding_current(&remote)
            })
            .await?;
            if needs_login {
                Ok(json!({"downloaded":0,"failed":0}))
            } else {
                files::deliver(pool, &binding, &remote, None).await
            }
        }
        Err(error) => Err(error),
    };
    crate::original_fudan::canvas_binding_current(&remote)?;
    drop(guard);
    // A completion signal also ends the settings busy state on unchanged runs.
    // The pet only shows persisted notices; this refresh never creates one.
    let _ = app.emit("canvas-sync-changed", json!({"state":"checked"}));
    Ok(
        json!({"connected":true,"changes":changes,"delivery":delivery.unwrap_or_else(|_|json!({"downloaded":0,"failed":0,"error":"课程材料未能保存，请查看文件夹状态"}))}),
    )
}

pub fn start(app: AppHandle) {
    if crate::product::OFFICE || STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    app.listen("fudan-login-complete", |_| WAKE.notify_one());
    app.listen("fudan-connection-changed", |_| WAKE.notify_one());
    tauri::async_runtime::spawn(async move {
        let pool = app.state::<SqlitePool>().inner().clone();
        // One immediate run catches missed slots. No per-missed-slot replay after sleep.
        loop {
            let _ = run(&app, &pool, false).await;
            tokio::select! {
                _=tokio::time::sleep(std::time::Duration::from_secs(60))=>{},
                _=WAKE.notified()=>{},
            }
        }
    });
}

fn ensure_materials_directory(desktop: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let result = files::materials_directory(desktop, true);
    if let Ok(mut recent) = DIRECTORY_FAILURE.lock() {
        *recent = result
            .as_ref()
            .err()
            .map(|error| (desktop.to_owned(), error.clone()));
    }
    result
}

#[cfg(not(test))]
fn with_directory(mut value: Value) -> Value {
    let desktop = dirs::desktop_dir();
    let result = desktop
        .as_deref()
        .ok_or_else(|| "找不到系统桌面".to_string())
        .and_then(|path| {
            files::materials_directory(path, false).map_err(|error| {
                if error != "正在准备小狐狸文件夹" {
                    return error;
                }
                DIRECTORY_FAILURE
                    .lock()
                    .ok()
                    .and_then(|recent| {
                        recent
                            .as_ref()
                            .filter(|(attempted, _)| attempted == path)
                            .map(|(_, failure)| failure.clone())
                    })
                    .unwrap_or(error)
            })
        });
    value["directoryPath"] = json!(desktop.map(|path| path.join("小狐狸")));
    value["directoryReady"] = json!(result.is_ok());
    value["directoryError"] = json!(result.err());
    value
}

#[cfg(not(test))]
async fn summary(pool: &SqlitePool, binding: &Binding) -> Result<Value, String> {
    let key = binding.key();
    const TASKS:&str="WITH upcoming AS (
        SELECT t.id,t.title,t.deadline,s.course_id FROM canvas_sync_tasks s
        JOIN tasks t ON t.id=s.task_id JOIN canvas_sync_courses c ON c.binding=s.binding AND c.remote_id=s.course_id
        WHERE s.binding=?1 AND s.submitted=0 AND t.status IN ('open','doing','overdue')
        AND c.period IN ('current','unknown','unavailable')
        UNION ALL SELECT t.id,t.title,t.deadline,COALESCE(p.course_id,'') FROM canvas_sync_planner p
        JOIN tasks t ON t.id=p.task_id WHERE p.binding=?1 AND t.status IN ('open','doing','overdue')
    )";
    let task_count: i64 = sqlx::query_scalar(&format!("{TASKS} SELECT COUNT(*) FROM upcoming"))
        .bind(&key)
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    let tasks:Vec<(String,String,Option<String>,String)>=sqlx::query_as(&format!("{TASKS} SELECT id,title,deadline,course_id FROM upcoming ORDER BY CASE WHEN deadline>=?2 THEN 0 WHEN deadline IS NULL THEN 1 ELSE 2 END,deadline,id LIMIT 50"))
        .bind(&key).bind(chrono::Local::now().date_naive().to_string()).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let unknown: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM canvas_sync_courses WHERE binding=? AND period='unknown'",
    )
    .bind(&key)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    let failed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM canvas_sync_files WHERE binding=? AND state IN ('failed','placement_failed')",
    )
    .bind(&key)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    let today = chrono::Local::now().date_naive();
    let mut events =
        store::calendar_range_for(pool, today, today + chrono::Duration::days(13), Some(&key))
            .await?
            .into_iter()
            .flat_map(|(date, items)| items.into_iter().map(move |item| (date.clone(), item)))
            .collect::<Vec<_>>();
    events.sort_by(|a, b| (&a.0, &a.1.start_time, &a.1.id).cmp(&(&b.0, &b.1.start_time, &b.1.id)));
    let event_count = events
        .iter()
        .map(|(_, item)| &item.id)
        .collect::<std::collections::HashSet<_>>()
        .len();
    Ok(with_directory(json!({
        "taskCount":task_count,
        "tasks":tasks.into_iter().map(|(id,title,deadline,course_id)|json!({"id":id,"title":title,"deadline":deadline,"courseId":course_id})).collect::<Vec<_>>(),
        "eventCount":event_count,
        "events":events.into_iter().take(50).map(|(date,item)|{let mut row=json!(item);row["date"]=json!(date);row}).collect::<Vec<_>>(),
        "unknownCourseCount":unknown,"fileFailureCount":failed,
    })))
}

#[cfg(not(test))]
#[tauri::command]
pub async fn canvas_sync_request(
    app: AppHandle,
    window: WebviewWindow,
    pool: State<'_, SqlitePool>,
    request: Value,
) -> Result<Value, String> {
    if crate::product::OFFICE
        || !matches!(
            window.label(),
            "main" | "companion" | "companion-panel" | "companion-input" | "companion-notice"
        )
    {
        return Err("仅原版窗口可读取学校同步".into());
    }
    let request: Request = serde_json::from_value(request).map_err(|_| "同步操作无效")?;
    if matches!(request, Request::Sync {}) {
        let result = run(&app, pool.inner(), true).await;
        let _ = app.emit("canvas-sync-changed", json!({"state":"idle"}));
        return result;
    }
    let remote = match crate::original_fudan::canvas_binding(&app) {
        Ok(value) => value,
        Err(error) if matches!(request, Request::Status {}) && session_failed(&error) => {
            return Ok(
                json!({"connected":false,"needsLogin":true,"running":false,"lastError":"校园登录已失效，请重新连接"}),
            )
        }
        Err(error) => return Err(error),
    };
    if matches!(request, Request::Status {}) {
        let Some(remote) = remote else {
            return Ok(json!({"connected":false,"running":RUNNING.try_lock().is_err()}));
        };
        let binding = local(&remote);
        let file_failure_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM canvas_sync_files WHERE binding=? AND state IN ('failed','placement_failed')",
        )
        .bind(binding.key())
        .fetch_one(pool.inner())
        .await
        .map_err(|e| e.to_string())?;
        let row:Option<(bool,Option<i64>,Option<i64>,Option<String>,Option<String>,bool)>=sqlx::query_as(
            "SELECT initialized,last_attempt,last_success,last_error,last_slot,needs_login FROM canvas_sync_bindings WHERE binding=?")
            .bind(binding.key()).fetch_optional(pool.inner()).await.map_err(|e|e.to_string())?;
        let mut value = match row {
            Some((initialized, last_attempt, last_success, last_error, last_slot, needs_login)) => {
                json!({"connected":true,"initialized":initialized,"lastAttempt":last_attempt,"lastSuccess":last_success,"lastError":last_error,"lastSlot":last_slot,"needsLogin":needs_login,"running":RUNNING.try_lock().is_err()})
            }
            None => {
                json!({"connected":true,"initialized":false,"running":RUNNING.try_lock().is_err()})
            }
        };
        value["fileFailureCount"] = json!(file_failure_count);
        return Ok(with_directory(value));
    }
    if remote.is_none() && matches!(request, Request::ScheduleReview {}) {
        return Ok(
            json!({"connected":false,"enabled":true,"hiddenCount":0,"phase":"disconnected","lastSuccess":null}),
        );
    }
    if remote.is_none() && matches!(request, Request::Calendar { .. }) {
        return Ok(json!({}));
    }
    let remote = remote.ok_or("请先连接学校账号")?;
    let binding = local(&remote);
    crate::original_fudan::canvas_binding_current(&remote)?;
    let result = match request {
        Request::ScheduleReview {} => super::schedule::review(pool.inner(), &binding).await?,
        Request::SetScheduleEnabled { enabled } => {
            if window.label() != "main" {
                return Err("请从主窗口修改学校日程".into());
            }
            super::schedule::set_enabled(pool.inner(), &binding, enabled, || {
                crate::original_fudan::canvas_binding_current(&remote)
            })
            .await?;
            let _ = app.emit("courses-changed", ());
            super::schedule::review(pool.inner(), &binding).await?
        }
        Request::HideScheduleEvent { id } => {
            if window.label() != "main" {
                return Err("请从主窗口校对学校日程".into());
            }
            super::schedule::set_hidden(pool.inner(), &binding, &id, || {
                crate::original_fudan::canvas_binding_current(&remote)
            })
            .await?;
            let _ = app.emit("courses-changed", ());
            super::schedule::review(pool.inner(), &binding).await?
        }
        Request::RestoreScheduleEvents {} => {
            if window.label() != "main" {
                return Err("请从主窗口校对学校日程".into());
            }
            super::schedule::restore_hidden(pool.inner(), &binding, || {
                crate::original_fudan::canvas_binding_current(&remote)
            })
            .await?;
            let _ = app.emit("courses-changed", ());
            super::schedule::review(pool.inner(), &binding).await?
        }
        Request::Summary {} => summary(pool.inner(), &binding).await?,
        Request::OpenDirectory {} => {
            if window.label() != "main" {
                return Err("请从主窗口打开小狐狸文件夹".into());
            }
            let desktop = dirs::desktop_dir().ok_or("找不到系统桌面")?;
            let path = ensure_materials_directory(&desktop)?;
            crate::original_fudan::canvas_binding_current(&remote)?;
            #[cfg(windows)]
            let opened = std::process::Command::new("explorer.exe")
                .arg(&path)
                .spawn();
            #[cfg(target_os = "macos")]
            let opened = std::process::Command::new("/usr/bin/open")
                .arg(&path)
                .spawn();
            #[cfg(all(not(windows), not(target_os = "macos")))]
            let opened = std::process::Command::new("xdg-open").arg(&path).spawn();
            opened.map_err(|_| "系统未能打开小狐狸文件夹")?;
            json!({"ok":true})
        }
        Request::Notices {} => {
            serde_json::to_value(store::pending_notices(pool.inner(), &binding).await?)
                .map_err(|e| e.to_string())?
        }
        Request::Ack { ids } => {
            if ids.len() > 100 || ids.iter().any(|s| s.len() > 2048) {
                return Err("提醒选择过多".into());
            }
            let mut tx = crate::gamification::begin_write(pool.inner()).await?;
            for id in ids {
                sqlx::query(
                    "UPDATE canvas_sync_notices SET acknowledged=1 WHERE binding=? AND id=?",
                )
                .bind(binding.key())
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
            crate::original_fudan::canvas_binding_current(&remote)?;
            tx.commit().await.map_err(|e| e.to_string())?;
            let _ = app.emit("canvas-sync-changed", json!({"state":"acknowledged"}));
            json!({"ok":true})
        }
        Request::Files {} => {
            let files = files::listing(pool.inner(), &binding).await?;
            let courses:Vec<(String,String,String)>=sqlx::query_as("SELECT remote_id,name,period FROM canvas_sync_courses WHERE binding=? ORDER BY name")
                .bind(binding.key()).fetch_all(pool.inner()).await.map_err(|e|e.to_string())?;
            let coverage:Vec<(String,bool,Option<i64>,String)>=sqlx::query_as("SELECT course_id,files_complete,files_status,unavailable_file_ids FROM canvas_sync_coverage WHERE binding=?")
                .bind(binding.key()).fetch_all(pool.inner()).await.map_err(|e|e.to_string())?;
            json!({"files":files,"courses":courses.into_iter().map(|(id,name,period)|json!({"id":id,"name":name,"period":period})).collect::<Vec<_>>(),
                "coverage":coverage.into_iter().map(|(course,complete,status,ids)|json!({"courseId":course,"filesComplete":complete,"filesStatus":status,"unavailableFileIds":serde_json::from_str::<Value>(&ids).unwrap_or(json!([]))})).collect::<Vec<_>>()})
        }
        Request::Download { ids } => {
            let guard = RUNNING.try_lock().map_err(|_| "同步正在进行，请稍后下载")?;
            let result = files::deliver(pool.inner(), &binding, &remote, Some(&ids)).await;
            drop(guard);
            let _ = app.emit("canvas-sync-changed", json!({"state":"updated"}));
            result?
        }
        Request::DownloadRemote { course_id, file_id } => {
            let guard = RUNNING.try_lock().map_err(|_| "同步正在进行，请稍后下载")?;
            let result =
                files::download_remote(pool.inner(), &binding, &remote, course_id, file_id).await;
            drop(guard);
            let _ = app.emit("canvas-sync-changed", json!({"state":"updated"}));
            result?
        }
        Request::Calendar { start, end } => {
            let active: Option<String> =
                sqlx::query_scalar("SELECT binding FROM canvas_sync_active WHERE id=1")
                    .fetch_optional(pool.inner())
                    .await
                    .map_err(|e| e.to_string())?
                    .flatten();
            if active.as_deref() != Some(&binding.key()) {
                return Ok(json!({}));
            }
            let start = chrono::NaiveDate::parse_from_str(&start, "%Y-%m-%d")
                .map_err(|_| "开始日期无效")?;
            let end =
                chrono::NaiveDate::parse_from_str(&end, "%Y-%m-%d").map_err(|_| "结束日期无效")?;
            serde_json::to_value(
                store::calendar_range_for(pool.inner(), start, end, Some(&binding.key())).await?,
            )
            .map_err(|e| e.to_string())?
        }
        Request::Status {} | Request::Sync {} => unreachable!(),
    };
    crate::original_fudan::canvas_binding_current(&remote)?;
    Ok(result)
}
