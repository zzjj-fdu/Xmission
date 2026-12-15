//! Local ICS confirmed snapshot import. Independent UID map; no campus network.
use serde::Deserialize;
use sqlx::SqlitePool;
use tauri::{State,Emitter};
#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct IcsItem{uid:String,title:String,start:String,end:Option<String>,all_day:bool,kind:String}
#[tauri::command]
pub async fn import_local_ics(app:tauri::AppHandle,window:tauri::WebviewWindow,pool:State<'_,SqlitePool>,source:String,items:Vec<IcsItem>)->Result<serde_json::Value,String>{
 if crate::product::OFFICE||window.label()!="main"{return Err("请从原版主窗口导入".into())}
 let result=import_confirmed(pool.inner(),source,items).await?;let _=app.emit("tasks-changed",());Ok(result)
}
async fn import_confirmed(pool:&SqlitePool,source:String,items:Vec<IcsItem>)->Result<serde_json::Value,String>{
 if source.trim().is_empty()||source.len()>200||items.len()>1000{return Err("导入范围无效".into())}
 let mut tx=crate::gamification::begin_write(&pool).await?;
 sqlx::query("CREATE TABLE IF NOT EXISTS local_ics_uid_map(source_hash TEXT NOT NULL,uid_hash TEXT NOT NULL,task_id TEXT NOT NULL,PRIMARY KEY(source_hash,uid_hash))").execute(&mut *tx).await.map_err(|e|e.to_string())?;
 let source_hash=source.clone();let(mut created,mut skipped)=(0,0);
 for item in items{
 if item.uid.is_empty()||item.uid.len()>2048||item.title.trim().is_empty()||item.title.len()>1200||!matches!(item.kind.as_str(),"event"|"deadline"|"all-day"){return Err("日历项目无效".into())}
 let start=if item.all_day{chrono::NaiveDate::parse_from_str(&item.start,"%Y-%m-%d").map_err(|_|"全天日期无效")?;if item.kind=="event"{return Err("全天记录不能直接作有时间事件".into())}item.start.clone()}else{let d=chrono::DateTime::parse_from_rfc3339(&item.start).map_err(|_|"时间无效")?;d.to_rfc3339()};
 let estimated=match item.end.as_ref(){Some(end) if !item.all_day=>{let a=chrono::DateTime::parse_from_rfc3339(&item.start).map_err(|_|"时间无效")?;let b=chrono::DateTime::parse_from_rfc3339(end).map_err(|_|"结束时间无效")?;let n=(b-a).num_minutes();if n<=0||n>10080{return Err("时长无效".into())}Some(n)},_=>None};
 let uid_hash=item.uid.clone();
 if sqlx::query("SELECT task_id FROM local_ics_uid_map WHERE source_hash=? AND uid_hash=?").bind(&source_hash).bind(&uid_hash).fetch_optional(&mut *tx).await.map_err(|e|e.to_string())?.is_some(){skipped+=1;continue;}
 let input:crate::models::CreateTaskInput=serde_json::from_value(serde_json::json!({"title":item.title,"form":"side_quest","deadline":start,"timeKind":if item.kind=="deadline"{"deadline"}else{"event"},"estimatedMin":estimated,"notes":"本人确认的本地ICS快照；非正式课表，不提供提交能力"})).map_err(|e|e.to_string())?;
 let task=crate::task_engine::create_task_tx(&mut tx,input).await?;
 sqlx::query("INSERT INTO local_ics_uid_map(source_hash,uid_hash,task_id) VALUES(?,?,?)").bind(&source_hash).bind(&uid_hash).bind(&task.id).execute(&mut *tx).await.map_err(|e|e.to_string())?;created+=1;
 }
 tx.commit().await.map_err(|e|e.to_string())?;Ok(serde_json::json!({"created":created,"skipped":skipped}))
}


#[cfg(test)]
mod tests{
 use super::*;
 #[tokio::test]
 async fn confirmed_import_is_atomic_deduplicated_and_does_not_resurrect(){
 let pool=sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();sqlx::migrate!().run(&pool).await.unwrap();
 let rows=||serde_json::from_value::<Vec<IcsItem>>(serde_json::json!([{"uid":"synthetic-one","title":"Synthetic deadline","start":"2026-12-01","end":null,"allDay":true,"kind":"deadline"}])).unwrap();
 assert_eq!(import_confirmed(&pool,"synthetic-school".into(),rows()).await.unwrap()["created"],1);
 assert_eq!(import_confirmed(&pool,"synthetic-school".into(),rows()).await.unwrap()["skipped"],1);
 let kind:String=sqlx::query_scalar("SELECT form FROM tasks LIMIT 1").fetch_one(&pool).await.unwrap();assert_eq!(kind,"side_quest");
 sqlx::query("UPDATE tasks SET title='User edited'").execute(&pool).await.unwrap();import_confirmed(&pool,"synthetic-school".into(),rows()).await.unwrap();let title:String=sqlx::query_scalar("SELECT title FROM tasks LIMIT 1").fetch_one(&pool).await.unwrap();assert_eq!(title,"User edited");
 sqlx::query("DELETE FROM tasks").execute(&pool).await.unwrap();assert_eq!(import_confirmed(&pool,"synthetic-school".into(),rows()).await.unwrap()["skipped"],1);
 }
}

