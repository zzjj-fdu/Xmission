//! Original-only entry: fixed Canvas origin, no Office account or credential reuse.
#[path="original_fudan/canvas.rs"] mod canvas;
use serde_json::Value;
async fn bounded_json_limit(mut response:reqwest::Response,limit:usize)->Result<Value,String>{
 let mut bytes=Vec::new();while let Some(chunk)=response.chunk().await.map_err(|_|"校方响应中断")?{if bytes.len().saturating_add(chunk.len())>limit{return Err("校方响应过大".into())}bytes.extend_from_slice(&chunk)}
 serde_json::from_slice(&bytes).map_err(|_|"校方响应格式无效".into())
}
#[cfg(not(test))]
#[tauri::command]
pub async fn original_fudan_request(window:tauri::WebviewWindow,request:canvas::Request)->Result<Value,String>{
    use crate::diagnostics::{ErrorCode, Module, Span, Step, Window};
    use canvas::Request;
    let step = match &request {
        Request::Login | Request::LoginSchool { .. } => Step::Login,
        Request::FinishLogin => Step::LoginVerify,
        Request::CancelLogin | Request::CancelLoginAttempt { .. } => Step::LoginCancel,
        Request::Disconnect => Step::Disconnect,
        Request::Status | Request::SetRememberLogin { .. } => Step::SessionStatus,
        Request::Schools => Step::Catalog,
        Request::CurrentCourses { .. } | Request::Courses { .. } | Request::Enrolments { .. } => Step::CourseSync,
        Request::Timetable { .. } | Request::Calendar { .. } => Step::Timetable,
        Request::Assignments { .. } => Step::AssignmentList,
        Request::Assignment { .. } => Step::AssignmentRead,
        Request::CourseFiles { .. } | Request::AssignmentFiles { .. } | Request::Files { .. } => Step::AttachmentList,
        Request::DownloadFile { .. } => Step::AttachmentDownload,
        Request::Prepare { .. } => Step::SubmissionPreview,
        Request::Submit { .. } => Step::Submit,
        Request::Receipt { .. } => Step::Receipt,
        Request::OpenOfficial { .. } => Step::OpenOfficial,
    };
    let span = Span::begin(Window::from_label(window.label()), Module::Canvas, step);
    let result = request_for_window(window, request).await;
    let error = result.as_ref().err().map(|reason| match reason.as_str() {
        value if value.starts_with("CANVAS_LOGIN_REQUIRED:") => ErrorCode::SessionUnavailable,
        value if value.starts_with("CANVAS_ACCESS_DENIED:") => ErrorCode::AccessDenied,
        value if value.starts_with("CANVAS_NETWORK_UNAVAILABLE:") => ErrorCode::ConnectionFailed,
        value if value.starts_with("CANVAS_UPSTREAM_UNAVAILABLE:") => ErrorCode::UpstreamRejected,
        "仅原版主窗口可管理复旦连接" | "校方未授权此操作或会话需重新验证" => ErrorCode::AccessDenied,
        "校方会话已过期，请重新登录" | "请先在校方窗口完成登录" | "请先连接复旦 eLearning" => ErrorCode::SessionUnavailable,
        "登录等待已超时，窗口仍保留，可重试或取消" => ErrorCode::NetworkTimeout,
        "校方请求未取得回执；提交操作请先查询回执，不要重复提交" if matches!(step, Step::Submit) => ErrorCode::SubmissionUncertain,
        "校方请求未取得回执；提交操作请先查询回执，不要重复提交" | "无法建立校方连接" => ErrorCode::ConnectionFailed,
        "校方响应格式无效" | "校方响应过大" => ErrorCode::InvalidResponse,
        "校方请求失败，请稍后重试" => ErrorCode::UpstreamRejected,
        "系统凭据库暂不可用" | "会话保存后校验失败，请重试" => ErrorCode::StorageFailed,
        "页码无效" | "课程或作业标识无效" => ErrorCode::ValidationFailed,
        _ => ErrorCode::OperationFailed,
    });
    span.finish(error);
    result
}

#[cfg(not(test))]
async fn request_for_window(window:tauri::WebviewWindow,request:canvas::Request)->Result<Value,String>{
 use std::hash::{Hash,Hasher};use tauri::Manager;
 if window.label()!="main"||crate::product::OFFICE{return Err("仅原版主窗口可管理复旦连接".into())}
 let data=crate::product::data_override().map(Ok).unwrap_or_else(||window.app_handle().path().app_data_dir().map_err(|_|"应用范围不可用"))?;
 let mut h=std::collections::hash_map::DefaultHasher::new();data.hash(&mut h);
 let owner=format!("original-{:x}",h.finish());let (generation,epoch)=canvas::generation(&owner,&request)?;
 canvas::handle(&window,&owner,"original-local",request,||if generation.load(std::sync::atomic::Ordering::SeqCst)==epoch{Ok(())}else{Err("连接已变化，请刷新后重试".into())}).await
}

/// Verified product-local Canvas identity. Credentials never cross this interface.
#[derive(Clone,Debug,serde::Serialize)]
pub(crate) struct CanvasBinding {pub source:String,pub account_id:u64,pub epoch:u64,owner:String}
fn original_owner(app:&tauri::AppHandle)->Result<String,String>{
 use std::hash::{Hash,Hasher};use tauri::Manager;
 if crate::product::OFFICE{return Err("仅原版可读取校园连接".into())}
 let data=crate::product::data_override().map(Ok).unwrap_or_else(||app.path().app_data_dir().map_err(|_|"应用范围不可用"))?;
 let mut h=std::collections::hash_map::DefaultHasher::new();data.hash(&mut h);Ok(format!("original-{:x}",h.finish()))
}
pub(crate) fn canvas_binding(app:&tauri::AppHandle)->Result<Option<CanvasBinding>,String>{let owner=original_owner(app)?;canvas::register_app(&owner,app);canvas::binding(&owner)}
pub(crate) fn canvas_binding_current(binding:&CanvasBinding)->Result<(),String>{canvas::binding_current(binding)}
pub(crate) async fn canvas_snapshot(binding:&CanvasBinding,start:&str,end:&str)->Result<Value,String>{canvas::snapshot(binding,start,end).await}
pub(crate) async fn canvas_file_bytes(binding:&CanvasBinding,course_id:u64,file_id:u64)->Result<(Value,Vec<u8>),String>{canvas::file_bytes(binding,course_id,file_id).await}

/// Accepts an already opened, user-confirmed attachment from native code only.
pub(crate) async fn canvas_prepare_file_submission(
    binding: &CanvasBinding, course_id: u64, assignment_id: u64, file: std::fs::File,
    filename: &str, comment: Option<&str>,
) -> Result<Value, String> {
    canvas::prepare_file_submission(binding, course_id, assignment_id, file, filename, comment).await
}
