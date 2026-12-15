//! Original pet drop boundary. School IPC still executes only in the main WebView.
use std::{collections::HashMap,path::PathBuf,sync::{Mutex,OnceLock},time::Duration};
use tauri::{Manager,Emitter};
use serde_json::{Value,json};
use base64::Engine;
use crate::diagnostics::{ErrorCode, Module, Span, Step, Window};
#[path="pet_coursework_spool.rs"]mod spool;
#[path="pet_coursework_tickets.rs"]mod tickets;
#[path="pet_coursework_receipts.rs"]mod receipts;
#[allow(dead_code)]
fn check_ipc_futures(window:tauri::WebviewWindow,pool:tauri::State<'_,sqlx::SqlitePool>){fn send<T:Send>(_:T){}send(pet_coursework_request(window.clone(),pool.clone(),"info".into(),None,None,None,None,None));send(pet_show_campus_notice(window,pool,"check".into(),"check".into(),vec![],None));}
fn journal(app:&tauri::AppHandle)->Result<PathBuf,String>{Ok(crate::product::data_override().map(Ok).unwrap_or_else(||app.path().app_data_dir().map_err(|e|e.to_string()))?.join("pet-coursework-pending.json"))}
struct DropFile { id:String, name:String, material:Option<spool::DraftFile>,size:u64,note:String,state:String,course:Option<u64>,assignment:Option<u64>,receipt:Option<Value>,binding:crate::original_fudan::CanvasBinding }
struct Ingress {id:String,window:String,name:String,writer:spool::DraftWriter,binding:crate::original_fudan::CanvasBinding,touched:std::time::Instant}
static INGRESS:Mutex<Option<Ingress>>=Mutex::new(None);
static FILE:OnceLock<Mutex<Option<DropFile>>>=OnceLock::new();
struct Pending {tx:tokio::sync::oneshot::Sender<Result<Value,String>>,ticket:tickets::RequestTicket<Value>,binding:crate::original_fudan::CanvasBinding,draft_id:String,writing:bool}
static RPC:OnceLock<Mutex<HashMap<String,Pending>>>=OnceLock::new();
fn file()-> &'static Mutex<Option<DropFile>> {FILE.get_or_init(Default::default)}
fn feedback(app:&tauri::AppHandle,state:&str,name:&str){if state=="held"{crate::companion_desktop::release_drag(app);}let _=app.emit_to("companion","pet-coursework-feedback",json!({"state":state,"name":name}));}
pub fn window_event(window:&tauri::Window,event:&tauri::WindowEvent){
 if crate::product::OFFICE||window.label()!="companion"{return}
 if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop{paths,..})=event{
  #[cfg(debug_assertions)]
  if std::env::var("XMISSION_PET_DROP_QA_TRACE").as_deref()==Ok("1"){
   if let Some(root)=crate::product::data_override(){let trace=json!({"event":"os-drop","window":"companion","fileCount":paths.len(),"utc":chrono::Utc::now().to_rfc3339()});let _=std::fs::write(root.join("pet-drop-native-trace.json"),trace.to_string());}
  }
  let app=window.app_handle().clone();
  let paths=paths.clone();
  tauri::async_runtime::spawn_blocking(move || {
   let span=Span::begin(Window::Pet, Module::Pet, Step::FileDrop);
   if let Err(error)=span.measure(dropped(&app,&paths), ErrorCode::OperationFailed) {
    let _=crate::companion_window::show_notice(&app,crate::companion::PetNotice{
     items:vec![],created_at:chrono::Utc::now().timestamp_millis(),message:Some(error),
     title:Some("交给小狐狸".into()),tab:None,reply:None,
    });
   }
  });
 }
}
fn callers(w:&tauri::WebviewWindow)->Result<(),String>{if crate::product::OFFICE||w.label()!="companion-coursework"{Err("仅原版伙伴交件窗口可操作".into())}else{Ok(())}}
pub fn dropped(app:&tauri::AppHandle,paths:&[PathBuf])->Result<(),String>{
 if paths.len()!=1{return Err("一次请交给我一个文件；多个材料请先压缩".into())}
 let path=paths[0].canonicalize().map_err(|_|"文件已移动或无法读取")?;
 let name=path.file_name().and_then(|n|n.to_str()).ok_or("文件名不可用")?.to_owned();
 validate_name(&name)?;
 let binding=current_binding(app)?;
 use std::io::Read;
 let mut source=std::fs::File::open(path).map_err(|_|"无法读取所拖入的文件")?;
 let meta=source.metadata().map_err(|_|"无法读取文件信息")?;
 if !meta.is_file(){return Err("请选择单个文件或压缩包".into())}
 let mut writer=draft_writer(app,meta.len())?;
 let mut chunk=vec![0;spool::CHUNK_BYTES];let mut offset=0;
 loop{let read=source.read(&mut chunk).map_err(|_|"读取所拖入的文件失败")?;if read==0{break}writer.append(offset,&chunk[..read]).map_err(draft_error)?;offset+=read as u64;}
 hold_file(app,name,writer.finish().map_err(draft_error)?,binding)
}

fn validate_name(name:&str)->Result<(),String>{
 if name.trim().is_empty() || name == "." || name == ".." || name.len() > 1024 ||
    name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '"')) {
  return Err("文件名不可用".into());
 }
 Ok(())
}
fn checked_note(note:Option<String>)->Result<String,String>{
 let note=note.unwrap_or_default();
 if note.chars().count()>2000||note.contains('\0'){return Err("备注限 2000 字，不能包含空字符".into())}
 Ok(note)
}
fn current_binding(app:&tauri::AppHandle)->Result<crate::original_fudan::CanvasBinding,String>{crate::original_fudan::canvas_binding(app)?.ok_or_else(||"请先在设置中连接学校，再把文件交给我".into())}
fn draft_error(error:std::io::Error)->String{format!("无法保存本地草稿：{error}")}
fn draft_writer(app:&tauri::AppHandle,size:u64)->Result<spool::DraftWriter,String>{
 let path=journal(app)?.with_file_name(format!("pet-coursework-{}.part",uuid::Uuid::new_v4()));
 spool::DraftWriter::new(&path,size).map_err(draft_error)
}
fn hold_file(app:&tauri::AppHandle,name:String,material:spool::DraftFile,binding:crate::original_fudan::CanvasBinding)->Result<(),String>{
 crate::original_fudan::canvas_binding_current(&binding)?;
 let mut guard=file().lock().map_err(|_|"交件状态不可用")?;
 if guard.as_ref().is_some_and(|f|f.state=="sending"){return Err("上一份交件仍待回执，请先确认结果".into())}
 let pending=journal(app)?;let old=if pending.exists(){Some(serde_json::from_slice::<Value>(&std::fs::read(pending).map_err(|_|"待确认记录无法读取")?).map_err(|_|"待确认记录损坏，请先核对官方回执")?)}else{None};
 if old.as_ref().is_some_and(|v|v["fingerprint"].as_str()!=Some(material.digest.as_str())){return Err("另一份文件的交件结果未确认，请先拖入原文件核对回执".into())}
 if old.as_ref().is_some_and(|v|v["source"]!=binding.source||v["accountId"]!=binding.account_id){return Err("待确认交件属于其他学校账号，请切回原账号核对".into())}
 *guard=Some(DropFile{id:uuid::Uuid::new_v4().to_string(),name,size:material.size,material:Some(material),note:String::new(),state:if old.is_some(){"unknown"}else{"preview"}.into(),course:old.as_ref().and_then(|v|v["course"].as_u64()),assignment:old.as_ref().and_then(|v|v["assignment"].as_u64()),receipt:None,binding});drop(guard);
 {let g=file().lock().map_err(|_|"交件状态不可用")?;if let Some(f)=g.as_ref(){feedback(app,"held",&f.name)}}
 open_window(app,true)
}

pub(crate) fn open_window(app:&tauri::AppHandle,reset:bool)->Result<(),String>{
 if crate::product::OFFICE{return Err("仅原版支持狐狸交件".into())}
 let window=if let Some(window)=app.get_webview_window("companion-coursework"){window}else{
  let window=tauri::WebviewWindowBuilder::new(app,"companion-coursework",tauri::WebviewUrl::App("pet.html?coursework=1".into()))
   .title("小狐狸交件").inner_size(440.,520.).min_inner_size(340.,365.).center().always_on_top(true).build().map_err(|e|e.to_string())?;
  let handle=window.clone();window.on_window_event(move |event|{if let tauri::WindowEvent::CloseRequested{api,..}=event{api.prevent_close();let _=handle.emit("pet-coursework-hidden",());let _=handle.hide();}});
  window
 };
 if reset{let _=window.emit("pet-coursework-reset",());}
 window.show().and_then(|_|window.unminimize()).and_then(|_|window.set_focus()).map_err(|e|e.to_string())
}

#[tauri::command]
pub async fn pet_receive_coursework(window: tauri::WebviewWindow, request: tauri::ipc::Request<'_>) -> Result<Value, String> {
 if crate::product::OFFICE || !(window.label()=="companion-coursework" || cfg!(windows)&&window.label()=="companion") {
  return Err("请把文件拖到原版桌面小狐狸身上".into());
 }
 let operation=match parse_ingress(&request){Ok(action)=>action,Err(error)=>{show_drop_error(&window,&error);return Err(error)}};
 let app=window.app_handle().clone();let label=window.label().to_owned();
 let reported=matches!(&operation,IngressAction::Begin{..}|IngressAction::Finish{..});
 let show_error=!matches!(&operation,IngressAction::Abort{..});
 let span=reported.then(||Span::begin(Window::Pet,Module::Pet,Step::FileDrop));
 let result=tauri::async_runtime::spawn_blocking(move||receive_chunk(&app,&label,operation)).await.map_err(|_|"本地文件处理已中断")?;
 if show_error{if let Err(error)=&result{show_drop_error(&window,error)}}
 if let Some(span)=span{span.finish(result.as_ref().err().map(|_|ErrorCode::OperationFailed));}
 result
}

fn parse_ingress(request:&tauri::ipc::Request<'_>)->Result<IngressAction,String>{
 let header=|key|request.headers().get(key).and_then(|v|v.to_str().ok());
 let phase=header("x-xmission-transfer-phase").unwrap_or("");
 let bytes=match request.body(){tauri::ipc::InvokeBody::Raw(bytes) if bytes.len()<=spool::CHUNK_BYTES=>bytes.clone(),_=>return Err("文件分块无效".into())};
 Ok(match phase{
  "begin" if bytes.is_empty()=>{
   let size=header("x-xmission-size").and_then(|s|s.parse::<u64>().ok()).filter(|s|*s>0).ok_or("请选择非空文件")?;
   let name=header("x-xmission-filename").filter(|s|s.len()<=1368).and_then(|s|base64::engine::general_purpose::STANDARD.decode(s).ok()).and_then(|v|String::from_utf8(v).ok()).ok_or("文件名不可用")?;
   validate_name(&name)?;IngressAction::Begin{name,size}
  }
  "append"|"finish"|"abort"=>{
   let id=header("x-xmission-transfer-id").filter(|id|id.len()==36).ok_or("文件传输已失效")?.to_owned();
   match phase{
    "append"=>IngressAction::Append{id,offset:header("x-xmission-offset").and_then(|s|s.parse().ok()).ok_or("文件分块位置无效")?,bytes},
    "finish" if bytes.is_empty()=>IngressAction::Finish{id},
    "abort" if bytes.is_empty()=>IngressAction::Abort{id},
    _=>return Err("文件分块操作无效".into()),
   }
  }
  _=>return Err("请选择一个文件；多个材料请先压缩".into()),
 })
}

fn show_drop_error(window:&tauri::WebviewWindow,error:&str){
 if window.label()=="companion" {
  let _=crate::companion_window::show_notice(window.app_handle(),crate::companion::PetNotice{
   items: vec![], created_at: chrono::Utc::now().timestamp_millis(), message: Some(error.to_owned()),
   title: Some("交给小狐狸".into()), tab: None, reply: None,
  });
 }
}

enum IngressAction{Begin{name:String,size:u64},Append{id:String,offset:u64,bytes:Vec<u8>},Finish{id:String},Abort{id:String}}
fn receive_chunk(app:&tauri::AppHandle,label:&str,action:IngressAction)->Result<Value,String>{
 let mut pending=INGRESS.lock().map_err(|_|"文件传输暂不可用")?;
 if pending.as_ref().is_some_and(|p|p.touched.elapsed()>Duration::from_secs(180)){*pending=None;}
 if let IngressAction::Begin{name,size}=action{
  if pending.is_some(){return Err("正在接收另一份文件，请稍候".into())}
  if file().lock().map_err(|_|"交件状态不可用")?.as_ref().is_some_and(|f|f.state=="sending"){return Err("上一份作业正在提交，请等回执".into())}
  let binding=current_binding(app)?;let writer=draft_writer(app,size)?;let id=uuid::Uuid::new_v4().to_string();
  *pending=Some(Ingress{id:id.clone(),window:label.to_owned(),name,writer,binding,touched:std::time::Instant::now()});
  return Ok(json!(id));
 }
 let id=match &action{IngressAction::Append{id,..}|IngressAction::Finish{id}|IngressAction::Abort{id}=>id,IngressAction::Begin{..}=>unreachable!()};
 let transfer=pending.as_mut().filter(|p|p.window==label&&p.id==*id).ok_or("文件传输已失效")?;
 match action{
  IngressAction::Append{offset,bytes,..}=>{transfer.writer.append(offset,&bytes).map_err(draft_error)?;transfer.touched=std::time::Instant::now();}
  IngressAction::Abort{..}=>{*pending=None;}
  IngressAction::Finish{..}=>{let transfer=pending.take().unwrap();drop(pending);hold_file(app,transfer.name,transfer.writer.finish().map_err(draft_error)?,transfer.binding)?;}
  IngressAction::Begin{..}=>unreachable!(),
 }
 Ok(Value::Null)
}
static NOTICE_PATHS:OnceLock<Mutex<HashMap<String,Vec<PathBuf>>>>=OnceLock::new();
#[tauri::command]
pub async fn pet_show_campus_notice(window:tauri::WebviewWindow,pool:tauri::State<'_,sqlx::SqlitePool>,id:String,title:String,paths:Vec<String>,task_id:Option<String>)->Result<bool,String>{
 if window.label()!="main"||crate::product::OFFICE||id.len()>240||title.chars().count()>400||paths.len()>20{return Err("校园提醒无效".into())}
 let p=crate::companion::preferences_db(pool.inner()).await?;
 let now=chrono::Local::now();
 if !p.enabled||!p.reminders||crate::companion::quiet_at(&p,&now)||crate::onboarding::scene_active(window.app_handle()){return Ok(false)}
 if window.app_handle().get_webview_window("companion-notice").is_some_and(|w|w.is_visible().unwrap_or(false)){return Ok(false)}
 if !p.important_during_focus&&sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM pomodoro_sessions WHERE state IN ('running','paused'))").fetch_one(pool.inner()).await.map_err(|e|e.to_string())?{return Ok(false)}
 let root=window.app_handle().path().desktop_dir().map_err(|e|e.to_string())?.join("小狐狸");
 let mut safe=Vec::new();for path in paths{let path=PathBuf::from(path).canonicalize().map_err(|_|"附件尚未下载完成")?;let root=root.canonicalize().map_err(|_|"附件目录尚未创建")?;if !path.starts_with(root){return Err("附件不在小狐狸下载目录".into())}safe.push(path)}
 let tab=if safe.is_empty(){task_id.map(|id|format!("preparation:{id}")).unwrap_or("tasks".into())}else{format!("campus-file:{id}")};
 let mut refs=NOTICE_PATHS.get_or_init(Default::default).lock().map_err(|_|"提醒状态不可用")?;if refs.len()>=128{refs.clear()}refs.insert(id.clone(),safe);drop(refs);
 crate::companion_window::show_notice(window.app_handle(),crate::companion::PetNotice{items:vec![],created_at:now.timestamp_millis(),message:Some(title),title:Some("校园新消息".into()),tab:Some(tab),reply:None})?;Ok(true)
}
#[tauri::command]
pub fn pet_open_campus_notice(window:tauri::WebviewWindow,id:String)->Result<(),String>{
 if !matches!(window.label(),"main"|"companion-notice")||crate::product::OFFICE{return Err("仅校园提醒可打开附件".into())}
 let refs=NOTICE_PATHS.get_or_init(Default::default).lock().map_err(|_|"提醒状态不可用")?;
 let paths=refs.get(&id).ok_or("提醒已过期，请从校园事务查看")?;
 if paths.is_empty(){return Err("这条提醒没有已下载的附件，请从校园事务查看".into())}
 let root=window.app_handle().path().desktop_dir().map_err(|e|e.to_string())?.join("小狐狸").canonicalize().map_err(|_|"附件目录不存在")?;
 let mut targets=std::collections::BTreeSet::new();
 for path in paths{let path=path.canonicalize().map_err(|_|"附件已移动或删除")?;if !path.starts_with(&root){return Err("附件已移出小狐狸目录".into())}
  let target=if paths.len()>1||!path.is_dir()&&!matches!(path.extension().and_then(|s|s.to_str()).unwrap_or("").to_ascii_lowercase().as_str(),"pdf"|"zip"|"docx"|"doc"|"pptx"|"ppt"|"xlsx"|"xls"|"txt"|"png"|"jpg"|"jpeg"){path.parent().ok_or("附件目录无效")?.to_path_buf()}else{path};targets.insert(target);
 }
 for target in targets{
  #[cfg(windows)]std::process::Command::new("explorer.exe").arg(target).spawn().map_err(|e|e.to_string())?;
  #[cfg(target_os="macos")]std::process::Command::new("open").arg(target).spawn().map_err(|e|e.to_string())?;
 }
 Ok(())
}
async fn school(app:&tauri::AppHandle,request:Value)->Result<Value,String>{
 let (binding,draft_id)={let g=file().lock().map_err(|_|"交件状态不可用")?;let f=g.as_ref().ok_or("请先拖入文件")?;(f.binding.clone(),f.id.clone())};crate::original_fudan::canvas_binding_current(&binding)?;
 let id=uuid::Uuid::new_v4().to_string();let(tx,rx)=tokio::sync::oneshot::channel();
 let writing=request["kind"]=="submit";
 RPC.get_or_init(Default::default).lock().map_err(|_|"主窗口暂不可用")?.insert(id.clone(),Pending{tx,ticket:tickets::RequestTicket::new(request),binding:binding.clone(),draft_id,writing});
 if app.emit_to("main","pet-coursework-rpc",json!({"id":id})).is_err(){RPC.get().unwrap().lock().unwrap().remove(&id);return Err("主窗口未就绪".into())}
 let result=tokio::time::timeout(Duration::from_secs(95),rx).await;
 RPC.get().unwrap().lock().map_err(|_|"交件状态不可用")?.remove(&id);
 crate::original_fudan::canvas_binding_current(&binding)?;
 result.map_err(|_|"等待校方超时，请先查回执，勿重复提交".to_string())?.map_err(|_|"主窗口连接中断".to_string())?
}
#[tauri::command]
pub fn pet_coursework_take(window:tauri::WebviewWindow,id:String)->Result<Value,String>{
 if window.label()!="main"||crate::product::OFFICE{return Err("仅原版主窗口可领取交件请求".into())}
 let mut rpc=RPC.get_or_init(Default::default).lock().map_err(|_|"交件状态不可用")?;
 let queued=rpc.get_mut(&id).ok_or("没有这次交件请求")?;
 crate::original_fudan::canvas_binding_current(&queued.binding)?;
 {let g=file().lock().map_err(|_|"交件状态不可用")?;let f=g.as_ref().ok_or("文件已取消")?;if f.id!=queued.draft_id||queued.writing&&f.state!="sending"{return Err("文件或本人确认已变化".into())}}
 queued.ticket.take(window.label(),crate::product::OFFICE,std::time::Instant::now())
}
#[tauri::command]
pub fn pet_coursework_reply(window:tauri::WebviewWindow,id:String,result:Option<Value>,error:Option<String>)->Result<(),String>{
 if window.label()!="main"||crate::product::OFFICE{return Err("仅原版主窗口可回应".into())}
 let mut rpc=RPC.get_or_init(Default::default).lock().map_err(|_|"交件状态不可用")?;
 if !rpc.get(&id).is_some_and(|p|p.ticket.claimed()){return Err("请求尚未领取或已经结束".into())}
 if let Some(p)=rpc.remove(&id){let _=p.tx.send(match error{Some(e)=>Err(e),None=>Ok(result.unwrap_or(Value::Null))});}Ok(())
}
#[tauri::command]
pub async fn pet_coursework_request(window:tauri::WebviewWindow,pool:tauri::State<'_,sqlx::SqlitePool>,action:String,course:Option<u64>,assignment:Option<u64>,confirmed:Option<bool>,draft_id:Option<String>,note:Option<String>)->Result<Value,String>{
 let step=match action.as_str(){
  "suggest"=>Some(Step::AssignmentMatch), "cancel"=>Some(Step::CancelSubmission),
  "submit"=>Some(Step::Submit), "receipt"|"resolve"=>Some(Step::Receipt), _=>None,
 };
 let span=step.map(|step|Span::begin(Window::from_label(window.label()),Module::Pet,step));
 let result=execute_coursework(window,pool,action,course,assignment,confirmed,draft_id,note).await;
 if let Some(span)=span {span.finish(result.as_ref().err().map(|_|ErrorCode::OperationFailed));}
 result
}
async fn execute_coursework(window:tauri::WebviewWindow,pool:tauri::State<'_,sqlx::SqlitePool>,action:String,course:Option<u64>,assignment:Option<u64>,confirmed:Option<bool>,draft_id:Option<String>,note:Option<String>)->Result<Value,String>{
 callers(&window)?;let app=window.app_handle();
 if action=="info"{let g=file().lock().map_err(|_|"交件状态不可用")?;return Ok(g.as_ref().map(|f|json!({"id":f.id,"name":f.name,"size":f.size,"note":f.note,"state":f.state,"receipt":f.receipt,"course":f.course,"assignment":f.assignment})).unwrap_or(Value::Null))}
 if action=="saveNote"{
  let note=checked_note(note)?;
  let mut g=file().lock().map_err(|_|"交件状态不可用")?;
  let draft=g.as_mut().filter(|f|draft_id.as_deref()==Some(f.id.as_str())&&f.state=="preview").ok_or("交件草稿已变更")?;
  draft.note=note;return Ok(Value::Null);
 }
 if action=="hide"{window.hide().map_err(|e|e.to_string())?;return Ok(Value::Null)}
 if action=="suggest"||action=="agentSuggest"{
  let (binding,name,active_id)={let g=file().lock().map_err(|_|"交件状态不可用")?;let f=g.as_ref().ok_or("请先选择文件")?;(f.binding.clone(),f.name.clone(),f.id.clone())};crate::original_fudan::canvas_binding_current(&binding)?;
  let key=crate::canvas_sync::Binding{source:binding.source.clone(),account_id:binding.account_id,epoch:binding.epoch}.key();
  let rows:Vec<(String,String,String,String,Option<String>,String)>=sqlx::query_as("SELECT s.course_id,c.name,s.remote_id,s.title,s.deadline,c.period FROM canvas_sync_tasks s JOIN canvas_sync_courses c ON c.binding=s.binding AND c.remote_id=s.course_id LEFT JOIN tasks t ON t.id=s.task_id WHERE s.binding=? AND s.submitted=0 AND (s.task_id IS NULL OR t.status IN ('open','doing','overdue')) AND c.period='current' AND datetime(s.deadline)>datetime(?) ORDER BY datetime(s.deadline),s.title LIMIT 1000").bind(key).bind(chrono::Utc::now().to_rfc3339()).fetch_all(pool.inner()).await.map_err(|e|e.to_string())?;
  crate::original_fudan::canvas_binding_current(&binding)?;
  let candidates=rows.into_iter().filter_map(|(c,course_name,a,title,due_at,period)|Some(json!({"courseId":c.parse::<u64>().ok()?,"courseName":course_name,"assignmentId":a.parse::<u64>().ok()?,"title":title,"dueAt":due_at,"period":period}))).collect::<Vec<_>>();
  if action=="suggest"{return Ok(json!(candidates))}
  if confirmed!=Some(true)||draft_id.as_deref()!=Some(active_id.as_str()){return Err("请确认是否需要模型帮助匹配当前文件".into())}
  if candidates.is_empty(){return Ok(Value::Null)}
  let stem=std::path::Path::new(&name).file_stem().and_then(|s|s.to_str()).unwrap_or("");
  let filename=stem.chars().take(96).collect::<String>();
  let options=candidates.iter().take(8).enumerate().map(|(i,row)|json!({"number":i+1,"course":row["courseName"].as_str().unwrap_or("").chars().take(80).collect::<String>(),"assignment":row["title"].as_str().unwrap_or("").chars().take(100).collect::<String>()})).collect::<Vec<_>>();
  let answer=crate::companion_ai::respond(pool.inner(),"仅按文件名与候选课程作业的文字匹配，text 字段只给一个候选编号；证据不足或不唯一则给 0。禁止推测或使用候选外的信息。",&json!({"filename":filename,"candidates":options}).to_string(),"coursework").await?;
  crate::original_fudan::canvas_binding_current(&binding)?;
  if file().lock().map_err(|_|"交件状态不可用")?.as_ref().is_none_or(|f|f.id!=active_id){return Err("文件已更换".into())}
  let index=answer["text"].as_str().and_then(|text|text.trim().parse::<usize>().ok()).filter(|i|(1..=options.len()).contains(i));
  return Ok(index.map(|i|candidates[i-1].clone()).unwrap_or(Value::Null))
 }
 if action=="cancel"{let mut g=file().lock().map_err(|_|"交件状态不可用")?;if g.as_ref().is_some_and(|f|f.state=="sending"){return Err("校方请求进行中，请等待回执".into())}if g.as_ref().is_some_and(|f|f.state=="unknown"){return Err("提交结果未确认，请先查回执；关闭窗口仍会保留待核对状态".into())}if g.as_ref().is_some_and(|f|draft_id.as_deref()!=Some(f.id.as_str())){return Err("文件已更换，请重新核对".into())}*g=None;feedback(app,"cancelled","");window.hide().map_err(|e|e.to_string())?;return Ok(json!({"cancelled":true}))}
 if action=="courses"{return school(app,json!({"kind":"courses","page":1})).await}
 let c=course.filter(|n|*n>0).ok_or("请选择课程")?;
 if action=="assignments"{return school(app,json!({"kind":"assignments","courseId":c,"page":1})).await}
 let a=assignment.filter(|n|*n>0).ok_or("请选择作业")?;
 if action=="receipt"{
  {let g=file().lock().map_err(|_|"交件状态不可用")?;let f=g.as_ref().ok_or("请先拖入文件")?;if f.state=="sending"{return Err("正在交件，请稍候".into())}if f.course!=Some(c)||f.assignment!=Some(a){return Err("请核对原交件目标".into())}}
  let receipt=school(app,json!({"kind":"receipt","courseId":c,"assignmentId":a})).await?;
  let mut g=file().lock().map_err(|_|"交件状态不可用")?;if let Some(f)=g.as_mut(){f.receipt=Some(receipt.clone());/* Unknown stays locked: an earlier receipt is not proof this attempt succeeded. */}return Ok(receipt)
 }
 if action=="resolve"&&confirmed==Some(true){let mut g=file().lock().map_err(|_|"交件状态不可用")?;let f=g.as_mut().ok_or("请先拖入文件")?;if f.state!="unknown"||f.receipt.is_none(){return Err("请先查询回执并本人核对官方作业".into())}std::fs::remove_file(journal(app)?).map_err(|_|"待确认记录未清除，请稍后重试")?;f.state="resolved".into();f.material=None;feedback(app,"resolved","");return Ok(json!({"resolved":true}))}
 if action!="submit"||confirmed!=Some(true){return Err("请先核对目标和文件，再明确确认提交".into())}
 let note=checked_note(note)?;
 let(name,source,digest,binding)={
  let mut g=file().lock().map_err(|_|"交件状态不可用")?;
  let draft=g.as_mut().ok_or("请先拖入文件")?;
  if draft_id.as_deref()!=Some(draft.id.as_str()){return Err("文件已更换，请重新核对后确认".into())}
  if draft.state!="preview"{return Err("已发起过交件，请先核对回执，不能重复提交".into())}
  let material=draft.material.as_ref().ok_or("草稿文件已释放，请重新选择")?;
  let source=material.open_for_upload().map_err(draft_error)?;let digest=material.digest.clone();
  draft.state="sending".into();draft.course=Some(c);draft.assignment=Some(a);draft.note=note.clone();
  (draft.name.clone(),source,digest,draft.binding.clone())
 };
 let mut submit_started=false;
 let result=async {
  let comment=(!note.trim().is_empty()).then_some(note.as_str());
  let draft=crate::original_fudan::canvas_prepare_file_submission(&binding,c,a,source,&name,comment).await?;
  if draft["comment"].as_str()!=comment{return Err("提交预览中的备注不一致，请重新核对".into())}
  let ticket=draft["ticket"].as_str().ok_or("校方未返回确认票据")?;
  crate::original_fudan::canvas_binding_current(&binding)?;
  let record=json!({"fingerprint":digest,"course":c,"assignment":a,"source":binding.source,"accountId":binding.account_id});
  let pending=journal(app)?;let tmp=pending.with_extension("pending-new");std::fs::write(&tmp,serde_json::to_vec(&record).map_err(|e|e.to_string())?).map_err(|_|"无法保存待确认记录，尚未提交")?;std::fs::rename(tmp,pending).map_err(|_|"无法保存待确认记录，尚未提交")?;
  submit_started=true;
  let receipt=school(app,json!({"kind":"submit","ticket":ticket})).await?;
  if !receipts::submission_received(receipt["workflow_state"].as_str()){return Err("校方未返回明确提交状态，请查询回执，不要重复提交".into())}
  Ok(receipt)
 }.await;
 let mut g=file().lock().map_err(|_|"交件状态不可用")?;if let Some(f)=g.as_mut(){match &result{Ok(r)=>{f.state="submitted".into();f.receipt=Some(r.clone());f.material=None;let _=std::fs::remove_file(journal(app)?);feedback(app,"submitted",&f.name)},Err(_)=>{f.state=if submit_started{"unknown"}else{"preview"}.into();feedback(app,"held",&f.name)}}}result
}
