use tauri::{Manager, WebviewWindow};

pub(super) fn enabled(owner: &str) -> Result<bool, String> {
    if !cfg!(windows) {
        return Ok(false);
    }
    Ok(super::session_vault::load(&key(owner))?.as_deref() == Some("{}"))
}

/// An existing session stays usable as-is. The preferred browser profile is
/// activated only when the user starts a school login.
pub(super) fn prefer_for_login(owner: &str) -> Result<bool, String> {
    if !cfg!(windows) { return Ok(false); }
    let preference = super::session_vault::load(&key(owner))?;
    Ok(matches!(preference.as_deref(), None | Some("{}")))
}

fn key(owner: &str) -> String {
    format!("{}.remember", super::vault_root(owner))
}

pub(super) fn save(owner: &str, enabled: bool) -> Result<(), String> {
    if enabled {
        if !cfg!(windows) {
            return Err("此系统暂不支持记住校方密码".into());
        }
        super::session_vault::save(&key(owner), "{}")
    } else {
        super::session_vault::save(&key(owner), r#"{"enabled":false}"#)
    }
}

/// The login profile is isolated from the primary app, ordinary browser,
/// school portal windows and other product data locations.
pub(super) fn build(window: &WebviewWindow, owner: &str) -> Result<WebviewWindow, String> {
    let path = crate::product::data_override().map(Ok).unwrap_or_else(|| {
        window.app_handle().path().app_data_dir().map_err(|_| "校园专属登录资料位置不可用")
    })?;
    tauri::WebviewWindowBuilder::new(
        window.app_handle(), super::label(owner),
        tauri::WebviewUrl::External("about:blank".parse().unwrap()),
    )
    .title("复旦 eLearning 登录")
    .inner_size(960., 720.)
    .visible(false)
    .data_directory(path.join("canvas-sign-in-webview"))
    .on_navigation(|url| url.as_str() == "about:blank" || is_login_origin(url))
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .build().map_err(|_| "CANVAS_BROWSER_UNAVAILABLE: 无法打开校园专属登录窗口".into())
}

fn is_login_origin(url: &reqwest::Url) -> bool {
    super::login_url(url) && matches!(url.host_str(), Some("elearning.fudan.edu.cn" | "id.fudan.edu.cn" | "uis.fudan.edu.cn"))
}

/// Let the school's own form submit an already-autofilled login once. No field
/// values cross the WebView boundary. A changed form or challenge stays interactive.
pub(super) fn continue_autofilled(window: &WebviewWindow, url: &reqwest::Url, attempt: &str) {
    if url.origin().ascii_serialization() == "https://id.fudan.edu.cn" {
        let script = include_str!("remembered_signin.js").replace("__XM_ATTEMPT__", attempt);
        let _ = window.eval(&script);
    }
}

#[cfg(windows)]
pub(super) async fn configure(window: &WebviewWindow, remember: bool) -> Result<(), String> {
    use webview2_com::{ClearBrowsingDataCompletedHandler, Microsoft::Web::WebView2::Win32::*};
    use windows::core::Interface;

    let (send, receive) = tokio::sync::oneshot::channel();
    window.with_webview(move |platform| {
        let send = std::sync::Arc::new(std::sync::Mutex::new(Some(send)));
        let report = |result: Result<(), String>| {
            if let Ok(mut cell) = send.lock() {
                if let Some(send) = cell.take() { let _ = send.send(result); }
            }
        };
        let configure = || unsafe {
            let core = platform.controller().CoreWebView2()?;
            let settings = core.Settings()?.cast::<ICoreWebView2Settings4>()?;
            settings.SetIsGeneralAutofillEnabled(false)?;
            settings.SetIsPasswordAutosaveEnabled(remember)?;
            if remember {
                report(Ok(()));
                return Ok(());
            }
            let profile = core.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile2>()?;
            let completion = send.clone();
            let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
                if let Ok(mut cell) = completion.lock() {
                    if let Some(send) = cell.take() {
                        let _ = send.send(result.map_err(|_| "校园专属登录资料清除失败，请重试".into()));
                    }
                }
                Ok(())
            }));
            profile.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE, &handler)
        };
        if configure().is_err() {
            report(Err("Windows 校园密码管理器暂不可用，请更新 WebView2 或重试".into()));
        }
    }).map_err(|_| "无法打开 Windows 校园密码管理器")?;
    tokio::time::timeout(std::time::Duration::from_secs(8), receive).await
        .map_err(|_| "Windows 校园密码管理器未及时响应，请重试")?
        .map_err(|_| "Windows 校园密码管理器未返回结果")?
}

#[cfg(not(windows))]
pub(super) async fn configure(_: &WebviewWindow, _: bool) -> Result<(), String> {
    Err("此系统暂不支持记住校方密码".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn credential_browser_navigates_only_to_exact_https_canvas_sign_in_hosts() {
        for url in ["https://elearning.fudan.edu.cn/", "https://id.fudan.edu.cn/login",
                    "https://uis.fudan.edu.cn/login"] {
            assert!(super::is_login_origin(&url.parse().unwrap()));
        }
        for url in ["https://ehall.fudan.edu.cn/", "https://uis.fudan.edu.cn.evil.test/",
                    "https://evil.test/", "http://id.fudan.edu.cn/", "https://id.fudan.edu.cn:444/",
                    "https://a@id.fudan.edu.cn/"] {
            assert!(!super::is_login_origin(&url.parse().unwrap()));
        }
    }
}
