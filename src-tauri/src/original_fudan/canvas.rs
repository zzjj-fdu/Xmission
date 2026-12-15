// Reused from Office controlled Canvas adapter; original product vault namespace.
//! Fixed-origin Canvas adapter. No password, cookie or arbitrary HTTP command is exported.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use reqwest::{Client, Method};
use tauri::{Manager,Emitter};
#[path="fudan_session_vault.rs"]
mod session_vault;
use std::{collections::HashMap, sync::{Mutex, OnceLock, Arc, atomic::{AtomicU64,Ordering}}, time::{Duration, Instant}};
#[path="catalog.rs"] mod catalog;
#[path="browser_session.rs"] mod browser_session;
#[path="remembered_browser.rs"] mod remembered_browser;
#[path="timetable.rs"] mod timetable;
#[path="materials.rs"] mod materials;
#[path="planner.rs"] mod planner;
#[path="session_error.rs"] mod session_error;
#[path="upload.rs"] mod upload;
const ORIGIN: &str = "https://elearning.fudan.edu.cn";
#[derive(Deserialize)]
#[serde(tag="kind", rename_all="camelCase", rename_all_fields="camelCase", deny_unknown_fields)]
pub enum Request {
    Status, Login, FinishLogin, CancelLogin, Disconnect,
    SetRememberLogin { enabled: bool },
    Schools, LoginSchool { school_id:String, attempt_id:Option<String> },
    CancelLoginAttempt { attempt_id:String },
    CurrentCourses { page:u32 },
    Timetable { course_id:u64, start:String, end:String, page:u32 },
    CourseFiles { course_id:u64, page:u32 },
    AssignmentFiles { course_id:u64, assignment_id:u64 },
    DownloadFile { course_id:u64, file_id:u64 },
    Courses { page: u32 },
    Assignment { course_id: u64, assignment_id: u64 },
    OpenOfficial { service: String, course_id: Option<u64>, assignment_id: Option<u64> },
    Enrolments { page: u32 },
    Calendar { course_id: u64, start: String, end: String, page: u32 },
    Assignments { course_id: u64, page: u32 },
    Files { page: u32 },
    Prepare { course_id: u64, assignment_id: u64, text: String, file_ids: Vec<u64>, comment: Option<String> },
    Submit { ticket: String },
    Receipt { course_id: u64, assignment_id: u64 },
}
#[derive(Serialize,Deserialize)]
struct Credential { cookie: String, csrf: String, canvas_id: u64 }
use browser_session::SavedSession;
struct Draft { owner: String, binding: String, course: u64, assignment: u64, canvas_id: u64, body: Value, created: Instant }
static DRAFTS: OnceLock<Mutex<HashMap<String,Draft>>> = OnceLock::new();
static LOGIN_ATTEMPTS:OnceLock<Mutex<HashMap<String,String>>>=OnceLock::new();
static VAULT_WRITE: Mutex<()> = Mutex::new(());
static SESSION_APPS:OnceLock<Mutex<HashMap<String,tauri::AppHandle>>>=OnceLock::new();
pub(super) fn register_app(owner:&str,app:&tauri::AppHandle){
    if let Ok(mut apps)=SESSION_APPS.get_or_init(Default::default).lock(){apps.insert(owner.into(),app.clone());}
}
// Refresh only from this product's own browser. A changed identity is never adopted silently.
async fn live_credential(owner:&str)->Result<Credential,String>{
    let (counter, epoch) = generation(owner, &Request::Status)?;
    let old=load(owner)?;
    let app=SESSION_APPS.get_or_init(Default::default).lock().map_err(|_|"校园窗口状态不可用")?.get(owner).cloned();
    let Some(w)=app.and_then(|a|a.get_webview_window(&label(owner))) else{return Ok(old)};
    let Some(fresh)=capture_session(&w, old.canvas_id)? else {return Ok(old)};
    if fresh.credential.cookie == old.cookie {return Ok(old)}
    let id = profile_id(&fresh.credential, ORIGIN).await?;
    if id != old.canvas_id {return Err(session_error::LOGIN_REQUIRED.into())}
    let _guard=VAULT_WRITE.lock().map_err(|_|"系统凭据库暂不可用")?;
    let latest = load(owner)?;
    if counter.load(Ordering::SeqCst)!=epoch || latest.canvas_id!=old.canvas_id {return Err("校园连接已变化".into())}
    if latest.cookie != old.cookie {return Ok(latest)}
    save_session(owner, &fresh)?;
    Ok(fresh.credential)
}

// A real profile check distinguishes authentication failure from an optional
// school endpoint failing after a successful sign-in.
async fn validated_session(owner: &str, expected: Option<u64>) -> Result<Credential, String> {
    let old = load(owner)?;
    if expected.is_some_and(|expected| expected != old.canvas_id) {
        return Err(session_error::LOGIN_REQUIRED.into());
    }
    let old_error = match profile_id(&old, ORIGIN).await {
        Ok(id) if id == old.canvas_id => return Ok(old),
        Ok(_) => return Err(session_error::LOGIN_REQUIRED.into()),
        Err(error) if error == session_error::LOGIN_REQUIRED => error,
        Err(error) => return Err(error),
    };
    match live_credential(owner).await {
        Ok(fresh) if fresh.cookie != old.cookie => return Ok(fresh),
        Ok(_) => {}
        Err(error) if error == session_error::LOGIN_REQUIRED => {}
        Err(error) => return Err(error),
    }
    recover_remembered(owner, &old).await?.ok_or(old_error)
}

static LOGIN_BROWSER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LAST_RECOVERY: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static PORTALS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();

fn mark_portal(label: &str, active: bool) -> Result<(), String> {
    let mut portals = PORTALS.get_or_init(Default::default).lock().map_err(|_|"校方窗口状态不可用")?;
    if active { portals.insert(label.into()); } else { portals.remove(label); }
    Ok(())
}

fn watch_school_window(window: &tauri::WebviewWindow) {
    let handle = window.app_handle().clone();
    let label = window.label().to_owned();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            if PORTALS.get_or_init(Default::default).lock().is_ok_and(|active|active.contains(&label)) {
                if let Some(portal) = handle.get_webview_window(&label) {
                    if portal.hide().is_ok() { api.prevent_close(); }
                }
            }
        } else if matches!(event, tauri::WindowEvent::Destroyed) {
            let _=mark_portal(&label,false);
        }
    });
}

async fn remembered_window(main: &tauri::WebviewWindow, owner: &str) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = main.app_handle().get_webview_window(&label(owner)) {
        return Ok(w);
    }
    let browser = remembered_browser::build(main, owner)?;
    watch_school_window(&browser);
    Ok(browser)
}

async fn recover_remembered(owner: &str, expired: &Credential) -> Result<Option<Credential>, String> {
    if !remembered_browser::enabled(owner)? { return Ok(None); }
    let _browser = LOGIN_BROWSER.lock().await;
    let (generation, epoch) = generation(owner, &Request::Status)?;
    let expected = expired.canvas_id;
    let latest = load(owner)?;
    if !remembered_browser::enabled(owner)? || latest.canvas_id != expected {
        return Ok(None);
    }
    // Another waiter may already have renewed this account while we waited.
    if latest.cookie != expired.cookie && profile_id(&latest, ORIGIN).await? == expected {
        return Ok(Some(latest));
    }
    let Some(app) = SESSION_APPS.get_or_init(Default::default).lock()
        .map_err(|_|"校园窗口状态不可用")?.get(owner).cloned() else {return Ok(None)};
    let Some(main) = app.get_webview_window("main") else {return Ok(None)};
    if app.get_webview_window(&label(owner)).is_some_and(|w|w.is_visible().unwrap_or(true)) {
        return Ok(None);
    }
    {
        let mut attempts = LAST_RECOVERY.get_or_init(Default::default).lock().map_err(|_|"登录状态不可用")?;
        if attempts.get(owner).is_some_and(|attempt|attempt.elapsed()<Duration::from_secs(45)) {
            return Ok(None);
        }
        attempts.insert(owner.into(),Instant::now());
    }
    let browser = remembered_window(&main,owner).await?;
    remembered_browser::configure(&browser,true).await?;
    let mut checked_cookie = None;
    browser.navigate(format!("{ORIGIN}/login").parse().unwrap()).map_err(|_|"无法打开校方登录页面")?;
    let deadline = Instant::now() + Duration::from_secs(18);
    while Instant::now() < deadline && generation.load(Ordering::SeqCst)==epoch {
        let Ok(url) = browser.url() else { return Ok(None) };
        remembered_browser::continue_autofilled(&browser, &url, "resume");
        if canvas_returned(&url){
            if let Some(fresh)=capture_session(&browser,expected)?.filter(|fresh| checked_cookie.as_ref()!=Some(&fresh.credential.cookie)){
                checked_cookie = Some(fresh.credential.cookie.clone());
                match tokio::time::timeout(deadline.saturating_duration_since(Instant::now()),profile_id(&fresh.credential,ORIGIN)).await {
                    Ok(Ok(id)) if id==expected=>{
                        let _write=VAULT_WRITE.lock().map_err(|_|"系统凭据库暂不可用")?;
                        if generation.load(Ordering::SeqCst)!=epoch || load(owner)?.canvas_id!=expected {
                            return Ok(None);
                        }
                        save_session(owner,&fresh)?;
                        return Ok(Some(fresh.credential));
                    }
                    Ok(Ok(_))=>return Ok(None),
                    Ok(Err(error)) if error != session_error::LOGIN_REQUIRED => return Err(error),
                    Err(_) => return Err("CANVAS_NETWORK_UNAVAILABLE: 校方验证超时，稍后重试".into()),
                    _=>{}
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }
    Ok(None)
}

fn capture_session(window: &tauri::WebviewWindow, account_id: u64) -> Result<Option<SavedSession>, String> {
    let cookies = window.cookies_for_url(ORIGIN.parse().unwrap())
        .map_err(|_| "CANVAS_BROWSER_UNAVAILABLE: 无法读取校方窗口会话")?;
    Ok(SavedSession::capture(cookies, account_id))
}

async fn profile_id(credential: &Credential, origin: &str) -> Result<u64, String> {
    let url = format!("{origin}/api/v1/users/self/profile");
    read_json(credential, &url, &|| Ok(())).await?["id"].as_u64().filter(|id| *id > 0)
        .ok_or_else(|| "CANVAS_INVALID_RESPONSE: 校方未返回有效身份".into())
}
static GENERATIONS: OnceLock<Mutex<HashMap<String,Arc<AtomicU64>>>> = OnceLock::new();
pub fn generation(owner:&str,request:&Request)->Result<(Arc<AtomicU64>,u64),String>{
    if let Request::LoginSchool{school_id,attempt_id}=request{catalog::login_allowed(school_id)?;if let Some(id)=attempt_id{uuid::Uuid::parse_str(id).map_err(|_|"登录请求无效")?;}}
    let _write=VAULT_WRITE.lock().map_err(|_|"连接状态不可用")?;
    let mut values=GENERATIONS.get_or_init(Default::default).lock().map_err(|_|"连接状态不可用")?;
    let value=values.entry(owner.into()).or_default().clone();
    if matches!(request,Request::Login|Request::LoginSchool{..}|Request::Disconnect|Request::CancelLogin){
        let mut attempts=LOGIN_ATTEMPTS.get_or_init(Default::default).lock().map_err(|_|"登录状态不可用")?;
        attempts.remove(owner);
        if let Request::LoginSchool{attempt_id:Some(id),..}=request{attempts.insert(owner.into(),id.clone());}
    }
    if matches!(request,Request::Disconnect|Request::Login|Request::LoginSchool{..}|Request::FinishLogin|Request::CancelLogin|Request::SetRememberLogin{..}){value.fetch_add(1,Ordering::SeqCst);clear_drafts(owner);}
    let epoch=value.load(Ordering::SeqCst);Ok((value,epoch))
}
// Caller holds VAULT_WRITE so cancellation cannot interleave with a successful save or new login.
fn cancel_attempt(owner:&str,id:&str)->Result<bool,String>{
    let mut values=GENERATIONS.get_or_init(Default::default).lock().map_err(|_|"连接状态不可用")?;
    let mut attempts=LOGIN_ATTEMPTS.get_or_init(Default::default).lock().map_err(|_|"登录状态不可用")?;
    if attempts.get(owner).map(String::as_str)!=Some(id){return Ok(false)}
    attempts.remove(owner);values.entry(owner.into()).or_default().fetch_add(1,Ordering::SeqCst);clear_drafts(owner);Ok(true)
}
fn drafts() -> &'static Mutex<HashMap<String,Draft>> { DRAFTS.get_or_init(Default::default) }
fn consume(items:&mut HashMap<String,Draft>,ticket:&str,owner:&str,binding:&str,canvas_id:u64)->Result<Draft,String>{
    if !items.get(ticket).is_some_and(|d|d.owner==owner&&d.binding==binding&&d.canvas_id==canvas_id&&d.created.elapsed()<Duration::from_secs(300)){return Err("确认已失效，请重新选择作业和材料".into());}
    Ok(items.remove(ticket).unwrap())
}
fn vault_root(owner:&str)->String{format!("fudan.canvas.{owner}")}
fn load(owner:&str)->Result<Credential,String> {
    Ok(load_session(owner)?.ok_or(session_error::LOGIN_REQUIRED)?.credential)
}
fn load_session(owner: &str) -> Result<Option<SavedSession>, String> {
    let raw = session_vault::load(&vault_root(owner)).map_err(|error| {
        if error.starts_with("本地登录凭据") {session_error::LOGIN_REQUIRED.to_owned()}
        else {format!("CANVAS_LOCAL_STORAGE: {error}")}
    })?;
    let Some(raw) = raw else {return Ok(None)};
    let saved: SavedSession = serde_json::from_str(&raw).map_err(|_| session_error::LOGIN_REQUIRED)?;
    if saved.credential.canvas_id == 0 || saved.credential.cookie.is_empty() {
        return Err(session_error::LOGIN_REQUIRED.into());
    }
    Ok(Some(saved))
}
fn save_session(owner: &str, saved: &SavedSession) -> Result<(), String> {
    let raw = serde_json::to_string(saved).map_err(|_| "CANVAS_LOCAL_STORAGE: 无法准备登录会话")?;
    session_vault::save(&vault_root(owner), &raw).map_err(|error| format!("CANVAS_LOCAL_STORAGE: {error}"))
}
fn client()->Result<Client,String>{
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    CLIENT.get_or_init(|| {
        client_builder().timeout(Duration::from_secs(20)).build()
            .map_err(|_| "无法建立校方连接".into())
    }).clone()
}
fn client_builder() -> reqwest::ClientBuilder {
    let builder = Client::builder().redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never()).connect_timeout(Duration::from_secs(8));
    #[cfg(test)] let builder = builder.no_proxy();
    builder
}
fn page(value:u32)->Result<u32,String>{if (1..=10000).contains(&value){Ok(value)}else{Err("页码无效".into())}}
fn number(value:u64)->Result<u64,String>{if value>0{Ok(value)}else{Err("课程或作业标识无效".into())}}
fn login_url(url:&reqwest::Url)->bool {url.scheme()=="https" && url.port_or_known_default()==Some(443) && url.username().is_empty() && url.password().is_none() && matches!(url.host_str(),Some("elearning.fudan.edu.cn"|"id.fudan.edu.cn"|"uis.fudan.edu.cn"|"fdjwgl.fudan.edu.cn"|"ehall.fudan.edu.cn"))}
fn upload_url(value:&str)->Result<reqwest::Url,String>{
    let u=reqwest::Url::parse(value).map_err(|_|"校方上传地址无效")?;
    if u.origin().ascii_serialization()!=ORIGIN || !u.username().is_empty() || u.password().is_some(){return Err("校方要求外部存储上传，请在官方页面完成此材料上传".into());}
    Ok(u)
}
fn csrf_decode(value:&str)->String{
    let mut out=Vec::new();let bytes=value.as_bytes();let mut i=0;
    while i<bytes.len(){if bytes[i]==b'%'&&i+2<bytes.len(){if let (Some(a),Some(b))=((bytes[i+1] as char).to_digit(16),(bytes[i+2] as char).to_digit(16)){out.push((a*16+b) as u8);i+=3;continue;}}out.push(bytes[i]);i+=1;}
    String::from_utf8(out).unwrap_or_default()
}
async fn api(c:&Credential,method:Method,path:&str,body:Option<Value>)->Result<Value,String>{
    let url = format!("{ORIGIN}/api/v1{path}");
    if method == Method::GET {
        return read_json(c, &url, &|| Ok(())).await;
    }
    api_at(c,method,&url,body).await
}
async fn read_json(credential: &Credential, url: &str, current: &impl Fn() -> Result<(), String>) -> Result<Value, String> {
    retry_canvas_read(current, || api_at(credential, Method::GET, url, None)).await
}

async fn retry_canvas_read<T, F: std::future::Future<Output=Result<T,String>>>(
    current: &impl Fn() -> Result<(), String>, read: impl Fn() -> F,
) -> Result<T,String> {
    current()?;
    let initial = read().await;
    current()?;
    if initial.as_ref().is_err_and(|error| error.starts_with("CANVAS_NETWORK_UNAVAILABLE:") || error.starts_with("CANVAS_UPSTREAM_BUSY:") || error == "校方响应中断") {
        tokio::time::sleep(Duration::from_millis(250)).await;
        current()?;
        let result = read().await;
        current()?;
        return result;
    }
    initial
}
async fn authenticated_read(owner: &str, credential: &Credential, path: &str, current: &impl Fn() -> Result<(), String>) -> Result<Value, String> {
    current()?;
    let result = read_json(credential, &format!("{ORIGIN}/api/v1{path}"), current).await;
    current()?;
    if result.as_ref().is_err_and(|error| error == session_error::LOGIN_REQUIRED) {
        let fresh = validated_session(owner,Some(credential.canvas_id)).await?;
        current()?;
        if fresh.canvas_id != credential.canvas_id {
            return Err(session_error::LOGIN_REQUIRED.into());
        }
        if fresh.cookie != credential.cookie || fresh.csrf != credential.csrf {
            let result = api_at(&fresh, Method::GET, &format!("{ORIGIN}/api/v1{path}"), None).await;
            current()?;
            return result;
        }
        if profile_id(&fresh, ORIGIN).await? == credential.canvas_id {
            current()?;
            return Err("CANVAS_ACCESS_DENIED: 校方未开放此项权限".into());
        }
    }
    result
}
// Private transport seam for loopback contract tests; never exposed as an IPC or PA tool.
async fn api_at(c:&Credential,method:Method,url:&str,body:Option<Value>)->Result<Value,String>{
    let read_only=method==Method::GET;
    if method!=Method::GET && c.csrf.is_empty(){return Err("校方会话缺少提交授权，请重新完成官方登录".into());}
    let mut request=client()?.request(method,url).header("Cookie",&c.cookie).header("X-CSRF-Token",&c.csrf).header("Accept","application/json");
    if let Some(body)=body { request=request.json(&body); }
    let response=request.send().await.map_err(|_error|{
        #[cfg(test)] eprintln!("synthetic transport error: {_error:?}");
        if read_only {"CANVAS_NETWORK_UNAVAILABLE: 校园网络暂不可用，请稍后重试"} else {"校方请求未取得回执；提交操作请先查询回执，不要重复提交"}
    })?;
    if !response.status().is_success(){
        if !read_only && (response.status().is_server_error() || response.status() == reqwest::StatusCode::REQUEST_TIMEOUT) {
            return Err("校方请求未取得回执；提交操作请先查询回执，不要重复提交".into());
        }
        return Err(response_error(&response));
    }
    super::bounded_json_limit(response,2*1024*1024).await.map_err(|error| {
        if read_only { error } else { "校方请求未取得回执；提交操作请先查询回执，不要重复提交".into() }
    })
}
fn response_error(response:&reqwest::Response)->String{
    if matches!(response.status().as_u16(), 502 | 503 | 504) {
        return "CANVAS_UPSTREAM_BUSY: 校园服务暂不可用，请稍后重试".into();
    }
    let login=response.headers().get("location").and_then(|v|v.to_str().ok())
        .and_then(|v|response.url().join(v).ok()).is_some_and(|u|login_url(&u)&&
            (matches!(u.host_str(),Some("id.fudan.edu.cn"|"uis.fudan.edu.cn"))||u.path()=="/login"||u.path().starts_with("/login/")));
    session_error::http_error(response.status().as_u16(),login).into()
}
fn label(owner:&str)->String{format!("fudan-login-{owner}")}
fn portal_label(owner: &str) -> String { format!("fudan-academic-{owner}") }
fn clear_drafts(owner:&str){if let Ok(mut items)=drafts().lock(){items.retain(|_,d|d.owner!=owner);}}
fn submission_comment(comment: Option<&str>) -> Result<Option<&str>, String> {
    let Some(comment) = comment.filter(|text| !text.trim().is_empty()) else { return Ok(None); };
    if comment.len() > 20_000 || comment.contains('\0') {
        return Err("提交备注过长或含无效字符".into());
    }
    Ok(Some(comment))
}

fn submission_body(kind: &str, text: &str, file_ids: &[u64], comment: Option<&str>) -> Value {
    let mut body = if file_ids.is_empty() {
        let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\n', "<br>");
        json!({"submission":{"submission_type":kind,"body":escaped}})
    } else {
        json!({"submission":{"submission_type":kind,"file_ids":file_ids}})
    };
    if let Some(text) = comment {
        body["comment"] = json!({"text_comment":text});
    }
    body
}

fn remember_draft(draft: Draft, current: &impl Fn() -> Result<(), String>) -> Result<String, String> {
    let ticket = uuid::Uuid::new_v4().to_string();
    let _guard = VAULT_WRITE.lock().map_err(|_| "连接状态不可用")?;
    current()?;
    let mut items = drafts().lock().map_err(|_| "提交预览暂不可用")?;
    items.retain(|_, item| item.created.elapsed() < Duration::from_secs(300) && item.owner != draft.owner);
    items.insert(ticket.clone(), draft);
    Ok(ticket)
}

pub(super) async fn prepare_file_submission(
    binding: &super::CanvasBinding,
    course: u64,
    assignment: u64,
    file: std::fs::File,
    filename: &str,
    comment: Option<&str>,
) -> Result<Value, String> {
    number(course)?;
    number(assignment)?;
    let comment = submission_comment(comment)?;
    let (generation, epoch) = generation(&binding.owner, &Request::Status)?;
    binding_current(binding)?;
    if epoch != binding.epoch { return Err("校园连接已变化".into()); }
    let current = || {
        if generation.load(Ordering::SeqCst) == epoch { Ok(()) }
        else { Err("校园连接已变化".into()) }
    };
    let credential = live_credential(&binding.owner).await?;
    current()?;
    if credential.canvas_id != binding.account_id { return Err(session_error::LOGIN_REQUIRED.into()); }
    let detail = authenticated_read(&binding.owner, &credential, &format!("/courses/{course}/assignments/{assignment}"), &current).await?;
    if detail["id"].as_u64() != Some(assignment) || detail["locked_for_user"] == true
        || !detail["submission_types"].as_array().is_some_and(|types| types.iter().any(|kind| kind == "online_upload"))
    {
        return Err("此作业未开放文件提交，请在官方页面查看".into());
    }
    let uploaded = upload::scoped_file(&binding.owner, binding.account_id, course, assignment, file, filename, &current).await?;
    let id = uploaded["id"].as_u64().ok_or("校方未确认材料上传")?;
    let ticket = remember_draft(Draft {
        owner: binding.owner.clone(), binding: "original-local".into(), course, assignment,
        canvas_id: binding.account_id, body: submission_body("online_upload", "", &[id], comment), created: Instant::now(),
    }, &current)?;
    Ok(json!({"ticket":ticket,"assignment":detail["name"],"courseId":course,"text":"","files":[uploaded],"comment":comment,"expiresInSeconds":300}))
}
async fn finish_login(window:&tauri::WebviewWindow,owner:&str,current:&impl Fn()->Result<(),String>)->Result<Value,String>{
    let browser = window.app_handle().get_webview_window(&label(owner)).ok_or("请先打开校方登录窗口")?;
    let url = browser.url().map_err(|_| "CANVAS_BROWSER_UNAVAILABLE: 无法确认校方登录页面")?;
    if !canvas_returned(&url) {
        return Err("CANVAS_LOGIN_PENDING: 请先在校方窗口完成登录".into());
    }
    let mut saved = capture_session(&browser, 0)?.ok_or("CANVAS_LOGIN_PENDING: 正在等待校方登录会话")?;
    saved.credential.canvas_id = profile_id(&saved.credential, ORIGIN).await?;
    let _write = VAULT_WRITE.lock().map_err(|_| "系统凭据库暂不可用")?;
    current()?;
    let current_url = browser.url().map_err(|_| "CANVAS_BROWSER_UNAVAILABLE: 无法确认校方登录页面")?;
    if !canvas_returned(&current_url) {
        return Err("CANVAS_LOGIN_PENDING: 请先在校方窗口完成登录".into());
    }
    save_session(owner, &saved)?;
    let check = load(owner)?;
    if check.canvas_id != saved.credential.canvas_id || check.cookie != saved.credential.cookie {
        return Err("CANVAS_LOCAL_STORAGE: 会话保存后校验失败，请重试".into());
    }
    clear_drafts(owner);
    if let Ok(mut attempts)=LOGIN_ATTEMPTS.get_or_init(Default::default).lock(){attempts.remove(owner);}
    let _=window.emit("fudan-login-complete",json!({"owner":owner,"connected":true}));
    let _=window.emit("fudan-connection-changed",json!({"connected":true}));
    let remembered=remembered_browser::enabled(owner).unwrap_or(false);
    // Keep the remembered profile visible for WebView2's password save prompt.
    if remembered { mark_portal(browser.label(),true)?; }
    else { let _ = browser.hide(); }
    Ok(json!({"connected":true,"sessionState":"verified","rememberLogin":remembered}))
}

fn canvas_returned(url: &reqwest::Url) -> bool {
    login_url(url) && url.origin().ascii_serialization() == ORIGIN
        && !url.path().starts_with("/login") && !url.path().starts_with("/logout")
}

fn login_can_settle(error: &str) -> bool {
    ["CANVAS_LOGIN_PENDING:", "CANVAS_LOGIN_REQUIRED:", "CANVAS_NETWORK_UNAVAILABLE:",
        "CANVAS_UPSTREAM_BUSY:", "CANVAS_BROWSER_UNAVAILABLE:"].iter().any(|prefix| error.starts_with(prefix))
}
fn official_destination(service:&str,course:Option<u64>,assignment:Option<u64>)->Result<String,String>{
    match service {
        "fdjwgl" => Ok("https://fdjwgl.fudan.edu.cn/student/home".into()),
        "ehall" => Ok("https://ehall.fudan.edu.cn/".into()),
        "elearning" => Ok(format!("{ORIGIN}/")),
        "assignment" => Ok(format!("{ORIGIN}/courses/{}/assignments/{}",number(course.ok_or("请选择课程")?)?,number(assignment.ok_or("请选择作业")?)?)),
        _ => Err("不支持的校方服务".into())
    }
}
// Keep the browser's own ephemeral UIS session within this product and owner.
fn open_official(window:&tauri::WebviewWindow, owner:&str, destination:&str)->Result<(),String>{
    let url=destination.parse().map_err(|_|"校方地址无效")?;
    if !login_url(&url){return Err("不支持的校方地址".into());}
    let canvas = url.origin().ascii_serialization() == ORIGIN;
    let login = canvas && url.path() == "/login";
    let window_label = if canvas { label(owner) } else { portal_label(owner) };
    // The portal close button should dismiss the page without discarding UIS cookies.
    // During Login the same button must still cancel the waiting request.
    mark_portal(&window_label,!login)?;
    if let Some(w)=window.app_handle().get_webview_window(&window_label){
        w.navigate(url).map_err(|_|"无法打开校方页面")?;
        w.show().and_then(|_|w.set_focus()).map_err(|_|"无法显示校方窗口")?;
    }else{
        let saved = if canvas && !login { load_session(owner).ok().flatten() } else { None };
        let restore = saved.as_ref().map(|session| session.cookies_for_restore().collect::<Vec<_>>()).unwrap_or_default();
        let start = if restore.is_empty() {url.clone()} else {"about:blank".parse().unwrap()};
        let w=tauri::WebviewWindowBuilder::new(window.app_handle(),&window_label,tauri::WebviewUrl::External(start))
            .title("复旦大学").inner_size(960.,720.).visible(restore.is_empty()).incognito(true)
            .on_navigation(|url| url.as_str()=="about:blank" || login_url(url))
            .on_new_window(|_,_|tauri::webview::NewWindowResponse::Deny)
            .build().map_err(|_|"CANVAS_BROWSER_UNAVAILABLE: 无法打开校方窗口")?;
        if !restore.is_empty() {
            for cookie in restore {
                if w.set_cookie(cookie).is_err() {
                    let _ = w.destroy();
                    return Err("CANVAS_BROWSER_UNAVAILABLE: 无法恢复校方窗口会话".into());
                }
            }
            w.navigate(url).and_then(|_| w.show()).and_then(|_| w.set_focus())
                .map_err(|_| "CANVAS_BROWSER_UNAVAILABLE: 无法打开校方页面")?;
        }
        watch_school_window(&w);
    }
    Ok(())
}
pub async fn handle(window:&tauri::WebviewWindow,owner:&str,binding:&str,request:Request,current:impl Fn()->Result<(),String>)->Result<Value,String>{
    register_app(owner,window.app_handle());
    current()?;
    let request=if let Request::LoginSchool{school_id,..}=request{
        catalog::login_allowed(&school_id)?;
        Request::Login
    }else{request};
    match request {
        Request::Schools => return Ok(catalog::schools()),
        Request::CancelLoginAttempt{attempt_id}=>{
            let _write=VAULT_WRITE.lock().map_err(|_|"登录状态不可用")?;
            if !cancel_attempt(owner,&attempt_id)?{return Ok(json!({"cancelled":false}))}
            if let Some(w)=window.app_handle().get_webview_window(&label(owner)){w.destroy().map_err(|_|"无法关闭校方窗口")?;}
            return Ok(json!({"cancelled":true}));
        },
        Request::OpenOfficial{service,course_id,assignment_id}=>{
            let _browser=LOGIN_BROWSER.lock().await;
            current()?;
            let destination=official_destination(&service,course_id,assignment_id)?;
            if matches!(service.as_str(),"elearning"|"assignment") && remembered_browser::enabled(owner)? {
                let w=remembered_window(window,owner).await?;
                remembered_browser::configure(&w,true).await?;
                current()?;
                mark_portal(w.label(),true)?;
                w.navigate(destination.parse().unwrap()).and_then(|_|w.show()).and_then(|_|w.set_focus()).map_err(|_|"无法打开校方页面")?;
            }else{
                open_official(window,owner,&destination)?;
            }
            return Ok(json!({"opened":true,"integrated":false}));
        },
        Request::Status => return Ok(json!({"connected":load(owner).is_ok(),"scope":"Canvas","schoolId":"fudan","academicRegistration":false,"rememberLogin":remembered_browser::prefer_for_login(owner)?,"rememberLoginAvailable":cfg!(windows)})),
        Request::SetRememberLogin{enabled}=>{
            let _browser=LOGIN_BROWSER.lock().await;
            current()?;
            if remembered_browser::prefer_for_login(owner)?!=enabled || remembered_browser::enabled(owner)?!=enabled {
                if enabled {
                    if let Some(w)=window.app_handle().get_webview_window(&label(owner)){w.destroy().map_err(|_|"无法关闭校方窗口")?;}
                    remembered_browser::save(owner,true)?;
                } else {
                    let w=remembered_window(window,owner).await?;
                    remembered_browser::configure(&w,false).await?;
                    current()?;
                    remembered_browser::save(owner,false)?;
                    w.destroy().map_err(|_|"无法关闭校方窗口")?;
                }
            }
            return Ok(json!({"rememberLogin":enabled}));
        },
        Request::Login => {
            let remember = remembered_browser::prefer_for_login(owner)?;
            let attempt = uuid::Uuid::new_v4().to_string();
            {
                let _browser=LOGIN_BROWSER.lock().await;
                current()?;
                if remember {
                    if !remembered_browser::enabled(owner)? {
                        if let Some(w) = window.app_handle().get_webview_window(&label(owner)) {
                            w.destroy().map_err(|_|"无法关闭旧登录窗口")?;
                        }
                        remembered_browser::save(owner,true)?;
                    }
                    let w=remembered_window(window,owner).await?;
                    remembered_browser::configure(&w,true).await?;
                    current()?;
                    mark_portal(w.label(),false)?;
                    w.navigate(format!("{ORIGIN}/login").parse().unwrap()).and_then(|_|w.show()).and_then(|_|w.set_focus()).map_err(|_|"无法打开校方登录页面")?;
                } else {
                    open_official(window,owner,&format!("{ORIGIN}/login"))?;
                }
            }
            let deadline=Instant::now()+Duration::from_secs(600);
            loop {
                current()?;
                let Some(w)=window.app_handle().get_webview_window(&label(owner)) else{return Err("已取消校方登录".into())};
                let url=w.url().map_err(|_|"无法确认校方登录页面")?;
                if remember { remembered_browser::continue_autofilled(&w,&url,&attempt); }
                if canvas_returned(&url) {
                    match finish_login(window,owner,&current).await {
                        Ok(result)=>return Ok(result),
                        Err(error) if login_can_settle(&error)=>{},
                        Err(error)=>return Err(error),
                    }
                }
                if Instant::now()>deadline{return Err("登录等待已超时，窗口仍保留，可重试或取消".into());}
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        },
        Request::FinishLogin => return finish_login(window,owner,&current).await,
        Request::CancelLogin => {
            let _write=VAULT_WRITE.lock().map_err(|_|"登录状态不可用")?;current()?;
            if let Ok(mut attempts)=LOGIN_ATTEMPTS.get_or_init(Default::default).lock(){attempts.remove(owner);}
            if let Some(w)=window.app_handle().get_webview_window(&label(owner)){w.destroy().map_err(|_|"无法关闭校方窗口，请重试")?;}
            return Ok(json!({"cancelled":true}));
        },
        Request::Disconnect => {
            let _browser=LOGIN_BROWSER.lock().await;
            current()?;
            if remembered_browser::enabled(owner)? {
                let w=remembered_window(window,owner).await?;
                remembered_browser::configure(&w,false).await?;
                current()?;
                // configure(false) already cleared this profile, including its saved passwords.
            }
            let _write=VAULT_WRITE.lock().map_err(|_|"系统凭据库暂不可用")?;
            current()?;
            session_vault::clear(&vault_root(owner))?;
            let _=window.emit("fudan-connection-changed",json!({"connected":false}));
            clear_drafts(owner);
            if let Some(w)=window.app_handle().get_webview_window(&label(owner)){let _=w.destroy();}
            return Ok(json!({"connected":false}));
        },_=>{}
    }
    let c=live_credential(owner).await?;
    let path=match request {
        Request::CurrentCourses{page:p}=>{
            let result=api(&c,Method::GET,&format!("/courses?enrollment_type=student&enrollment_state=active&include[]=term&per_page=50&page={}",page(p)?),None).await?;
            current()?;let rows=result.as_array().ok_or("校方课程响应无效")?;let now=chrono::Utc::now();
            return Ok(json!({"items":rows.iter().filter(|v|timetable::period(v,now)=="current").collect::<Vec<_>>(),"unknown":rows.iter().filter(|v|timetable::period(v,now)=="unknown").collect::<Vec<_>>(),"nextPage":if rows.len()==50{Some(p+1)}else{None},"source":"canvas_enrolments","academicRegistration":false}));
        },
        Request::Timetable{course_id,start,end,page:p}=>{
            let (s,e)=timetable::range(&start,&end)?;number(course_id)?;page(p)?;
            let rows=api(&c,Method::GET,&format!("/calendar_events?type=event&context_codes[]=course_{course_id}&start_date={s}&end_date={e}&per_page=50&page={p}"),None).await?;
            current()?;return timetable::course_events(&rows,course_id,p);
        },
        Request::CourseFiles{course_id,page:p}=>return materials::list(&c,number(course_id)?,page(p)?,&current).await,
        Request::AssignmentFiles{course_id,assignment_id}=>return materials::assignment_files(&c,number(course_id)?,number(assignment_id)?,&current).await,
        Request::DownloadFile{course_id,file_id}=>return materials::download(&c,number(course_id)?,number(file_id)?,&current).await,

        Request::Courses{page:p}=>format!("/courses?enrollment_type=student&include[]=term&per_page=50&page={}",page(p)?),
        Request::Enrolments{page:p}=>format!("/users/self/enrollments?type[]=StudentEnrollment&state[]=active&state[]=completed&per_page=50&page={}",page(p)?),
        Request::Calendar{course_id,start,end,page:p}=>{
            let s=chrono::NaiveDate::parse_from_str(&start,"%Y-%m-%d").map_err(|_|"开始日期无效")?;
            let e=chrono::NaiveDate::parse_from_str(&end,"%Y-%m-%d").map_err(|_|"结束日期无效")?;
            if e<s||(e-s).num_days()>93{return Err("请查询不超过93天的课程日历".into());}
            format!("/calendar_events?context_codes[]=course_{}&start_date={s}&end_date={e}&per_page=50&page={}",number(course_id)?,page(p)?)
        },
        Request::Assignments{course_id,page:p}=>format!("/courses/{}/assignments?per_page=50&page={}",number(course_id)?,page(p)?),
        Request::Files{page:p}=>format!("/users/self/files?per_page=50&page={}",page(p)?),
        Request::Assignment{course_id,assignment_id}=>format!("/courses/{}/assignments/{}?include[]=submission",number(course_id)?,number(assignment_id)?),
        Request::Receipt{course_id,assignment_id}=>format!("/courses/{}/assignments/{}/submissions/self",number(course_id)?,number(assignment_id)?),
        Request::Prepare{course_id,assignment_id,text,file_ids,comment}=>{
            number(course_id)?;number(assignment_id)?;
            let comment = submission_comment(comment.as_deref())?;
            if text.len()>100000 || file_ids.len()>20 || (text.trim().is_empty()==file_ids.is_empty()) {return Err("请选择文字或已上传材料中的一种提交方式".into());}
            let assignment=authenticated_read(owner,&c,&format!("/courses/{course_id}/assignments/{assignment_id}"),&current).await?;
            let kind=if file_ids.is_empty(){"online_text_entry"}else{"online_upload"};
            if assignment["locked_for_user"]==true || !assignment["submission_types"].as_array().is_some_and(|a|a.iter().any(|v|v==kind)){return Err("作业未开放或不接受此提交方式".into());}
            let mut files=Vec::new();
            for id in &file_ids {
                number(*id)?;
                let file=authenticated_read(owner,&c,&format!("/users/self/files/{id}"),&current).await?;
                if file["id"].as_u64()!=Some(*id){return Err("材料校验失败".into());}
                files.push(json!({"id":id,"name":file["display_name"],"size":file["size"]}));
            }
            let body=submission_body(kind,&text,&file_ids,comment);
            let ticket=remember_draft(Draft{owner:owner.into(),binding:binding.into(),course:course_id,assignment:assignment_id,canvas_id:c.canvas_id,body,created:Instant::now()},&current)?;
            return Ok(json!({"ticket":ticket,"assignment":assignment["name"],"courseId":course_id,"text":text,"files":files,"comment":comment,"expiresInSeconds":300}));
        },
        Request::Submit{ticket}=>{
            let c = validated_session(owner, Some(c.canvas_id)).await?;
            current()?;
            let draft={let mut items=drafts().lock().map_err(|_|"提交确认暂不可用")?;
                consume(&mut items,&ticket,owner,binding,c.canvas_id)?};
            // Consume before sending: an ambiguous network result must be reconciled, never retried automatically.
            return api(&c,Method::POST,&format!("/courses/{}/assignments/{}/submissions",draft.course,draft.assignment),Some(draft.body)).await;
        },_=>return Err("不支持的校方操作".into())
    };
    authenticated_read(owner,&c,&path,&current).await
}
pub(super) fn binding(owner:&str)->Result<Option<super::CanvasBinding>,String>{
 let raw=session_vault::load(&vault_root(owner))?;let Some(raw)=raw else{return Ok(None)};
 let c:Credential=serde_json::from_str(&raw).map_err(|_|session_error::LOGIN_REQUIRED)?;
 let (_,epoch)=generation(owner,&Request::Status)?;
 Ok(Some(super::CanvasBinding{source:ORIGIN.into(),account_id:c.canvas_id,epoch,owner:owner.into()}))
}
pub(super) fn binding_current(b:&super::CanvasBinding)->Result<(),String>{
 let (_,epoch)=generation(&b.owner,&Request::Status)?;
 if b.source!=ORIGIN||epoch!=b.epoch||load(&b.owner)?.canvas_id!=b.account_id{return Err("校方绑定已变化".into())}Ok(())
}
pub(super) async fn file_bytes(b:&super::CanvasBinding,course:u64,id:u64)->Result<(Value,Vec<u8>),String>{
 binding_current(b)?;let c=live_credential(&b.owner).await?;materials::bytes(&c,number(course)?,number(id)?,&||binding_current(b)).await
}
fn next_page(link:&str,url:&str)->Result<Option<String>,String>{
 let base=reqwest::Url::parse(url).map_err(|_|"校方分页地址无效")?;
 for part in link.split(','){
  let Some((target,attributes))=part.split_once('>')else{continue};
  if !attributes.split(';').any(|a|a.trim()=="rel=\"next\""||a.trim()=="rel=next"){continue}
  let target=target.trim().strip_prefix('<').ok_or("校方分页格式无效")?;
  let next=base.join(target).map_err(|_|"校方分页地址无效")?;
  if next.origin()!=base.origin()||next.path()!=base.path()||!next.username().is_empty()||next.password().is_some(){return Err("校方分页地址跨域或路径变化".into())}
  return Ok(Some(next.to_string()));
 }
 Ok(None)
}
struct PageSet{items:Vec<Value>,unavailable:Option<u16>}
async fn all_pages(c:&Credential,path:&str,check:&impl Fn()->Result<(),String>)->Result<Vec<Value>,String>{Ok(pages(c,path,check,false).await?.items)}
async fn pages(c:&Credential,path:&str,check:&impl Fn()->Result<(),String>,optional_directory:bool)->Result<PageSet,String>{
 let separator=if path.contains('?'){"&"}else{"?"};let url=format!("{ORIGIN}/api/v1{path}{separator}per_page=50&page=1");
 pages_at(c,url,check,optional_directory).await
}
// The URL seam is private and used only by synthetic loopback tests.
async fn pages_at(c:&Credential,mut url:String,check:&impl Fn()->Result<(),String>,optional_directory:bool)->Result<PageSet,String>{
 let mut result=Vec::new();let mut visited=std::collections::HashSet::new();
 for _ in 0..20{
  check()?;if !visited.insert(url.clone()){return Err("校方分页循环，已保留本地内容".into())}
  let page = retry_canvas_read(check, || async {
  let response=client()?.get(&url).header("Cookie",&c.cookie).header("Accept","application/json").send().await.map_err(|_|"CANVAS_NETWORK_UNAVAILABLE: 校园网络暂不可用，请稍后重试")?;check()?;
  let status=response.status().as_u16();
  if optional_directory&&matches!(status,403|404){return Ok(Err(status))}
  if !response.status().is_success(){return Err(response_error(&response))}
  let header=response.headers().get("link").map(|v|v.to_str().map_err(|_|"校方分页格式无效")).transpose()?.unwrap_or("");
  let next=next_page(header,&url)?;
  let data=super::bounded_json_limit(response,2*1024*1024).await?;
  Ok(Ok((data,next)))
  }).await?;
  let (data,next)=match page {Ok(page)=>page,Err(status)=>return Ok(PageSet{items:result,unavailable:Some(status)})};
  result.extend(data.as_array().ok_or("校方分页响应无效")?.iter().cloned());
  if let Some(next)=next{url=next}else{return Ok(PageSet{items:result,unavailable:None})}
 }
 Err("校方记录超过本次完整同步范围，已保留原本地内容".into())
}
async fn course_files_at(c:&Credential,origin:&str,id:u64,references:&HashMap<u64,Vec<u64>>,event_refs:&HashMap<u64,Vec<u64>>,check:&impl Fn()->Result<(),String>)->Result<(Vec<Value>,Value),String>{
  let directory=pages_at(c,format!("{origin}/api/v1/courses/{id}/files?per_page=50&page=1"),check,true).await?;
  let mut files=Vec::new();let mut listed:HashMap<u64,Value>=directory.items.into_iter().filter(|v|materials::available(v)).map(|v|(v["id"].as_u64().unwrap(),v)).collect();
  let mut referenced=references.keys().chain(event_refs.keys()).copied().collect::<Vec<_>>();referenced.sort_unstable();referenced.dedup();
  if referenced.len()>500{return Err("课程引用材料过多，本次未完成同步".into())}
  let mut unavailable=Vec::new();
  for file_id in referenced{if !listed.contains_key(&file_id){check()?;match materials::referenced_file_at(c,&format!("{origin}/api/v1/courses/{id}/files/{file_id}"),file_id,check).await?{Some(file)=>{listed.insert(file_id,file);},None=>unavailable.push(file_id)}}}
  let coverage=json!({"course_id":id,"assignments":true,"events":true,"files":directory.unavailable.is_none()&&unavailable.is_empty(),"filesStatus":directory.unavailable,"unavailableFileIds":unavailable});
  let mut listed=listed.into_iter().collect::<Vec<_>>();listed.sort_by_key(|(id,_)|*id);
  for (file_id,file) in listed{let related=references.get(&file_id);let mut meta=materials::metadata(&file,id,related.and_then(|ids|ids.first().copied()));if let Some(ids)=related{meta["assignment_ids"]=json!(ids);}if let Some(ids)=event_refs.get(&file_id){meta["event_id"]=json!(ids.first());meta["event_ids"]=json!(ids);if related.is_none(){meta["category"]=json!("event");}}files.push(meta);}

 Ok((files,coverage))
}
fn complete_roster_ids(courses: &[Value]) -> Option<Vec<u64>> {
    courses.iter().map(|row| row["id"].as_u64().filter(|id| *id > 0)).collect()
}
// A missing optional scope cannot invalidate data already read. Authentication
// and local binding changes still stop the complete transaction.
async fn optional_scope<T>(
    budget: Instant,
    limit: Duration,
    current: &impl Fn() -> Result<(), String>,
    request: impl std::future::Future<Output = Result<T, String>>,
) -> Result<Option<T>, String> {
    current()?;
    let time = budget.saturating_duration_since(Instant::now()).min(limit);
    if time.is_zero() {
        return Ok(None);
    }
    let result = tokio::time::timeout(time, request).await;
    current()?;
    match result {
        Ok(Ok(data)) => Ok(Some(data)),
        Ok(Err(error)) if error.starts_with("CANVAS_LOGIN_REQUIRED:") => Err(error),
        Ok(Err(_)) | Err(_) => Ok(None),
    }
}

pub(super) async fn snapshot(b:&super::CanvasBinding,start:&str,end:&str)->Result<Value,String>{
 let (s,e)=timetable::range(start,end)?;
 binding_current(b)?;
 let owner=&b.owner;
 let c=validated_session(owner, Some(b.account_id)).await?;
 let check=|| binding_current(b);
 let roster=all_pages(&c,"/courses?enrollment_type=student&enrollment_state=active&include[]=term",&check).await?;
 let active_ids=complete_roster_ids(&roster).ok_or("校方课程标识无效")?;
 let now=chrono::Utc::now();
 let mut included=Vec::new();
 let mut assignments=Vec::new();
 let mut unavailable_courses=Vec::new();
 let mut assignment_refs=HashMap::new();
 let core_budget=Instant::now()+Duration::from_secs(65);
 for (course,id) in roster.into_iter().zip(active_ids.iter().copied()) {
  if !matches!(timetable::period(&course,now),"current"|"unknown"){continue}
  let tasks=optional_scope(core_budget,Duration::from_secs(10),&check,
      pages(&c,&format!("/courses/{id}/assignments?include[]=submission"),&check,true)).await?;
  if tasks.as_ref().is_none_or(|rows| rows.unavailable.is_some() || rows.items.iter().any(|a| !a["id"].as_u64().is_some_and(|id|id>0))) {
   unavailable_courses.push(json!({"course_id":id,"assignmentsStatus":tasks.and_then(|rows|rows.unavailable)}));
   continue;
  }
  let mut references:HashMap<u64,Vec<u64>>=HashMap::new();
  for a in tasks.unwrap().items {
   for file_id in materials::attachment_ids(a["description"].as_str().unwrap_or(""),id){references.entry(file_id).or_default().push(a["id"].as_u64().unwrap());}
   assignments.push(json!({"id":a["id"],"course_id":id,"title":a["name"].as_str().unwrap_or("作业"),"due_at":a["due_at"],"submitted_at":a["submission"]["submitted_at"],"workflow_state":a["submission"]["workflow_state"],"submission_types":a["submission_types"]}));
  }
  assignment_refs.insert(id,references);
  included.push(course);
 }

 let extension_budget=Instant::now()+Duration::from_secs(30);
 let (planner_items,planner_complete,planner_status)=match optional_scope(extension_budget,Duration::from_secs(5),&check,planner::read(&c,s,e,now,&check)).await?{
  Some((items,status))=>(items,status.is_none(),status),
  None=>(Vec::new(),false,None),
 };
 let mut events=Vec::new();
 let mut event_coverage=Vec::new();
 let mut course_calendar=HashMap::new();
 for course in &included {
  let id=course["id"].as_u64().unwrap();
  let known=timetable::period(course,now)=="current";
  let window=if known{timetable::term_window(course)}else{Ok((s,e))};
  let mut complete=false;
  let mut seen=std::collections::HashSet::new();
  let mut refs:HashMap<u64,Vec<u64>>=HashMap::new();
  if let Ok((start,end))=window {
   complete=true;
   let course_budget=extension_budget.min(Instant::now()+Duration::from_secs(5));
   let mut coverage=Vec::new();
   for (from,through) in timetable::segments(start,end) {
    let path=format!("/calendar_events?type=event&context_codes[]=course_{id}&start_date={from}&end_date={through}");
    let rows=optional_scope(course_budget,Duration::from_secs(4),&check,pages(&c,&path,&check,true)).await?;
    let Some(rows)=rows.filter(|rows|rows.unavailable.is_none()) else{complete=false;break};
    for event in &rows.items {
     if let Some(event_id)=event["id"].as_u64(){
      for file_id in materials::attachment_ids(event["description"].as_str().unwrap_or(""),id){
       let ids=refs.entry(file_id).or_default();
       if !ids.contains(&event_id){ids.push(event_id);}
      }
     }
    }
    for event in timetable::course_events(&json!(rows.items),id,1)?["items"].as_array().unwrap(){
     if seen.insert(event["id"].as_u64().unwrap()){events.push(event.clone());}
    }
    coverage.push(json!({"course_id":id,"start":from.to_string(),"end":through.to_string(),"basis":if known{"official_term_dates"}else{"requested_window_unknown_term"}}));
   }
   if complete{event_coverage.extend(coverage);}
  }
  course_calendar.insert(id,(complete,refs));
 }

 let visible_budget=extension_budget.min(Instant::now()+Duration::from_secs(8));
 let mut scopes=vec![format!("user_{}",b.account_id)];
 let mut calendar_coverage=Vec::new();
 for (path,prefix) in [("/users/self/groups","group"),("/account_calendars?filter=enabled","account")]{
  let rows=optional_scope(visible_budget,Duration::from_secs(2),&check,pages(&c,path,&check,true)).await?;
  calendar_coverage.push(json!({"scope":prefix,"complete":rows.as_ref().is_some_and(|rows|rows.unavailable.is_none()),"status":rows.as_ref().and_then(|rows|rows.unavailable)}));
  if let Some(rows)=rows{
   for row in rows.items{if let Some(id)=row["id"].as_u64().filter(|id|*id>0){scopes.push(format!("{prefix}_{id}"));}}
  }
 }
 let mut visible_events=Vec::new();
 let mut seen=std::collections::HashSet::new();
 let mut unique=std::collections::HashSet::new();
 for context in scopes.into_iter().filter(|scope|unique.insert(scope.clone())).take(100) {
  for (from,to) in timetable::segments(s,e){
   let path=format!("/calendar_events?type=event&context_codes[]={context}&start_date={from}&end_date={to}");
   let rows=optional_scope(visible_budget,Duration::from_secs(3),&check,pages(&c,&path,&check,true)).await?;
   calendar_coverage.push(json!({"scope":context,"start":from.to_string(),"end":to.to_string(),"complete":rows.as_ref().is_some_and(|rows|rows.unavailable.is_none()),"status":rows.as_ref().and_then(|rows|rows.unavailable)}));
   if let Some(rows)=rows{
    for row in rows.items{if let Some(event)=timetable::visible(&row,&context){if seen.insert((context.clone(),event["id"].as_u64().unwrap())){visible_events.push(event);}}}
   }
  }
 }
 let mut files=Vec::new();
 let mut course_coverage=Vec::new();
 for course in &included {
  let id=course["id"].as_u64().unwrap();
  let (events_complete,event_refs)=&course_calendar[&id];
  let result=optional_scope(extension_budget,Duration::from_secs(5),&check,course_files_at(&c,ORIGIN,id,&assignment_refs[&id],event_refs,&check)).await?;
  let (data,mut coverage)=result.unwrap_or_else(||(Vec::new(),json!({"course_id":id,"assignments":true,"files":false,"filesStatus":null,"unavailableFileIds":[]})));
  coverage["events"]=json!(events_complete);
  coverage["files"]=json!(*events_complete && coverage["files"]==true);
  files.extend(data);
  course_coverage.push(coverage);
 }
 let unknown=included.iter().filter(|v|timetable::period(v,now)=="unknown").cloned().collect::<Vec<_>>();
 check()?;
 Ok(json!({"complete":true,"source":b.source,"account_id":b.account_id,"epoch":b.epoch,"courses":included,"activeCourseIds":active_ids,"unavailableCourses":unavailable_courses,"unknownCourses":unknown,"courseCoverage":course_coverage,"eventCoverage":event_coverage,"requestedWindow":{"start":s.to_string(),"end":e.to_string()},"assignments":assignments,"events":events,"visibleEvents":visible_events,"calendarCoverage":calendar_coverage,"plannerItems":planner_items,"plannerCoverage":{"complete":planner_complete,"status":planner_status},"files":files,"academicTimetable":false,"collectedAt":chrono::Utc::now().to_rfc3339()}))
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn opening_official_page_does_not_invalidate_sync() {
        let (_, before)=generation("synthetic-portal", &Request::Status).unwrap();
        let (_, after)=generation("synthetic-portal", &Request::OpenOfficial{service:"elearning".into(),course_id:None,assignment_id:None}).unwrap();
        assert_eq!(before,after);
    }
    #[test]
    fn roster_requires_every_course_to_have_an_id() {
        assert_eq!(complete_roster_ids(&[]),Some(vec![]));
        assert_eq!(complete_roster_ids(&[json!({"id":7}),json!({"id":8})]),Some(vec![7,8]));
        assert_eq!(complete_roster_ids(&[json!({"id":7}),json!({"name":"unknown"})]),None);
    }

    #[tokio::test]
    async fn transient_second_page_retries_only_that_page() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v1/courses?page=1",listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for (page,status,link,body) in [
                (1,"200 OK","Link: <?page=2>; rel=next\r\n","[1]"),
                (2,"503 Service Unavailable","","{}"),
                (2,"200 OK","","[2]"),
            ] {
                let (mut stream,_) = listener.accept().await.unwrap();
                let mut buffer = [0;4096];
                let n = stream.read(&mut buffer).await.unwrap();
                assert!(String::from_utf8_lossy(&buffer[..n]).starts_with(&format!("GET /api/v1/courses?page={page} ")));
                stream.write_all(format!("HTTP/1.1 {status}\r\n{link}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let credential = Credential { cookie:"fixture=x".into(), csrf:String::new(), canvas_id:1 };
        let page = pages_at(&credential,url,&||Ok(()),false).await.unwrap();
        server.await.unwrap();
        assert_eq!(page.items,vec![json!(1),json!(2)]);
        assert_eq!(page.unavailable,None);
    }
    #[tokio::test] async fn closed_files_directory_keeps_authorized_assignment_attachment(){
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let origin=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move{
            for (path,status,body) in [
                ("/api/v1/courses/7/files?per_page=50&page=1","403 Forbidden","{}"),
                ("/api/v1/courses/7/files/12","503 Service Unavailable","{}"),
                ("/api/v1/courses/7/files/12","200 OK",r#"{"id":12,"display_name":"Synthetic.pdf","size":20}"#),
                ("/api/v1/courses/7/files/13","404 Not Found","{}"),
                ("/api/v1/courses/7/files?per_page=50&page=1","401 Unauthorized","{}")]{
                let (mut socket,_)=listener.accept().await.unwrap();let mut buffer=[0;4096];let len=socket.read(&mut buffer).await.unwrap();let request=String::from_utf8_lossy(&buffer[..len]);assert!(request.starts_with(&format!("GET {path} HTTP/1.1")));
                socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let credential=Credential{cookie:"synthetic=x".into(),csrf:"synthetic-csrf".into(),canvas_id:1};let references=HashMap::from([(12,vec![20]),(13,vec![20])]);
        let (files,coverage)=course_files_at(&credential,&origin,7,&references,&HashMap::new(),&||Ok(())).await.unwrap();
        assert_eq!(files.len(),1);assert_eq!(files[0]["assignment_id"],20);assert_eq!(files[0]["id"],12);assert_eq!(coverage["files"],false);assert_eq!(coverage["filesStatus"],403);assert_eq!(coverage["unavailableFileIds"],json!([13]));assert_eq!(coverage["assignments"],true);
        assert!(course_files_at(&credential,&origin,7,&references,&HashMap::new(),&||Ok(())).await.is_err());server.await.unwrap();
    }
    #[test] fn cancellation_belongs_only_to_pending_attempt(){
        let owner=format!("synthetic-attempt-{}",uuid::Uuid::new_v4());let a=uuid::Uuid::new_v4().to_string();let b=uuid::Uuid::new_v4().to_string();
        let (counter,first)=generation(&owner,&Request::LoginSchool{school_id:"fudan".into(),attempt_id:Some(a.clone())}).unwrap();
        generation(&owner,&Request::LoginSchool{school_id:"fudan".into(),attempt_id:Some(b.clone())}).unwrap();
        {let _guard=VAULT_WRITE.lock().unwrap();assert!(!cancel_attempt(&owner,&a).unwrap());assert!(cancel_attempt(&owner,&b).unwrap());assert!(!cancel_attempt(&owner,&b).unwrap());}
        assert!(counter.load(Ordering::SeqCst)>first);
        generation(&owner,&Request::LoginSchool{school_id:"fudan".into(),attempt_id:Some(a.clone())}).unwrap();generation(&owner,&Request::Login).unwrap();
        {let _guard=VAULT_WRITE.lock().unwrap();assert!(!cancel_attempt(&owner,&a).unwrap());}
        generation(&owner,&Request::LoginSchool{school_id:"fudan".into(),attempt_id:Some(a.clone())}).unwrap();
        {let _guard=VAULT_WRITE.lock().unwrap();LOGIN_ATTEMPTS.get().unwrap().lock().unwrap().remove(&owner);assert!(!cancel_attempt(&owner,&a).unwrap());}
    }
    #[test] fn pagination_uses_server_links_without_cross_origin(){
        let url="https://elearning.fudan.edu.cn/api/v1/courses?page=1";
        assert_eq!(next_page("",url).unwrap(),None);
        assert_eq!(next_page("</api/v1/courses?page=2>; rel=\"next\"",url).unwrap().unwrap(),"https://elearning.fudan.edu.cn/api/v1/courses?page=2");
        assert!(next_page("<https://evil.example/api/v1/courses?page=2>; rel=\"next\"",url).is_err());
        assert!(next_page("</api/v1/users>; rel=\"next\"",url).is_err());
    }
    #[test] fn legacy_credential_remains_readable(){let c:Credential=serde_json::from_str(r#"{"cookie":"synthetic=x","csrf":"synthetic-csrf","canvas_id":10}"#).unwrap();assert_eq!(c.canvas_id,10);}
    #[test] fn login_origins_are_exact(){
        for s in ["https://elearning.fudan.edu.cn/login","https://id.fudan.edu.cn/idp/authCenter/authenticate"]{assert!(login_url(&s.parse().unwrap()));}
        for s in ["http://id.fudan.edu.cn/","https://id.fudan.edu.cn.evil.example/","https://id.fudan.edu.cn:8443/","https://user@id.fudan.edu.cn/"]{assert!(!login_url(&s.parse().unwrap()));}
    }
    #[test] fn requests_cannot_choose_transport_or_identity(){
        assert!(serde_json::from_value::<Request>(json!({"kind":"courses","page":1,"url":"https://example.com"})).is_err());
        assert!(serde_json::from_value::<Request>(json!({"kind":"submit","ticket":"x","userId":"other"})).is_err());
        assert!(page(0).is_err());assert!(number(0).is_err());
    }
    #[test] fn upload_never_forwards_cookies_off_origin(){
        assert!(upload_url("https://elearning.fudan.edu.cn/files/upload").is_ok());
        assert!(upload_url("https://example.com/upload").is_err());
        assert!(upload_url("https://elearning.fudan.edu.cn:8443/upload").is_err());
        assert_eq!(csrf_decode("a%2Bb%3D"),"a+b=");
    }
    #[test] fn reconnect_disconnect_invalidate_pending_and_are_account_scoped(){
        let (a,old)=generation("synthetic-a",&Request::Status).unwrap();
        let (b,before)=generation("synthetic-b",&Request::Status).unwrap();
        generation("synthetic-a",&Request::Disconnect).unwrap();
        assert_ne!(a.load(Ordering::SeqCst),old);assert_eq!(b.load(Ordering::SeqCst),before);
        let (_,next)=generation("synthetic-a",&Request::Status).unwrap();
        generation("synthetic-a",&Request::FinishLogin).unwrap();
        assert_ne!(a.load(Ordering::SeqCst),next);
    }
    #[test] fn submission_confirmation_is_bound_expiring_and_single_use(){
        let mut items=HashMap::new();
        items.insert("ticket".into(),Draft{owner:"a".into(),binding:"session-1".into(),canvas_id:10,course:1,assignment:2,body:json!({}),created:Instant::now()});
        assert!(consume(&mut items,"ticket","b","session-1",10).is_err());
        assert!(consume(&mut items,"ticket","a","session-2",10).is_err());
        assert!(consume(&mut items,"ticket","a","session-1",20).is_err());
        let mut draft=consume(&mut items,"ticket","a","session-1",10).unwrap();
        assert!(consume(&mut items,"ticket","a","session-1",10).is_err());
        draft.created=Instant::now()-Duration::from_secs(301);items.insert("expired".into(),draft);
        assert!(consume(&mut items,"expired","a","session-1",10).is_err());
    }
    #[tokio::test] async fn synthetic_canvas_http_contract(){
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move{
            for (method,path,status,body) in [
                ("GET","/courses","200 OK","[{\"id\":10,\"name\":\"Synthetic\"}]"),
                ("POST","/submissions","200 OK","{\"workflow_state\":\"submitted\",\"attempt\":1}"),
                ("GET","/denied","403 Forbidden","{\"secret\":\"never echo response\"}")
            ]{
                let (mut stream,_)=listener.accept().await.unwrap();let mut buf=vec![0;16384];let n=stream.read(&mut buf).await.unwrap();let request=String::from_utf8_lossy(&buf[..n]);
                assert!(request.starts_with(&format!("{method} {path} HTTP/1.1")));assert!(request.to_ascii_lowercase().contains("cookie: synthetic=session"));
                if method=="POST"{assert!(request.to_ascii_lowercase().contains("x-csrf-token: synthetic-csrf"));}
                stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let c=Credential{cookie:"synthetic=session".into(),csrf:"synthetic-csrf".into(),canvas_id:10};
        assert_eq!(api_at(&c,Method::GET,&format!("{origin}/courses"),None).await.unwrap()[0]["id"],10);
        assert_eq!(api_at(&c,Method::POST,&format!("{origin}/submissions"),Some(json!({"submission":{"submission_type":"online_text_entry","body":"Synthetic"}}))).await.unwrap()["attempt"],1);
        let err=api_at(&c,Method::GET,&format!("{origin}/denied"),None).await.unwrap_err();assert!(!err.contains("secret"));assert!(!err.contains("synthetic"));server.await.unwrap();
    }
}
