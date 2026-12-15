use super::*;
const MAX_BYTES:usize=32*1024*1024;
fn verify_download_size(expected: Option<u64>, actual: usize) -> Result<(), String> {
    if expected.is_some_and(|size| size != actual as u64) {
        return Err("材料下载不完整，请重试".into());
    }
    Ok(())
}
pub(super) fn metadata(v:&Value,course:u64,assignment:Option<u64>)->Value{json!({"id":v["id"],"course_id":course,"assignment_id":assignment,"display_name":v["display_name"],"size":v["size"],"updated_at":v["updated_at"],"category":if assignment.is_some(){"assignment"}else{"course"},"locked_for_user":v["locked_for_user"]})}
pub(super) fn available(v:&Value)->bool{v["id"].as_u64().is_some_and(|id|id>0)&&v["locked_for_user"]!=true&&v["hidden_for_user"]!=true}
pub(super) async fn referenced_file(c:&Credential,course:u64,id:u64,current:&impl Fn()->Result<(),String>)->Result<Option<Value>,String>{
 referenced_file_at(c,&format!("{ORIGIN}/api/v1/courses/{course}/files/{id}"),id,current).await
}
pub(super) async fn referenced_file_at(c:&Credential,url:&str,id:u64,current:&impl Fn()->Result<(),String>)->Result<Option<Value>,String>{
 retry_canvas_read(current, || referenced_file_once(c, url, id, current)).await
}
async fn referenced_file_once(c:&Credential,url:&str,id:u64,current:&impl Fn()->Result<(),String>)->Result<Option<Value>,String>{
 current()?;
 let response=client()?.get(url).header("Cookie",&c.cookie).header("Accept","application/json").send().await
     .map_err(|_| "CANVAS_NETWORK_UNAVAILABLE: 作业材料读取中断")?;
 current()?;
 if matches!(response.status().as_u16(),403|404){return Ok(None)}
 if !response.status().is_success(){return Err(response_error(&response))}
 let value=super::super::bounded_json_limit(response,2*1024*1024).await?;current()?;
 if value["id"].as_u64()!=Some(id){return Err("校方材料标识不一致".into())}
 Ok(available(&value).then_some(value))
}
pub(super) async fn list(c:&Credential,course:u64,p:u32,current:&impl Fn()->Result<(),String>)->Result<Value,String>{
 let value=api(c,Method::GET,&format!("/courses/{course}/files?per_page=50&page={p}"),None).await?;current()?;
 let rows=value.as_array().ok_or("校方材料响应无效")?;
 Ok(json!({"items":rows.iter().filter(|f|available(f)).map(|f|metadata(f,course,None)).collect::<Vec<_>>(),"page":p,"nextPage":if rows.len()==50{Some(p+1)}else{None}}))
}
pub(super) fn attachment_ids(html:&str,course:u64)->Vec<u64>{
 let base=reqwest::Url::parse(ORIGIN).unwrap();let mut ids=std::collections::BTreeSet::new();
 // Discover quoted same-origin file references; scoped metadata permission is checked before use.
 for token in html.split(['"','\'']){
  let Ok(url)=base.join(&token.replace("&amp;","&"))else{continue};
  if url.origin()!=base.origin()||!url.username().is_empty()||url.password().is_some(){continue}
  let parts=url.path().trim_matches('/').split('/').collect::<Vec<_>>();
  let parts=if parts.starts_with(&["api","v1"]){&parts[2..]}else{&parts[..]};
  let candidate=match parts{["files",id,..]=>Some(*id),["courses",c,"files",id,..]if *c==course.to_string()=>Some(*id),_=>None};
  if let Some(id)=candidate.and_then(|v|v.parse::<u64>().ok()).filter(|v|*v>0){ids.insert(id);}
 }
 ids.into_iter().take(50).collect()
}
pub(super) async fn assignment_files(c:&Credential,course:u64,assignment:u64,current:&impl Fn()->Result<(),String>)->Result<Value,String>{
 let task=api(c,Method::GET,&format!("/courses/{course}/assignments/{assignment}"),None).await?;current()?;
 let ids=attachment_ids(task["description"].as_str().unwrap_or(""),course);let mut rows=Vec::new();let mut unavailable=0;
 for id in ids {current()?;
  match referenced_file(c,course,id,current).await?{Some(v)=>rows.push(metadata(&v,course,Some(assignment))),None=>unavailable+=1}
 }
 Ok(json!({"items":rows,"unavailable":unavailable,"scope":"assignment_description_links","limit":50}))
}
pub(super) async fn bytes(c:&Credential,course:u64,id:u64,current:&impl Fn()->Result<(),String>)->Result<(Value,Vec<u8>),String>{
 let v=api(c,Method::GET,&format!("/courses/{course}/files/{id}"),None).await?;current()?;
 if !available(&v)||v["id"].as_u64()!=Some(id){return Err("校方未允许读取此材料".into())}
 if v["size"].as_u64().is_some_and(|s|s>MAX_BYTES as u64){return Err("材料超过32MB，请从校方页面下载".into())}
 let mut url=upload_url(v["url"].as_str().ok_or("材料下载地址缺失")?).map_err(|_|"材料使用外部存储，请在官方页面下载")?;
 for _ in 0..4 {
  current()?;let mut response=client()?.get(url.clone()).header("Cookie",&c.cookie).send().await.map_err(|_|"材料下载中断，请重试")?;current()?;
  if response.status().is_redirection(){
   let target=response.headers().get("location").and_then(|v|v.to_str().ok()).ok_or("材料下载跳转无效")?;
   url=upload_url(url.join(target).map_err(|_|"材料下载跳转无效")?.as_str()).map_err(|_|"材料使用外部存储，请从官方页面下载")?;continue
  }
  if !response.status().is_success(){return Err(response_error(&response))}
  if response.content_length().is_some_and(|n|n>MAX_BYTES as u64){return Err("材料超过32MB".into())}
  let mut bytes=Vec::new();while let Some(part)=response.chunk().await.map_err(|_|"材料下载中断")?{current()?;if bytes.len()+part.len()>MAX_BYTES{return Err("材料超过32MB".into())}bytes.extend_from_slice(&part);}
  current()?;
  verify_download_size(v["size"].as_u64(), bytes.len())?;
  return Ok((metadata(&v,course,None),bytes));
 }
 Err("材料下载跳转过多".into())
}
fn filename(name:&str)->String{
 let clean:String=name.chars().filter(|c|!c.is_control()&&!"<>:\"/\\|?*".contains(*c)).take(100).collect();
 let clean=clean.trim_matches(['.',' ']);if clean.is_empty(){"material.bin".into()}else{clean.into()}
}
pub(super) async fn download(c:&Credential,course:u64,id:u64,current:&impl Fn()->Result<(),String>)->Result<Value,String>{
 let (meta,bytes)=bytes(c,course,id,current).await?;current()?;
 let directory=dirs::download_dir().ok_or("系统下载目录不可用")?.join("Xmission");
 std::fs::create_dir_all(&directory).map_err(|_|"无法创建下载目录")?;
 let path=directory.join(format!("{}-{}",uuid::Uuid::new_v4(),filename(meta["display_name"].as_str().unwrap_or("material.bin"))));
 use std::io::Write;let mut out=std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|_|"无法保存材料")?;
 let saved=(||{current()?;out.write_all(&bytes).map_err(|_|"材料保存失败")?;out.sync_all().map_err(|_|"材料保存失败")?;current()})();drop(out);
 if let Err(error)=saved{let _=std::fs::remove_file(&path);return Err(error)}
 Ok(json!({"file":meta,"path":path,"bytes":bytes.len()}))
}
#[cfg(test)]mod tests{use super::*;
 #[test]
 fn download_must_match_canvas_metadata_when_size_is_known() {
     assert!(verify_download_size(Some(24), 24).is_ok());
     assert!(verify_download_size(Some(24), 12).is_err());
     assert!(verify_download_size(Some(24), 25).is_err());
     assert!(verify_download_size(Some(0), 0).is_ok());
     assert!(verify_download_size(None, 12).is_ok());
 }
 #[test]fn discovers_only_same_origin_course_file_ids(){assert_eq!(attachment_ids(r#"<a href="/courses/7/files/12/download">a</a><a data-api-endpoint="https://elearning.fudan.edu.cn/api/v1/files/13">b</a><a href="https://evil.example/files/14">x</a><a href="/courses/9/files/15">x</a><script>https://evil.example</script>"#,7),vec![12,13]);}
 #[test]fn download_names_are_not_paths(){let name=filename("../../file?:test.txt");assert!(!name.contains('/'));assert!(!name.contains(':'));assert_eq!(filename("..."),"material.bin");assert!(!available(&json!({"id":2,"locked_for_user":true})));}
}
