use serde_json::{json,Value};
use chrono::{DateTime,Utc,NaiveDate};
pub fn range(start:&str,end:&str)->Result<(NaiveDate,NaiveDate),String>{
 let s=NaiveDate::parse_from_str(start,"%Y-%m-%d").map_err(|_|"开始日期无效")?;
 let e=NaiveDate::parse_from_str(end,"%Y-%m-%d").map_err(|_|"结束日期无效")?;
 if e<s||(e-s).num_days()>185{return Err("请选择不超过185天的学期范围".into())}Ok((s,e))
}
pub fn period(course:&Value,now:DateTime<Utc>)->&'static str{
 let bounds=if course["restrict_enrollments_to_course_dates"]==true{course}else{&course["term"]};
 let parsed=|key:&str|bounds[key].as_str().and_then(|s|DateTime::parse_from_rfc3339(s).ok());
 match (parsed("start_at"),parsed("end_at")){(Some(s),Some(e))if e>s=>if now<s{"future"}else if now>=e{"past"}else{"current"},_=>"unknown"}
}
pub fn term_window(course:&Value)->Result<(NaiveDate,NaiveDate),String>{
 let bounds=if course["restrict_enrollments_to_course_dates"]==true{course}else{&course["term"]};
 let date=|key:&str|bounds[key].as_str().and_then(|v|DateTime::parse_from_rfc3339(v).ok()).map(|v|v.date_naive()).ok_or_else(||"校方未提供完整学期日期".to_string());
 let s=date("start_at")?;let e=date("end_at")?;if e<s||(e-s).num_days()>730{return Err("校方学期范围无效或过长".into())}Ok((s,e))
}
pub fn timed(rows:&Value,course:u64,page:u32)->Result<Value,String>{
 let rows=rows.as_array().ok_or("校方日历响应无效")?;let mut items=Vec::new();
 for row in rows {
  let context=format!("course_{course}");
  if (row["context_code"].as_str()!=Some(&context)&&row["effective_context_code"].as_str()!=Some(&context))||row["all_day"]==true||row["hidden"]==true||row["workflow_state"]=="deleted"{continue}
  let dates=(row["start_at"].as_str().and_then(|s|DateTime::parse_from_rfc3339(s).ok()),row["end_at"].as_str().and_then(|s|DateTime::parse_from_rfc3339(s).ok()));
  if !matches!(dates,(Some(s),Some(e))if e>s)||!row["id"].as_u64().is_some_and(|id|id>0){continue}
  items.push(json!({"id":row["id"],"title":row["title"].as_str().unwrap_or("课程事件"),"start_at":row["start_at"],"end_at":row["end_at"],"location_name":row["location_name"],"course_id":course,"source":"canvas_calendar"}));
 }
 Ok(json!({"excluded":rows.len()-items.len(),"items":items,"page":page,"nextPage":if rows.len()==50{Some(page+1)}else{None},"source":"canvas_calendar","academicTimetable":false}))
}
pub fn visible(row:&Value,context:&str)->Option<Value>{
 if row["hidden"]==true||row["workflow_state"]=="deleted"||!row["id"].as_u64().is_some_and(|id|id>0){return None}
 if row["context_code"].as_str()!=Some(context)&&row["effective_context_code"].as_str()!=Some(context){return None}
 let mut out=json!({"id":row["id"],"title":row["title"].as_str().unwrap_or("校园日程"),"context_code":context,"source":"canvas_calendar","location_name":row["location_name"],"start_at":row["start_at"],"end_at":row["end_at"],"all_day":row["all_day"]==true});
 if row["all_day"]==true{
  let start=NaiveDate::parse_from_str(row["all_day_date"].as_str()?,"%Y-%m-%d").ok()?;
  let end_stamp=row["end_at"].as_str().and_then(|v|DateTime::parse_from_rfc3339(v).ok());
  let begin_stamp=row["start_at"].as_str().and_then(|v|DateTime::parse_from_rfc3339(v).ok());
  let end=match (begin_stamp,end_stamp){
   (Some(begin),Some(end)) if end>=begin=>{let end=end.with_timezone(begin.offset());let days=(end.date_naive()-begin.date_naive()).num_days()+i64::from(end.time()>begin.time());start.checked_add_signed(chrono::Duration::days(days.max(1)))?},
   (_,Some(end))=>{use chrono::Timelike;let day=end.date_naive();if end.time().num_seconds_from_midnight()>0||end.nanosecond()>0{day.succ_opt()?}else{day}},
   _=>start.succ_opt()?
  };
  let end=std::cmp::max(end,start.succ_opt()?);if (end-start).num_days()>366{return None}
  out["all_day_date"]=json!(start.to_string());out["end_date"]=json!(end.to_string());
 }else{let start=DateTime::parse_from_rfc3339(row["start_at"].as_str()?).ok()?;let end=DateTime::parse_from_rfc3339(row["end_at"].as_str()?).ok()?;if end<=start{return None}}
 Some(out)
}
pub fn course_events(rows:&Value,course:u64,page:u32)->Result<Value,String>{
 let data=rows.as_array().ok_or("校方日历响应无效")?;let context=format!("course_{course}");
 let items=data.iter().filter_map(|row|visible(row,&context)).map(|mut row|{row["course_id"]=json!(course);row}).collect::<Vec<_>>();
 Ok(json!({"excluded":data.len()-items.len(),"items":items,"page":page,"academicTimetable":false}))
}
pub fn segments(start:NaiveDate,end:NaiveDate)->Vec<(NaiveDate,NaiveDate)>{
 let mut out=Vec::new();let mut cursor=start;
 while cursor<=end{let through=std::cmp::min(cursor+chrono::Duration::days(89),end);out.push((cursor,through));cursor=through+chrono::Duration::days(1);}out
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn visible_all_day_preserves_exclusive_end_and_context(){let mut row=json!({"id":3,"context_code":"account_8","all_day":true,"all_day_date":"2026-12-01","end_at":"2026-12-03T23:59:59+08:00"});assert_eq!(visible(&row,"account_8").unwrap()["end_date"],"2026-12-04");row["end_at"]=json!("2026-12-04T00:00:00+08:00");assert_eq!(visible(&row,"account_8").unwrap()["end_date"],"2026-12-04");assert!(visible(&row,"user_8").is_none());row["end_at"]=Value::Null;assert_eq!(visible(&row,"account_8").unwrap()["end_date"],"2026-12-02");}
 #[test]fn utc_serialized_all_day_does_not_add_an_extra_day(){let row=json!({"id":2,"context_code":"account_1","all_day":true,"all_day_date":"2026-12-01","start_at":"2026-11-30T16:00:00Z","end_at":"2026-12-03T16:00:00Z"});assert_eq!(visible(&row,"account_1").unwrap()["end_date"],"2026-12-04");}
 #[test]fn unknown_term_stays_unknown_while_visible_events_are_readable(){let course=json!({"id":7,"enrollments":[{"enrollment_state":"active"}]});assert_eq!(period(&course,Utc::now()),"unknown");let rows=json!([{"id":3,"context_code":"course_7","all_day":true,"all_day_date":"2026-12-01"}]);assert_eq!(course_events(&rows,7,1).unwrap()["items"].as_array().unwrap().len(),1);}

 #[test]fn whole_semester_has_no_missing_dates(){let (s,e)=range("2026-09-01","2027-02-01").unwrap();let chunks=segments(s,e);assert_eq!(chunks.len(),2);assert_eq!(chunks[0].0,s);assert_eq!(chunks.last().unwrap().1,e);assert!(chunks.iter().all(|(a,b)|(*b-*a).num_days()<90));for pair in chunks.windows(2){assert_eq!(pair[0].1+chrono::Duration::days(1),pair[1].0);}assert_eq!(segments(s,s),vec![(s,s)]);}
 #[test]fn section_events_belong_to_effective_course_and_hidden_parents_are_excluded(){let section=json!({"id":8,"context_code":"course_section_4","effective_context_code":"course_7","start_at":"2026-12-01T09:00:00+08:00","end_at":"2026-12-01T10:00:00+08:00"});let mut parent=section.clone();parent["hidden"]=json!(true);assert_eq!(timed(&json!([section,parent]),7,1).unwrap()["items"].as_array().unwrap().len(),1);}
 #[test]fn only_actual_timed_course_events(){let data=json!([
 {"id":1,"context_code":"course_7","start_at":"2026-12-01T09:00:00+08:00","end_at":"2026-12-01T10:00:00+08:00"},
 {"id":2,"context_code":"course_7","start_at":"2026-12-01T09:00:00+08:00"},
 {"id":3,"context_code":"course_8","start_at":"2026-12-01T09:00:00+08:00","end_at":"2026-12-01T10:00:00+08:00"},
 {"id":4,"context_code":"course_7","all_day":true,"start_at":"2026-12-01T09:00:00+08:00","end_at":"2026-12-01T10:00:00+08:00"}]);let result=timed(&data,7,1).unwrap();assert_eq!(result["items"].as_array().unwrap().len(),1);assert_eq!(result["excluded"],3);assert_eq!(result["academicTimetable"],false);}
 #[test]fn term_dates_are_evidence_not_name(){let now=DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z").unwrap().with_timezone(&Utc);assert_eq!(period(&json!({"name":"2026秋"}),now),"unknown");assert_eq!(period(&json!({"term":{"start_at":"2026-09-01T00:00:00Z","end_at":"2027-02-01T00:00:00Z"}}),now),"current");assert!(range("2026-09-01","2027-02-01").is_ok());assert!(range("2026-09-01","2028-02-01").is_err());}
}
