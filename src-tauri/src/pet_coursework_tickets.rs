//! One-shot native request capabilities; event payloads never carry a request.
use std::time::{Duration,Instant};
pub struct RequestTicket<T>{request:Option<T>,created:Instant,claimed:bool}
impl<T> RequestTicket<T>{
 pub fn new(request:T)->Self{Self{request:Some(request),created:Instant::now(),claimed:false}}
 pub fn claimed(&self)->bool{self.claimed}
 pub fn take(&mut self,label:&str,office:bool,now:Instant)->Result<T,String>{
  if label!="main"||office{return Err("仅原版主窗口可领取交件请求".into())}
  if now.saturating_duration_since(self.created)>Duration::from_secs(20){self.request=None;return Err("交件请求已过期".into())}
  let request=self.request.take().ok_or_else(||String::from("交件请求已领取或失效"))?;self.claimed=true;Ok(request)
 }
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn main_can_claim_once(){let mut t=RequestTicket::new(42);assert_eq!(t.take("main",false,Instant::now()).unwrap(),42);assert!(t.take("main",false,Instant::now()).is_err())}
 #[test]fn pet_cannot_claim(){let mut t=RequestTicket::new(42);assert!(t.take("companion",false,Instant::now()).is_err());assert!(!t.claimed())}
 #[test]fn office_cannot_claim(){let mut t=RequestTicket::new(42);assert!(t.take("main",true,Instant::now()).is_err());assert!(!t.claimed())}
 #[test]fn expired_ticket_cannot_execute(){let mut t=RequestTicket::new(42);assert!(t.take("main",false,Instant::now()+Duration::from_secs(21)).is_err());assert!(!t.claimed())}
 #[test]fn unknown_id_has_no_request(){let mut map=std::collections::HashMap::new();map.insert("actual",RequestTicket::new(42));assert!(map.get_mut("forged").is_none());assert_eq!(map["actual"].claimed(),false)}
}
