//! The webviews' side of the close / quit contract (see the module doc of
//! `lifecycle`). All local-only: a remote Controller must not close or quit
//! this machine's windows.
//!
//! Sync on purpose: sync commands run on the main thread, and the quit policy
//! that `resolve_leave_check` may start blocks on the database there, like a
//! menu click does.

use tauri::{AppHandle, Manager, WebviewWindow};

use super::intent::is_utility_window;
use crate::commands::app_menu_scope::MAIN_LABEL;

/// Close window `label` (default: the caller) the way the app closes windows:
/// main is hidden, any other window runs its guard, nothing ever quits.
#[tauri::command]
pub fn close_window(
    app: AppHandle,
    window: WebviewWindow,
    label: Option<String>,
) -> Result<(), String> {
    let label = label.unwrap_or_else(|| window.label().to_string());
    if is_utility_window(&label) {
        return Err("not_closable".into());
    }
    let Some(target) = app.get_webview_window(&label) else {
        return Err("unknown_window".into());
    };
    if label == MAIN_LABEL {
        return super::hide_main(&app);
    }
    super::close_internal(&app, &target)
}

/// The caller starts (`on`) or stops answering `window:leave-check`.
#[tauri::command]
pub fn set_close_guard(app: AppHandle, window: WebviewWindow, on: bool) {
    super::set_guard(&app, window.label(), on);
}

/// The caller's answer to a `quit` leave check.
#[tauri::command]
pub fn resolve_leave_check(app: AppHandle, window: WebviewWindow, ok: bool) {
    super::answer_leave_check(&app, window.label(), ok);
}
