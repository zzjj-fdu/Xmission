use serde_json::{json,Value};
pub fn schools()->Value {json!([
 {"id":"fudan","name":"复旦大学","origin":"https://elearning.fudan.edu.cn","connection":"official_session","available":true,"academicTimetable":false},
 {"id":"sjtu","name":"上海交通大学","origin":"https://oc.sjtu.edu.cn","connection":"calendar_import","available":false,"reason":"可导入在学校 Canvas 下载的日历文件；作业直连尚未开通。","source":"https://oc.sjtu.edu.cn/login/canvas","academicTimetable":false},
 {"id":"hkust","name":"香港科技大学","origin":"https://canvas.ust.hk","connection":"calendar_import","available":false,"reason":"可导入 Canvas 日历中的作业和事件；正式课表请以学校 SIS 为准。","source":"https://cei.hkust.edu.hk/sites/default/files/hkust_canvas_student_guide.pdf","academicTimetable":false},
 {"id":"uw","name":"华盛顿大学","origin":"https://canvas.uw.edu","connection":"institution_oauth_required","available":false,"reason":"需要学校为本应用批准 OAuth 接入。","source":"https://uwconnect.uw.edu/it?id=kb_article_view&sysparm_article=KB0034591","academicTimetable":false},
 {"id":"umn","name":"明尼苏达大学","origin":"https://canvas.umn.edu","connection":"institution_authorization_required","available":false,"reason":"已核实官方 Canvas 地址，尚未取得本应用接入授权。","source":"https://it.umn.edu/services-technologies/resources/canvas-how-access-use-your-course-sites","academicTimetable":false}
])}
pub fn login_allowed(id:&str)->Result<(),String>{if id=="fudan"{Ok(())}else if ["sjtu","hkust","uw","umn"].contains(&id){Err("该学校尚未授权本应用连接，请先使用学校官方 Canvas。".into())}else{Err("未核实的学校".into())}}
#[cfg(test)]mod tests{use super::*;#[test]fn other_school_cannot_reuse_fudan_session(){assert!(login_allowed("fudan").is_ok());for s in ["uw","umn","https://evil.example"]{assert!(login_allowed(s).is_err());}assert_eq!(schools()[1]["available"],false);}}
