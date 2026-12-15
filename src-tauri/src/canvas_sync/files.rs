use super::*;
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StoredFile {
    pub id: String,
    pub course_id: String,
    pub remote_id: String,
    pub revision: String,
    pub name: String,
    pub category: String,
    pub course_name: String,
    pub size: i64,
    pub path: Option<String>,
    pub state: String,
    pub error: Option<String>,
    pub silent: bool,
    #[serde(skip)]
    pub retry_after: i64,
}

pub fn safe_name(value: &str) -> String {
    let name: String = value
        .chars()
        .filter(|c| {
            !c.is_control()
                && !"<>:\"/\\|?*".contains(*c)
                && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(40)
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit());
    if name.is_empty() {
        "材料".into()
    } else if reserved {
        format!("_{name}")
    } else {
        name.into()
    }
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn materials_directory(desktop: &Path, create: bool) -> Result<PathBuf, String> {
    let path = desktop.join("小狐狸");
    validate_directory(&path, create)?;
    Ok(path)
}

/// Refuse symlinks/junctions in every existing component, including Desktop itself.
pub fn checked_directory(path: &Path) -> Result<(), String> {
    validate_directory(path, true)
}

fn validate_directory(path: &Path, create: bool) -> Result<(), String> {
    let mut part = PathBuf::new();
    for component in path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err("材料目录无效".into());
        }
        part.push(component.as_os_str());
        if matches!(component, std::path::Component::Prefix(_)) {
            continue;
        }
        match std::fs::symlink_metadata(&part) {
            Ok(m) if is_link(&m) || !m.is_dir() => {
                return Err("材料目录含链接或非目录，请选择普通桌面目录".into())
            }
            Ok(_) => (),
            Err(e) if create && e.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::create_dir(&part) {
                    Ok(()) => (),
                    Err(e)
                        if e.kind() == std::io::ErrorKind::AlreadyExists
                            && std::fs::symlink_metadata(&part)
                                .is_ok_and(|m| m.is_dir() && !is_link(&m)) =>
                    {
                        ()
                    }
                    Err(_) => return Err("无法创建材料目录".into()),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("正在准备小狐狸文件夹".into())
            }
            Err(_) => return Err("材料目录不可访问".into()),
        }
    }
    Ok(())
}

use crate::diagnostics::ErrorCode;

#[derive(Debug)]
struct DownloadFailure {
    code: ErrorCode,
    message: &'static str,
    delay: Option<i64>,
}

impl DownloadFailure {
    fn local(_: String) -> Self {
        Self {
            code: ErrorCode::StorageFailed,
            message: "无法保存到小狐狸文件夹，请检查文件夹权限或磁盘空间",
            delay: Some(3600),
        }
    }
    fn transport(reason: String) -> Self {
        if super::runtime::session_failed(&reason) {
            return Self {
                code: ErrorCode::SessionUnavailable,
                message: "校园登录已过期，请重新连接",
                delay: Some(21600),
            };
        }
        let (code, message, delay) = match reason.as_str() {
            reason if reason.starts_with("CANVAS_ACCESS_DENIED:") => (
                ErrorCode::AccessDenied,
                "校方未授权下载，请在学校页面查看",
                Some(21600),
            ),
            "校方未允许读取此材料"
            | "校方拒绝材料下载，请重新核对权限"
            | "校方未授权此操作或会话需重新验证" => (
                ErrorCode::AccessDenied,
                "校方未授权下载，请在学校页面查看",
                Some(21600),
            ),
            "材料使用外部存储，请在官方页面下载" | "材料使用外部存储，请从官方页面下载" => {
                (
                    ErrorCode::AccessDenied,
                    "文件托管在校外，请在学校页面下载",
                    None,
                )
            }
            "材料超过32MB" | "材料超过32MB，请从校方页面下载" => (
                ErrorCode::ValidationFailed,
                "文件超过32 MB，请在学校页面下载",
                None,
            ),
            "材料下载地址缺失" | "材料下载跳转无效" | "材料下载跳转过多" => {
                (
                    ErrorCode::InvalidResponse,
                    "校方材料链接暂不可用",
                    Some(21600),
                )
            }
            "校方会话已过期，请重新登录" => (
                ErrorCode::SessionUnavailable,
                "校园登录已过期，请重新连接",
                Some(21600),
            ),
            _ => (
                ErrorCode::ConnectionFailed,
                "暂时无法从学校下载材料，稍后会重试",
                Some(900),
            ),
        };
        Self {
            code,
            message,
            delay,
        }
    }
}

/// Publish only a flushed file via an atomic non-overwriting hard link.
/// A crash after publication is reconciled by byte comparison on retry.
fn publish_without_overwrite(temp: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(old: *const u16, new: *const u16, flags: u32) -> i32;
        }
        let old = temp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let new = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        // Flags 0 disallow overwrite and cross-volume copy. Use extended absolute
        // paths so nested UTF-16 assignment names do not depend on MAX_PATH.
        if unsafe { MoveFileExW(old.as_ptr(), new.as_ptr(), 0) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::fs::hard_link(temp, path)
    }
}

pub fn publish(
    path: &Path,
    bytes: &[u8],
    current: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("材料超过32MB".into());
    }
    let parent = path.parent().ok_or("材料目录无效")?;
    checked_directory(parent)?;
    current()?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if is_link(&meta) || !meta.is_file() {
            return Err("材料目标已被占用".into());
        }
        if meta.len() == bytes.len() as u64
            && std::fs::read(path).map_err(|_| "无法读取已下载材料")? == bytes
        {
            return current();
        }
        return Err("材料目标已存在不同内容，保留现有文件".into());
    }
    let temp = parent.join(format!(".xmission-{}.part", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|_| "无法创建材料暂存文件")?;
        out.write_all(bytes).map_err(|_| "材料保存中断")?;
        out.sync_all().map_err(|_| "材料保存中断")?;
        drop(out);
        current()?;
        checked_directory(parent)?;
        let canonical_parent = std::fs::canonicalize(parent).map_err(|_| "材料目录不可访问")?;
        let leaf = path.file_name().ok_or("材料文件名无效")?;
        let temp_leaf = temp.file_name().ok_or("材料暂存文件名无效")?;
        publish_without_overwrite(
            &canonical_parent.join(temp_leaf),
            &canonical_parent.join(leaf),
        )
        .map_err(|_| "材料目标已存在或磁盘不支持安全保存")?;
        Ok(())
    })();
    let _ = std::fs::remove_file(temp);
    result
}

pub async fn list(pool: &SqlitePool, binding: &Binding) -> Result<Vec<StoredFile>, String> {
    sqlx::query_as("SELECT id,course_id,remote_id,revision,name,category,course_name,size,path,state,error,silent,retry_after FROM canvas_sync_files WHERE binding=? AND state<>'superseded' ORDER BY course_name,name,id LIMIT 20000")
        .bind(binding.key()).fetch_all(pool).await.map_err(|e|e.to_string())
}

pub async fn listing(pool: &SqlitePool, binding: &Binding) -> Result<Vec<Value>, String> {
    let files = list(pool, binding).await?;
    let assignments:Vec<(String,String,Option<String>)>=sqlx::query_as("SELECT a.file_id,a.assignment_id,t.task_id FROM canvas_sync_file_assignments a JOIN canvas_sync_files f ON f.id=a.file_id LEFT JOIN canvas_sync_tasks t ON t.binding=f.binding AND t.course_id=f.course_id AND t.remote_id=a.assignment_id WHERE f.binding=?")
        .bind(binding.key()).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let events:Vec<(String,String)>=sqlx::query_as("SELECT a.file_id,a.event_id FROM canvas_sync_file_events a JOIN canvas_sync_files f ON f.id=a.file_id WHERE f.binding=?")
        .bind(binding.key()).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let mut by_assignment = std::collections::HashMap::<String, (Vec<String>, Vec<String>)>::new();
    for (id, assignment, task) in assignments {
        let pair = by_assignment.entry(id).or_default();
        pair.0.push(assignment);
        if let Some(task) = task {
            pair.1.push(task);
        }
    }
    let mut by_event = std::collections::HashMap::<String, Vec<String>>::new();
    for (id, event) in events {
        by_event.entry(id).or_default().push(event);
    }
    let mut result = Vec::with_capacity(files.len());
    for file in files {
        let mut value = serde_json::to_value(&file).map_err(|e| e.to_string())?;
        let (assignments, tasks) = by_assignment.remove(&file.id).unwrap_or_default();
        value["assignmentIds"] = json!(assignments);
        value["taskIds"] = json!(tasks);
        value["eventIds"] = json!(by_event.remove(&file.id).unwrap_or_default());
        result.push(value);
    }
    Ok(result)
}

async fn account_root(
    pool: &SqlitePool,
    binding: &Binding,
    desktop: &Path,
) -> Result<PathBuf, String> {
    let id: String = sqlx::query_scalar(
        "SELECT folder_id FROM canvas_sync_bindings WHERE binding=? AND epoch=?",
    )
    .bind(binding.key())
    .bind(binding.epoch as i64)
    .fetch_one(pool)
    .await
    .map_err(|_| "学校连接已变化")?;
    let id = uuid::Uuid::parse_str(&id).map_err(|_| "材料目录记录无效")?;
    Ok(desktop
        .join("小狐狸")
        .join(format!("学校-{}", &id.to_string()[..12])))
}

#[derive(sqlx::FromRow)]
struct AssignmentDirectory {
    assignment_id: String,
    course_label: String,
    assignment_label: String,
}

impl AssignmentDirectory {
    fn path(&self, root: &Path) -> PathBuf {
        root.join(&self.course_label)
            .join("作业附件")
            .join(&self.assignment_label)
    }
}

pub async fn ensure_assignment_directories(
    pool: &SqlitePool,
    binding: &Binding,
    desktop: &Path,
    current: &impl Fn() -> Result<(), String>,
) -> Result<(usize, usize), String> {
    let key = binding.key();
    let root = account_root(pool, binding, desktop).await?;
    current()?;
    let rows:Vec<(String,String,String,String)>=sqlx::query_as(
        "SELECT s.course_id,s.remote_id,s.title,COALESCE(c.name,'课程')
         FROM canvas_sync_tasks s JOIN tasks t ON t.id=s.task_id
         LEFT JOIN canvas_sync_courses c ON c.binding=s.binding AND c.remote_id=s.course_id
         WHERE s.binding=? AND s.submitted=0 AND t.status IN ('open','doing','overdue')
         AND (c.period IS NULL OR c.period IN ('current','unknown','unavailable'))
         AND NOT EXISTS(SELECT 1 FROM canvas_sync_assignment_dirs d WHERE d.binding=s.binding AND d.course_id=s.course_id AND d.assignment_id=s.remote_id) LIMIT 20000"
    ).bind(&key).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let mut tx = crate::gamification::begin_write(pool).await?;
    for (course_id, assignment_id, title, name) in rows {
        sqlx::query("INSERT OR IGNORE INTO canvas_sync_assignment_dirs(binding,course_id,assignment_id,course_label,assignment_label) VALUES(?,?,?,?,?)")
            .bind(&key).bind(&course_id).bind(&assignment_id)
            .bind(format!("{}-{}",safe_name(&name),safe_name(&course_id)))
            .bind(format!("{}-{}",safe_name(&assignment_id),safe_name(&title)))
            .execute(&mut *tx).await.map_err(|e|e.to_string())?;
    }
    current()?;
    tx.commit().await.map_err(|e| e.to_string())?;
    let dirs:Vec<AssignmentDirectory>=sqlx::query_as(
        "SELECT d.assignment_id,d.course_label,d.assignment_label FROM canvas_sync_assignment_dirs d
        JOIN canvas_sync_tasks s ON s.binding=d.binding AND s.course_id=d.course_id AND s.remote_id=d.assignment_id
        JOIN tasks t ON t.id=s.task_id
        LEFT JOIN canvas_sync_courses c ON c.binding=s.binding AND c.remote_id=s.course_id
        WHERE d.binding=? AND s.submitted=0 AND t.status IN ('open','doing','overdue')
        AND (c.period IS NULL OR c.period IN ('current','unknown','unavailable')) LIMIT 20000"
    ).bind(&key).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let mut created = 0;
    let mut failed = 0;
    for dir in dirs {
        current()?;
        match checked_directory(&dir.path(&root)) {
            Ok(()) => created += 1,
            Err(_) => failed += 1,
        }
    }
    Ok((created, failed))
}

async fn assignment_destinations(
    pool: &SqlitePool,
    binding: &Binding,
    file: &StoredFile,
    desktop: &Path,
) -> Result<Vec<(String, PathBuf)>, String> {
    let dirs:Vec<AssignmentDirectory>=sqlx::query_as(
        "SELECT d.assignment_id,d.course_label,d.assignment_label FROM canvas_sync_file_assignments a
        JOIN canvas_sync_assignment_dirs d ON d.binding=? AND d.course_id=? AND d.assignment_id=a.assignment_id
        WHERE a.file_id=? ORDER BY d.assignment_id"
    ).bind(binding.key()).bind(&file.course_id).bind(&file.id).fetch_all(pool).await.map_err(|e|e.to_string())?;
    if dirs.is_empty() {
        return Ok(Vec::new());
    }
    let root = account_root(pool, binding, desktop).await?;
    let name = file_leaf(file);
    Ok(dirs
        .into_iter()
        .map(|dir| {
            let path = dir.path(&root).join(&name);
            (dir.assignment_id, path)
        })
        .collect())
}

fn file_leaf(file: &StoredFile) -> String {
    format!(
        "{}-{}",
        file.id.chars().take(12).collect::<String>(),
        safe_name(&file.name)
    )
}

fn saved_file(path: &Path, desktop: &Path, size: i64) -> bool {
    path.starts_with(desktop.join("小狐狸"))
        && path
            .parent()
            .is_some_and(|p| validate_directory(p, false).is_ok())
        && std::fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_file() && !is_link(&m) && m.len() == size as u64)
}

fn place_file(
    source: &Path,
    target: &Path,
    desktop: &Path,
    size: i64,
    current: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    if !saved_file(source, desktop, size) {
        return Err("已下载材料不可用".into());
    }
    let parent = target.parent().ok_or("材料目录无效")?;
    checked_directory(parent)?;
    current()?;
    if source == target {
        return Ok(());
    }
    match std::fs::hard_link(source, target) {
        Ok(()) => Ok(()),
        Err(_)
            if saved_file(target, desktop, size)
                && std::fs::read(source)
                    .ok()
                    .zip(std::fs::read(target).ok())
                    .is_some_and(|(a, b)| a == b) =>
        {
            Ok(())
        }
        Err(_) => Err("作业文件夹无法保存此材料，原文件仍保留".into()),
    }
}

async fn record_placements(
    pool: &SqlitePool,
    binding: &Binding,
    file: &StoredFile,
    path: &Path,
    assignments: &[(String, PathBuf)],
    desktop: &Path,
    current: &impl Fn() -> Result<(), String>,
) -> Result<PathBuf, String> {
    if assignments.is_empty() {
        return Ok(path.to_owned());
    }
    let mut locations = Vec::new();
    let mut first_error = None;
    for (id, target) in assignments {
        match place_file(path, target, desktop, file.size, current) {
            Ok(()) => locations.push((id, target)),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    let primary = locations.first().map(|(_, p)| p.as_path()).unwrap_or(path);
    current()?;
    let mut tx = crate::gamification::begin_write(pool).await?;
    for (id, _) in &locations {
        sqlx::query("INSERT OR IGNORE INTO canvas_sync_material_placements(file_id,assignment_id) VALUES(?,?)")
            .bind(&file.id).bind(id.as_str()).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    }
    sqlx::query("UPDATE canvas_sync_files SET path=?,state=CASE WHEN ? THEN 'placement_failed' ELSE state END WHERE binding=? AND id=?")
        .bind(primary.to_string_lossy().as_ref()).bind(first_error.is_some()).bind(binding.key()).bind(&file.id).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    current()?;
    tx.commit().await.map_err(|e| e.to_string())?;
    if let Some(error) = first_error {
        return Err(error);
    }
    Ok(primary.to_owned())
}

async fn destination(
    pool: &SqlitePool,
    binding: &Binding,
    file: &StoredFile,
    desktop: &Path,
) -> Result<PathBuf, String> {
    if let Some(path) = &file.path {
        let path = PathBuf::from(path);
        if !path.starts_with(desktop.join("小狐狸")) {
            return Err("材料位置不在当前桌面目录".into());
        }
        return Ok(path);
    }
    let directory = account_root(pool, binding, desktop)
        .await?
        .join(format!(
            "{}-{}",
            safe_name(&file.course_name),
            safe_name(&file.course_id)
        ))
        .join(match file.category.as_str() {
            "assignment" => "作业附件",
            "event" => "日程附件",
            _ => "课件",
        });
    let path = directory.join(file_leaf(file));
    sqlx::query("UPDATE canvas_sync_files SET path=? WHERE binding=? AND id=? AND path IS NULL")
        .bind(path.to_string_lossy().as_ref())
        .bind(binding.key())
        .bind(&file.id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn delivery_targets(paths: &[String]) -> Vec<String> {
    if paths.len() <= 1 {
        return paths.to_vec();
    }
    let mut targets = std::collections::BTreeSet::new();
    for path in paths {
        if let Some(parent) = Path::new(path).parent() {
            targets.insert(parent.to_string_lossy().into_owned());
        }
    }
    targets.into_iter().collect()
}

pub async fn download_remote(
    pool: &SqlitePool,
    binding: &Binding,
    remote: &crate::original_fudan::CanvasBinding,
    course: u64,
    id: u64,
) -> Result<Value, String> {
    if course == 0 || id == 0 {
        return Err("课程或材料编号无效".into());
    }
    let current = || crate::original_fudan::canvas_binding_current(remote);
    current()?;
    store::activate(pool, binding).await?;
    let desktop = dirs::desktop_dir().ok_or("系统桌面目录不可用")?;
    // This fallback also resolves version ambiguity. Always verify the current
    // official revision before looking up its existing local delivery.
    let span = crate::diagnostics::Span::begin(
        crate::diagnostics::Window::Main,
        crate::diagnostics::Module::Sync,
        crate::diagnostics::Step::AttachmentDownload,
    );
    let result = async {
        let (meta, bytes) = match crate::original_fudan::canvas_file_bytes(remote, course, id).await
        {
            Ok(data) => data,
            Err(error) => {
                if super::runtime::session_failed(&error) {
                    store::require_login(pool, binding).await?;
                }
                return Err(error);
            }
        };
        save_remote(pool, binding, course, id, &meta, &bytes, &desktop, &current).await
    }
    .await;
    span.measure(result, crate::diagnostics::ErrorCode::OperationFailed)
}

pub(super) async fn save_remote(
    pool: &SqlitePool,
    binding: &Binding,
    course: u64,
    id: u64,
    meta: &Value,
    bytes: &[u8],
    desktop: &Path,
    current: &impl Fn() -> Result<(), String>,
) -> Result<Value, String> {
    current()?;
    if course == 0
        || id == 0
        || meta["id"].as_u64() != Some(id)
        || meta["course_id"].as_u64() != Some(course)
        || meta["size"].as_u64() != Some(bytes.len() as u64)
        || bytes.len() > 32 * 1024 * 1024
        || meta["locked_for_user"] == true
        || meta["hidden_for_user"] == true
    {
        return Err("材料权限或来源校验失败".into());
    }
    let revision = json!([meta["updated_at"], bytes.len()]).to_string();
    let name = meta["display_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("材料");
    let course_name: Option<String> =
        sqlx::query_scalar("SELECT name FROM canvas_sync_courses WHERE binding=? AND remote_id=?")
            .bind(binding.key())
            .bind(course.to_string())
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    sqlx::query("INSERT OR IGNORE INTO canvas_sync_files(id,binding,course_id,remote_id,revision,name,category,course_name,size,silent) VALUES(?,?,?,?,?,?, 'course',?,?,1)")
        .bind(uuid::Uuid::new_v4().to_string()).bind(binding.key()).bind(course.to_string()).bind(id.to_string()).bind(&revision)
        .bind(name).bind(course_name.unwrap_or_else(||"课程".into())).bind(bytes.len()as i64).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    current()?;
    tx.commit().await.map_err(|e| e.to_string())?;
    let file:StoredFile=sqlx::query_as("SELECT id,course_id,remote_id,revision,name,category,course_name,size,path,state,error,silent,retry_after FROM canvas_sync_files WHERE binding=? AND course_id=? AND remote_id=? AND revision=?")
        .bind(binding.key()).bind(course.to_string()).bind(id.to_string()).bind(revision).fetch_one(pool).await.map_err(|e|e.to_string())?;
    ensure_assignment_directories(pool, binding, desktop, current).await?;
    let assignments = assignment_destinations(pool, binding, &file, desktop).await?;
    let path = match (file.path.as_deref(), assignments.first()) {
        (None, Some((_, path))) => path.clone(),
        _ => destination(pool, binding, &file, desktop).await?,
    };
    current()?;
    publish(&path, bytes, current)?;
    let path =
        record_placements(pool, binding, &file, &path, &assignments, desktop, current).await?;
    let mut tx = crate::gamification::begin_write(pool).await?;
    current()?;
    sqlx::query("UPDATE canvas_sync_files SET state='ready',error=NULL,retry_after=0,path=? WHERE binding=? AND id=?")
        .bind(path.to_string_lossy().as_ref()).bind(binding.key()).bind(&file.id).execute(&mut *tx).await.map_err(|e|e.to_string())?;
    current()?;
    tx.commit().await.map_err(|e| e.to_string())?;
    let path = path.to_string_lossy().into_owned();
    Ok(json!({"downloaded":1,"failed":0,"paths":[path],"targets":[path]}))
}

pub async fn deliver(
    pool: &SqlitePool,
    binding: &Binding,
    remote: &crate::original_fudan::CanvasBinding,
    selected: Option<&[String]>,
) -> Result<Value, String> {
    let desktop = dirs::desktop_dir().ok_or("系统桌面目录不可用")?;
    materials_directory(&desktop, true)?;
    let all = list(pool, binding).await?;
    if let Some(ids) = selected {
        if ids.is_empty() || ids.len() > 50 || ids.iter().any(|id| !all.iter().any(|f| &f.id == id))
        {
            return Err("请选择当前账号的1至50份材料".into());
        }
    }
    let now = chrono::Utc::now().timestamp();
    let current = || crate::original_fudan::canvas_binding_current(remote);
    let missing_layout:std::collections::HashSet<String>=sqlx::query_scalar::<_,String>(
        "SELECT DISTINCT f.id FROM canvas_sync_files f JOIN canvas_sync_file_assignments a ON a.file_id=f.id
         JOIN canvas_sync_assignment_dirs d ON d.binding=f.binding AND d.course_id=f.course_id AND d.assignment_id=a.assignment_id
         WHERE f.binding=? AND NOT EXISTS(SELECT 1 FROM canvas_sync_material_placements p WHERE p.file_id=f.id AND p.assignment_id=a.assignment_id)"
    ).bind(binding.key()).fetch_all(pool).await.map_err(|e|e.to_string())?.into_iter().collect();
    let mut delivered = Vec::new();
    let mut failed = 0;
    let budget = std::time::Instant::now();
    for file in all
        .into_iter()
        .filter(|f| {
            selected.map(|s| s.contains(&f.id)).unwrap_or(
                (matches!(f.state.as_str(), "pending" | "failed" | "placement_failed")
                    || (f.state == "ready" && missing_layout.contains(&f.id)))
                    && f.retry_after <= now,
            )
        })
        .take(50)
    {
        if budget.elapsed() > std::time::Duration::from_secs(120) {
            break;
        }
        current()?;
        let span = crate::diagnostics::Span::begin(
            crate::diagnostics::Window::Background,
            crate::diagnostics::Module::Sync,
            crate::diagnostics::Step::AttachmentDownload,
        );
        let result: Result<PathBuf, DownloadFailure> = async {
            if file.size > 32 * 1024 * 1024 {
                return Err(DownloadFailure::transport("材料超过32MB".into()));
            }
            let assignments = assignment_destinations(pool, binding, &file, &desktop)
                .await
                .map_err(DownloadFailure::local)?;
            if let Some(saved) = file.path.as_deref().map(Path::new).filter(|path| {
                (file.state == "ready" || file.state == "placement_failed")
                    && saved_file(path, &desktop, file.size)
            }) {
                return record_placements(
                    pool,
                    binding,
                    &file,
                    saved,
                    &assignments,
                    &desktop,
                    &current,
                )
                .await
                .map_err(DownloadFailure::local);
            }
            let path = match assignments.iter().find(|(_, path)| {
                path.parent()
                    .is_some_and(|p| validate_directory(p, false).is_ok())
            }) {
                Some((_, path)) => path.clone(),
                None => destination(pool, binding, &file, &desktop)
                    .await
                    .map_err(DownloadFailure::local)?,
            };
            let (metadata, bytes) = crate::original_fudan::canvas_file_bytes(
                remote,
                file.course_id
                    .parse()
                    .map_err(|_| DownloadFailure::transport("材料编号无效".into()))?,
                file.remote_id
                    .parse()
                    .map_err(|_| DownloadFailure::transport("材料编号无效".into()))?,
            )
            .await
            .map_err(DownloadFailure::transport)?;
            let revision = json!([metadata["updated_at"], metadata["size"]]).to_string();
            if revision != file.revision || bytes.len() as i64 != file.size {
                return Err(DownloadFailure {
                    code: ErrorCode::InvalidResponse,
                    message: "学校材料版本已变动，将在下次同步时核对",
                    delay: Some(21600),
                });
            }
            current().map_err(DownloadFailure::transport)?;
            publish(&path, &bytes, &current).map_err(DownloadFailure::local)?;
            current().map_err(DownloadFailure::transport)?;
            record_placements(
                pool,
                binding,
                &file,
                &path,
                &assignments,
                &desktop,
                &current,
            )
            .await
            .map_err(DownloadFailure::local)
        }
        .await;
        match result {
            Ok(path) => {
                let mut tx = crate::gamification::begin_write(pool).await?;
                current()?;
                sqlx::query("UPDATE canvas_sync_files SET state='ready',error=NULL,retry_after=0,path=? WHERE id=? AND binding=?")
                    .bind(path.to_string_lossy().as_ref()).bind(&file.id).bind(binding.key()).execute(&mut *tx).await.map_err(|e|e.to_string())?;
                if file.state != "ready" && !file.silent {
                    store::notice(
                        &mut tx,
                        binding,
                        "files_ready",
                        &format!("file/{}", file.id),
                        &file.name,
                        None,
                        file.course_id.parse().ok(),
                        &[path.to_string_lossy().into_owned()],
                        now,
                    )
                    .await?;
                }
                current()?;
                tx.commit().await.map_err(|e| e.to_string())?;
                delivered.push(path.to_string_lossy().into_owned());
                span.finish(None);
            }
            Err(error) => {
                let expired = matches!(error.code, ErrorCode::SessionUnavailable);
                span.finish(Some(error.code));
                current()?;
                failed += 1;
                sqlx::query("UPDATE canvas_sync_files SET state=CASE WHEN state='placement_failed' THEN state ELSE 'failed' END,error=?,retry_after=? WHERE id=? AND binding=?")
                    .bind(error.message).bind(error.delay.map_or(i64::MAX,|delay|now+delay)).bind(&file.id).bind(binding.key()).execute(pool).await.map_err(|e|e.to_string())?;
                if expired {
                    store::require_login(pool, binding).await?;
                    break;
                }
            }
        }
    }
    Ok(
        json!({"downloaded":delivered.len(),"failed":failed,"paths":delivered,"targets":delivery_targets(&delivered)}),
    )
}
