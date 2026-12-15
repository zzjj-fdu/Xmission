pub const LOGIN_REQUIRED: &str = "CANVAS_LOGIN_REQUIRED: 请重新登录校园账号";
pub fn http_error(status: u16, official_login_redirect: bool) -> &'static str {
    if status == 401 || ((300..400).contains(&status) && official_login_redirect) {
        LOGIN_REQUIRED
    } else if status == 403 {
        "CANVAS_ACCESS_DENIED: 校方未开放此项权限"
    } else {
        "CANVAS_UPSTREAM_UNAVAILABLE: 校方服务暂不可用，请稍后重试"
    }
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn only_explicit_authentication_failures_require_login() {
        assert_eq!(http_error(401,false),LOGIN_REQUIRED);
        assert_eq!(http_error(302,true),LOGIN_REQUIRED);
        for status in [302,403,404,429,500,502,503] {
            assert!(!http_error(status,false).starts_with("CANVAS_LOGIN_REQUIRED:"));
        }
    }
}
