use crate::diagnostics::{self, ErrorCode, Module, Span, Step, Window};

#[tauri::command]
pub(crate) async fn original_diagnostics_recent(window: tauri::WebviewWindow) -> Result<diagnostics::Snapshot, String> {
    if window.label() != "main" { return Err("请在主窗口查看运行诊断".into()); }
    tauri::async_runtime::spawn_blocking(diagnostics::recent).await
        .map_err(|_| "暂时无法读取运行诊断")?.map_err(str::to_owned)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontendFault { Runtime, UnhandledRejection }

#[tauri::command]
pub(crate) fn original_diagnostics_frontend_fault(window: tauri::WebviewWindow, fault: FrontendFault) {
    let label = Window::from_label(window.label());
    if !matches!(label, Window::Main | Window::Widget | Window::Bubble | Window::Pet) { return; }
    let (step, code) = match fault {
        FrontendFault::Runtime => (Step::FrontendRuntime, ErrorCode::RenderFailed),
        FrontendFault::UnhandledRejection => (Step::FrontendUnhandled, ErrorCode::UnhandledRejection),
    };
    Span::begin(label, Module::Application, step).finish(Some(code));
}
