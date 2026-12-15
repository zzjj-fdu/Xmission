//! Rebuild the app's own ephemeral browser from a verified, first-party Canvas session.
use super::{csrf_decode, Credential};
use serde::{Deserialize, Serialize};
use tauri::webview::Cookie;

const HOST: &str = "elearning.fudan.edu.cn";

#[derive(Deserialize, Serialize)]
pub(super) struct SavedSession {
    #[serde(flatten)]
    pub credential: Credential,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    browser_cookies: Vec<String>,
}

fn canvas_cookie(cookie: &Cookie<'_>) -> bool {
    cookie.domain().is_some_and(|domain| domain.eq_ignore_ascii_case(HOST))
        && cookie.path().unwrap_or("/") == "/"
        && !cookie.name().is_empty()
        && !cookie.name().chars().any(|ch| ch.is_control() || matches!(ch, '=' | ';' | ' '))
        && !cookie.value().chars().any(|ch| ch.is_control() || ch == ';')
        && cookie.expires_datetime().is_none_or(|end| end.unix_timestamp() > chrono::Utc::now().timestamp())
}

impl SavedSession {
    pub(super) fn capture(cookies: Vec<Cookie<'static>>, account_id: u64) -> Option<Self> {
        let mut cookies: Vec<_> = cookies.into_iter().filter(canvas_cookie).collect();
        cookies.sort_by(|a, b| a.name().cmp(b.name()));
        if cookies.is_empty() {
            return None;
        }
        let cookie = cookies.iter().map(|item| format!("{}={}", item.name(), item.value())).collect::<Vec<_>>().join("; ");
        let csrf = cookies.iter().find(|item| item.name() == "_csrf_token").map(|item| csrf_decode(item.value())).unwrap_or_default();
        let browser_cookies = cookies.iter().map(ToString::to_string).collect();
        Some(Self { credential: Credential { cookie, csrf, canvas_id: account_id }, browser_cookies })
    }

    pub(super) fn cookies_for_restore(&self) -> impl Iterator<Item = Cookie<'static>> + '_ {
        self.browser_cookies.iter().filter_map(|raw| {
            let mut cookie = Cookie::parse(raw.clone()).ok()?;
            if !canvas_cookie(&cookie) {
                return None;
            }
            cookie.set_secure(true);
            Some(cookie)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_first_party_active_canvas_cookies_roundtrip_for_restart() {
        let cookies = [
            "session=synthetic; Domain=elearning.fudan.edu.cn; Path=/; HttpOnly; Secure; SameSite=Lax",
            "_csrf_token=a%2Bb; Domain=elearning.fudan.edu.cn; Path=/; Secure",
            "expired=discard; Domain=elearning.fudan.edu.cn; Path=/; Expires=Sun, 06 Nov 1994 08:49:37 GMT",
            "path=discard; Domain=elearning.fudan.edu.cn; Path=/courses",
            "sso=discard; Domain=id.fudan.edu.cn; Path=/",
            "campus=discard; Domain=.fudan.edu.cn; Path=/",
        ].into_iter().map(|raw| Cookie::parse(raw).unwrap().into_owned()).collect();
        let saved = SavedSession::capture(cookies, 17).unwrap();
        assert_eq!(saved.credential.cookie, "_csrf_token=a%2Bb; session=synthetic");
        assert_eq!(saved.credential.csrf, "a+b");
        let secure_vault_record = serde_json::to_string(&saved).unwrap();
        assert!(!secure_vault_record.contains("discard"));
        let loaded: SavedSession = serde_json::from_str(&secure_vault_record).unwrap();
        assert_eq!(loaded.credential.canvas_id, 17);
        let restored = loaded.cookies_for_restore().collect::<Vec<_>>();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[1].http_only(), Some(true));
        assert_eq!(restored[1].secure(), Some(true));
        assert_eq!(restored[1].domain(), Some(HOST));
    }

    #[test]
    fn accepts_legacy_keyring_records_without_guessing_browser_attributes() {
        let saved: SavedSession = serde_json::from_str(r#"{"cookie":"old=synthetic","csrf":"synthetic","canvas_id":17}"#).unwrap();
        assert_eq!(saved.credential.canvas_id, 17);
        assert_eq!(saved.cookies_for_restore().count(), 0);
    }
}
