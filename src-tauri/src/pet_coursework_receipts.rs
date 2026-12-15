pub fn submission_received(state:Option<&str>)->bool{matches!(state,Some("submitted"|"pending_review"|"graded"))}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn accepts_actual_submission_states(){for state in ["submitted","pending_review","graded"]{assert!(submission_received(Some(state)))}}
 #[test]fn upload_and_empty_results_are_not_submission(){for state in [None,Some("uploaded"),Some("available"),Some("unsubmitted"),Some("pending_upload")]{assert!(!submission_received(state))}}
}
