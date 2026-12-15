//! Cloud sessions stay exclusively in the product-scoped OS credential store.
//! A short manifest commits a generation only after all bounded parts exist.
use serde::{Deserialize,Serialize};
// Stable corruption checksum; confidentiality and access control are provided by the OS keyring.

const FORMAT:&str="fudan-session-vault-v1";
const PART_BYTES:usize=1000; // <=2000 UTF-16 bytes, below Windows' 2560-byte limit.
const MAX_BYTES:usize=96*1024;
const MAX_PARTS:usize=100;
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest{format:String,generation:String,parts:usize,checksum:String,#[serde(default)]revoked:bool}
trait Store{
    fn get(&self,name:&str)->Result<Option<String>,String>;
    fn put(&self,name:&str,value:&str)->Result<(),String>;
    fn delete(&self,name:&str)->Result<(),String>;
}
struct OsStore;
fn storage_error(error:keyring::Error)->String{
    match error{
        keyring::Error::TooLong(..)=>"登录凭据超过系统单项容量，未保存登录状态".into(),
        keyring::Error::NoStorageAccess(_)=>"系统凭据库暂不可访问，请解锁系统凭据存储后重试".into(),
        // Never format provider errors: some variants contain credential bytes.
        _=>"系统凭据存储操作失败；登录状态未确认，请重试".into(),
    }
}
fn entry(name:&str)->Result<keyring::Entry,String>{keyring::Entry::new(crate::product::CREDENTIAL_SERVICE,name).map_err(storage_error)}
impl Store for OsStore{
    fn get(&self,name:&str)->Result<Option<String>,String>{match entry(name)?.get_password(){Ok(v)=>Ok(Some(v)),Err(keyring::Error::NoEntry)=>Ok(None),Err(e)=>Err(storage_error(e))}}
    fn put(&self,name:&str,value:&str)->Result<(),String>{entry(name)?.set_password(value).map_err(storage_error)}
    fn delete(&self,name:&str)->Result<(),String>{match entry(name)?.delete_credential(){Ok(())|Err(keyring::Error::NoEntry)=>Ok(()),Err(e)=>Err(storage_error(e))}}
}
fn digest(text:&str)->String{let mut h=0xcbf29ce484222325u64;for b in text.bytes(){h=(h^u64::from(b)).wrapping_mul(0x100000001b3);}format!("{h:016x}")}
fn part_name(root:&str,m:&Manifest,index:usize)->String{format!("{root}.v2.{}.{index}",m.generation)}
fn manifest(root:&str)->Result<Option<Manifest>,String>{
    let value:serde_json::Value=serde_json::from_str(root).map_err(|_|"本地登录凭据损坏，请重新登录")?;
    if value.get("format").is_none(){return Ok(None);} // Legacy single-entry Session JSON.
    let m:Manifest=serde_json::from_value(value).map_err(|_|"本地登录凭据版本无效，请重新登录")?;
    if m.format!=FORMAT||m.generation.len()!=32||!m.generation.bytes().all(|b|b.is_ascii_hexdigit())||m.parts==0||m.parts>MAX_PARTS||m.checksum.len()!=16||!m.checksum.bytes().all(|b|b.is_ascii_hexdigit()){
        return Err("本地登录凭据版本无效，请重新登录".into());
    }
    Ok(Some(m))
}
fn read(store:&impl Store,root:&str)->Result<Option<String>,String>{
    let Some(value)=store.get(root)? else{return Ok(None)};
    if value.len()>MAX_BYTES{return Err("本地登录凭据大小无效".into());}
    let Some(m)=manifest(&value)? else{return Ok(Some(value))};
    if m.revoked{return Ok(None);}
    let mut text=String::new();
    for i in 0..m.parts{
        let part=store.get(&part_name(root,&m,i))?.ok_or("本地登录凭据不完整，请重新登录")?;
        if part.is_empty()||part.len()>PART_BYTES||text.len()+part.len()>MAX_BYTES{return Err("本地登录凭据大小无效".into());}
        text.push_str(&part);
    }
    if digest(&text)!=m.checksum{return Err("本地登录凭据校验失败，请重新登录".into());}
    Ok(Some(text))
}
fn parts(text:&str)->Vec<String>{
    let mut result=vec![];let mut part=String::new();
    for c in text.chars(){if part.len()+c.len_utf8()>PART_BYTES{result.push(std::mem::take(&mut part));}part.push(c);}
    if !part.is_empty(){result.push(part);}result
}
fn clean(store:&impl Store,root:&str,m:&Manifest)->Result<(),String>{
    let mut failed=false;for i in 0..m.parts{failed|=store.delete(&part_name(root,m,i)).is_err();}
    if failed{Err("已退出账号，但部分旧凭据清理失败，请再次退出重试".into())}else{Ok(())}
}
fn write(store:&impl Store,root:&str,text:&str)->Result<(),String>{
    if text.is_empty()||text.len()>MAX_BYTES{return Err("登录状态大小无效，未保存".into());}
    let old=store.get(root)?;
    let chunks=parts(text);
    let m=Manifest{format:FORMAT.into(),generation:uuid::Uuid::new_v4().simple().to_string(),parts:chunks.len(),checksum:digest(text),revoked:false};
    if m.parts>MAX_PARTS{return Err("登录状态大小无效，未保存".into());}
    for (i,part) in chunks.iter().enumerate(){
        if let Err(e)=store.put(&part_name(root,&m,i),part){let _=clean(store,root,&m);return Err(e);}
    }
    // Verify every fragment before committing. No truncation of Cookie/CSRF.
    for (i,part) in chunks.iter().enumerate(){
        if store.get(&part_name(root,&m,i)).ok().flatten().as_deref()!=Some(part.as_str()){
            let _=clean(store,root,&m);return Err("会话分片校验失败，旧连接未替换".into());
        }
    }
    // A failed write never replaces the previous committed manifest/session.
    let header=serde_json::to_string(&m).map_err(|_|"无法编码登录状态")?;
    if let Err(e)=store.put(root,&header){let _=clean(store,root,&m);return Err(e);}
    if let Some(previous)=old.and_then(|v|manifest(&v).ok().flatten()){let _=clean(store,root,&previous);}
    Ok(())
}
fn remove(store:&impl Store,root:&str)->Result<(),String>{
    let old=store.get(root)?;
    // A tombstone keeps cleanup retryable without allowing the session to load.
    if let Some(mut m)=old.and_then(|v|manifest(&v).ok().flatten()){
        m.revoked=true;
        store.put(root,&serde_json::to_string(&m).map_err(|_|"无法退出本机登录")?)?;
        clean(store,root,&m)?;
    }
    store.delete(root)?;
    Ok(())
}
pub(crate) fn load(root:&str)->Result<Option<String>,String>{read(&OsStore,root)}
pub(crate) fn save(root:&str,text:&str)->Result<(),String>{write(&OsStore,root,text)}
pub(crate) fn clear(root:&str)->Result<(),String>{remove(&OsStore,root)}

/// Uses random synthetic entries only; never inspects existing user credentials.
#[cfg(all(debug_assertions,not(test)))]
pub fn check_login_storage()->Result<String,String>{
    let root=format!("fudan-synthetic-probe-{}",uuid::Uuid::new_v4().simple());
    let legacy=entry(&root)?;
    let oversized="synthetic-storage-probe".repeat(200);
    let single_entry_limit=matches!(legacy.set_password(&oversized),Err(keyring::Error::TooLong(..)));
    let _=legacy.delete_credential();
    let text=serde_json::json!({"synthetic":true,"access_token":"x".repeat(7000),"refresh_token":"y".repeat(5000),"unicode":"仅合成凭据"}).to_string();
    let result=(||{
        write(&OsStore,&root,&text)?;
        if read(&OsStore,&root)?.as_deref()!=Some(&text){return Err("合成凭据往返校验失败".into());}
        write(&OsStore,&root,&format!("{text} "))?;
        if read(&OsStore,&root)?.as_deref()!=Some(format!("{text} ").as_str()){return Err("合成凭据更新校验失败".into());}
        remove(&OsStore,&root)?;
        if read(&OsStore,&root)?.is_some(){return Err("合成凭据清理校验失败".into());}
        Ok(serde_json::json!({"syntheticOnly":true,"singleEntryLimitReproduced":single_entry_limit,"largeSessionRoundTrip":true,"refreshReplacement":true,"cleanup":true,"sessionBytes":text.len()}).to_string())
    })();
    let _=remove(&OsStore,&root);result
}

#[cfg(test)]
mod tests{
 use super::*;use std::cell::{Cell,RefCell};use std::collections::HashMap;
 #[derive(Default)]struct Memory{data:RefCell<HashMap<String,String>>,fail:Cell<usize>,puts:Cell<usize>,delete_failure:RefCell<Option<String>>}
 impl Store for Memory{
  fn get(&self,k:&str)->Result<Option<String>,String>{Ok(self.data.borrow().get(k).cloned())}
  fn put(&self,k:&str,v:&str)->Result<(),String>{let n=self.puts.get()+1;self.puts.set(n);if n==self.fail.get(){return Err("injected storage failure".into());}assert!(v.encode_utf16().count()*2<=2560);self.data.borrow_mut().insert(k.into(),v.into());Ok(())}
  fn delete(&self,k:&str)->Result<(),String>{if self.delete_failure.borrow().as_deref()==Some(k){return Err("injected cleanup failure".into());}self.data.borrow_mut().remove(k);Ok(())}
 }
 #[test]fn large_unicode_sessions_roundtrip_replace_and_clear(){let s=Memory::default();let value=serde_json::json!({"token":"a".repeat(12000),"name":"猫咪🙂".repeat(1000)}).to_string();write(&s,"office-a",&value).unwrap();assert_eq!(read(&s,"office-a").unwrap().unwrap(),value);assert!(read(&s,"office-b").unwrap().is_none());write(&s,"office-a","{\"new\":true}").unwrap();assert_eq!(s.data.borrow().len(),2);remove(&s,"office-a").unwrap();assert!(s.data.borrow().is_empty());}
 #[test]fn failed_chunk_or_commit_preserves_previous_generation(){for failure in 1..=5{let s=Memory::default();write(&s,"root","{\"previous\":true}").unwrap();s.fail.set(s.puts.get()+failure);assert!(write(&s,"root",&serde_json::json!({"token":"x".repeat(3500)}).to_string()).is_err());assert_eq!(read(&s,"root").unwrap().unwrap(),"{\"previous\":true}");assert_eq!(s.data.borrow().len(),2);}}
 #[test]fn missing_tampered_and_invalid_manifest_fail_closed(){let s=Memory::default();write(&s,"root","{\"token\":\"ok\"}").unwrap();let m=manifest(&s.get("root").unwrap().unwrap()).unwrap().unwrap();s.data.borrow_mut().insert(part_name("root",&m,0),"changed".into());assert!(read(&s,"root").is_err());s.data.borrow_mut().remove(&part_name("root",&m,0));assert!(read(&s,"root").is_err());s.data.borrow_mut().insert("root".into(),"{\"format\":\"unknown\"}".into());assert!(read(&s,"root").is_err());}
 #[test]fn legacy_credential_is_read_and_preserved_if_upgrade_fails(){let s=Memory::default();s.data.borrow_mut().insert("root".into(),"{\"access_token\":\"legacy\"}".into());s.fail.set(2);assert!(write(&s,"root","{\"new\":true}").is_err());assert_eq!(read(&s,"root").unwrap().unwrap(),"{\"access_token\":\"legacy\"}");assert!(write(&s,"other",&"x".repeat(MAX_BYTES+1)).is_err());}
 #[test]fn encoding_errors_never_echo_secret_bytes(){assert!(!storage_error(keyring::Error::BadEncoding(b"never-print-token".to_vec())).contains("never-print-token"));}
 #[test]fn logout_cleanup_failure_stays_revoked_and_can_be_retried(){let s=Memory::default();write(&s,"root","{\"token\":\"ok\"}").unwrap();let m=manifest(&s.get("root").unwrap().unwrap()).unwrap().unwrap();*s.delete_failure.borrow_mut()=Some(part_name("root",&m,0));assert!(remove(&s,"root").is_err());assert!(read(&s,"root").unwrap().is_none());*s.delete_failure.borrow_mut()=None;remove(&s,"root").unwrap();assert!(s.data.borrow().is_empty());}
}

#[cfg(all(test,target_os="windows"))]
mod windows_probe {
 use super::*;
 #[test] #[ignore = "requires approved Windows Credential Manager access; synthetic entries only"]
 fn synthetic_os_long_session_and_failed_commit(){
  struct FailCommit<'a>{root:&'a str}
  impl Store for FailCommit<'_>{
   fn get(&self,k:&str)->Result<Option<String>,String>{OsStore.get(k)}
   fn put(&self,k:&str,v:&str)->Result<(),String>{if k==self.root{Err("synthetic commit failure".into())}else{OsStore.put(k,v)}}
   fn delete(&self,k:&str)->Result<(),String>{OsStore.delete(k)}
  }
  let root=format!("fudan-synthetic-native-{}",uuid::Uuid::new_v4().simple());
  let result=(||->Result<(),String>{
   let text=serde_json::json!({"cookie":"synthetic=value; ".repeat(2000),"csrf":"合成🙂%2B".repeat(300),"canvas_id":99}).to_string();
   assert!(matches!(entry(&root)?.set_password(&text),Err(keyring::Error::TooLong(..))));
   write(&OsStore,&root,&text)?;assert_eq!(read(&OsStore,&root)?.as_deref(),Some(text.as_str()));
   assert!(write(&FailCommit{root:&root},&root,"{\"new\":true}").is_err());
   assert_eq!(read(&OsStore,&root)?.as_deref(),Some(text.as_str()));
   remove(&OsStore,&root)?;assert!(read(&OsStore,&root)?.is_none());Ok(())
  })();
  let _=remove(&OsStore,&root);result.unwrap();
 }
}
