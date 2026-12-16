//! Pure decisions behind closing a window and quitting the app: what a close
//! request means on each OS, how the menu's OS roles are built, and what a
//! menu / tray click asks for. No Tauri handles here, so every row is testable.

use crate::commands::app_menu_scope::{MenuOs, MAIN_LABEL};
use crate::remote::ipc::BRIDGE_LABEL;

/// App menu Quit item. A normal item rather than the OS-provided Quit: that one
/// sends `terminate:` straight to NSApp, which cannot be prevented, so nobody
/// could be asked about running work first.
pub const APP_QUIT_ID: &str = "app:quit";
/// App menu Close Window item on Windows / Linux, where the menu sits on the
/// main window only (`app_menu_scope`), so a click there closes main.
pub const CLOSE_WINDOW_ID: &str = "app:close-window";
/// Tray Quit row.
pub const TRAY_QUIT_ID: &str = "tray:quit";

/// Who asked for a close: the OS (red button, title-bar ×, Alt+F4, ⌘W through
/// the native menu item) or the app itself (`lifecycle::close_internal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseSource {
    Native,
    App,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Let the window close.
    Allow,
    /// Keep the main window allocated and hide it, so reopening restores its view.
    HideMain,
    /// The window has unsaved-edit protection: it decides, then destroys itself.
    AskGuard,
    /// Start the app-wide quit flow instead of closing.
    Quit,
}

/// Background windows nobody sees; closing them never means "quit".
pub fn is_utility_window(label: &str) -> bool {
    label == BRIDGE_LABEL
}

/// What a close request on window `label` does. `exiting`: the quit is already
/// confirmed (teardown in progress). `guarded`: the window answers leave checks.
///
/// Off macOS the native close controls (× and Alt+F4) quit the whole app; on
/// macOS they close one window, like ⌘W. An app-initiated close never quits.
pub fn close_action(
    label: &str,
    os: MenuOs,
    source: CloseSource,
    exiting: bool,
    guarded: bool,
) -> CloseAction {
    if exiting {
        return CloseAction::Allow;
    }
    if os != MenuOs::MacOs && source == CloseSource::Native && !is_utility_window(label) {
        return CloseAction::Quit;
    }
    if label == MAIN_LABEL {
        return CloseAction::HideMain;
    }
    if guarded {
        return CloseAction::AskGuard;
    }
    CloseAction::Allow
}

/// How an OS role from the frontend's menu spec is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleItem {
    /// Custom [`APP_QUIT_ID`] item, with this accelerator.
    Quit { accelerator: Option<&'static str> },
    /// Custom [`CLOSE_WINDOW_ID`] item without an accelerator: Ctrl+W belongs
    /// to the webview keydown handler of every window, so one chord is never
    /// handled twice, and the predefined Windows item would carry Alt+F4.
    CloseWindow,
    /// The OS-provided item.
    Native,
}

pub fn menu_role(role: &str, os: MenuOs) -> RoleItem {
    match role {
        // ⌘Q like the OS-provided item; no shortcut elsewhere (Ctrl+Q is not a
        // platform convention there, and Alt+F4 is the platform's own).
        "quit" => RoleItem::Quit {
            accelerator: (os == MenuOs::MacOs).then_some("Cmd+Q"),
        },
        "closeWindow" if os != MenuOs::MacOs => RoleItem::CloseWindow,
        _ => RoleItem::Native,
    }
}

/// What a menu or tray click asks the lifecycle for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickIntent {
    Quit,
    HideMain,
    /// Not a lifecycle item; the menu / tray handler routes it.
    Other,
}

pub fn click_intent(id: &str) -> ClickIntent {
    match id {
        APP_QUIT_ID | TRAY_QUIT_ID => ClickIntent::Quit,
        CLOSE_WINDOW_ID => ClickIntent::HideMain,
        _ => ClickIntent::Other,
    }
}

/// macOS Dock click: bring main back when it is hidden, or when nothing of the
/// app is visible (every window minimized).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn reopen_shows_main(main_visible: bool, has_visible_windows: bool) -> bool {
    !main_visible || !has_visible_windows
}
