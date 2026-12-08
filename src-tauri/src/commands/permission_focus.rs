//! Hand focus back to the app the user was in when they answer a permission window.
//!
//! The permission window floats over other apps and takes key focus without activating
//! Puppeteer. Once the user clicks into it, Puppeteer is the active app; when the window
//! then closes, AppKit makes the next Puppeteer window key and orders it front, so the
//! main window jumps over the app the user came from.
//!
//! macOS: when the window is about to appear, [`permission_focus_capture`] notes whether
//! Puppeteer was active and, if not, which app was frontmost. Right before the frontend
//! closes an answered window, [`permission_focus_release`] activates that app again and
//! waits until Puppeteer is inactive, so AppKit raises nothing at the close. A user who
//! moves to another Puppeteer window on purpose keeps today's behaviour
//! ([`on_window_focused`]). Windows / Linux: no-op.
//!
//! Remote: local-only. It acts on this machine's window focus; the frontend calls it
//! with `localInvoke`.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

const NOT_PERMISSION: &str = "not a permission window";
/// AppKit deactivates asynchronously; the close waits at most this long for it.
const WAIT_INACTIVE: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(10);

/// `permission-<hash>`, or `remote-permission-<hash>` in remote mode.
pub fn is_permission_label(label: &str) -> bool {
    label.strip_prefix("remote-").unwrap_or(label).starts_with("permission-")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    /// Puppeteer was the active app when the window appeared.
    pub was_active: bool,
    /// The app to hand focus back to.
    pub prev_pid: Option<i32>,
    /// Another Puppeteer window took focus since: the user moved there on purpose.
    pub moved_in_app: bool,
}

/// The app the user was in, if Puppeteer was not active. Our own pid never counts.
pub fn previous_app(was_active: bool, frontmost: Option<i32>, own: i32) -> Option<i32> {
    if was_active {
        return None;
    }
    frontmost.filter(|&pid| pid != own)
}

/// The app to activate before closing, or `None` to close as today: only when the
/// user answered in the window, it is still key, and they came from another app.
pub fn hand_back_target(c: Option<&Capture>, is_key: bool, answered: bool) -> Option<i32> {
    let c = c?;
    if c.was_active || c.moved_in_app || !is_key || !answered {
        return None;
    }
    c.prev_pid
}

#[derive(Default)]
pub struct FocusCaptures(HashMap<String, Capture>);

impl FocusCaptures {
    pub fn record(&mut self, label: &str, was_active: bool, prev_pid: Option<i32>) {
        self.0.insert(label.to_string(), Capture { was_active, prev_pid, moved_in_app: false });
    }

    /// Focus moving between permission windows is not the user leaving them.
    pub fn on_focused(&mut self, label: &str) {
        if is_permission_label(label) {
            return;
        }
        for c in self.0.values_mut() {
            c.moved_in_app = true;
        }
    }

    pub fn take(&mut self, label: &str) -> Option<Capture> {
        self.0.remove(label)
    }

    pub fn forget(&mut self, label: &str) {
        self.0.remove(label);
    }
}

static CAPTURES: LazyLock<Mutex<FocusCaptures>> = LazyLock::new(Default::default);

/// A poisoned lock means no capture: the window then closes as today.
fn with_captures<T>(f: impl FnOnce(&mut FocusCaptures) -> T) -> Option<T> {
    match CAPTURES.lock() {
        Ok(mut c) => Some(f(&mut c)),
        Err(_) => {
            tracing::warn!("permission focus: capture state is poisoned");
            None
        }
    }
}

/// Run-loop hook: any window gained key focus.
pub fn on_window_focused(label: &str) {
    with_captures(|c| c.on_focused(label));
}

/// Run-loop hook: a window is gone, so is its capture.
pub fn forget(label: &str) {
    with_captures(|c| c.forget(label));
}

/// AppKit calls must run on the main thread; `None` when dispatch fails.
async fn on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if let Err(e) = app.run_on_main_thread(move || {
        let _ = tx.send(f());
    }) {
        tracing::warn!("permission focus: main thread dispatch failed: {e}");
        return None;
    }
    rx.await.ok()
}

/// Note where focus was, right before the permission window `label` appears.
#[tauri::command]
pub async fn permission_focus_capture(app: AppHandle, label: String) -> Result<(), String> {
    if !is_permission_label(&label) {
        return Err(NOT_PERMISSION.into());
    }
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let Some((was_active, frontmost)) = on_main(&app, native::focus_state).await.flatten() else {
        return Ok(());
    };
    let prev = previous_app(was_active, frontmost, std::process::id() as i32);
    with_captures(|c| c.record(&label, was_active, prev));
    Ok(())
}

/// Right before the frontend closes `label`: hand focus back when the user answered
/// in it after coming from another app. `true` = focus was handed back.
#[tauri::command]
pub async fn permission_focus_release(app: AppHandle, label: String, answered: bool) -> Result<bool, String> {
    if !is_permission_label(&label) {
        return Err(NOT_PERMISSION.into());
    }
    let Some(capture) = with_captures(|c| c.take(&label)).flatten() else {
        return Ok(false);
    };
    let is_key = app.get_webview_window(&label).and_then(|w| w.is_focused().ok()).unwrap_or(false);
    let Some(pid) = hand_back_target(Some(&capture), is_key, answered) else {
        return Ok(false);
    };
    if !on_main(&app, move || native::activate(pid)).await.unwrap_or(false) {
        tracing::warn!("permission focus: could not activate pid {pid}");
        return Ok(false);
    }
    // Close only once Puppeteer is inactive, else AppKit still raises a window.
    let deadline = Instant::now() + WAIT_INACTIVE;
    while on_main(&app, native::is_active).await.unwrap_or(false) {
        if Instant::now() >= deadline {
            tracing::warn!("permission focus: still active after {WAIT_INACTIVE:?}, closing anyway");
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    Ok(true)
}

#[cfg(target_os = "macos")]
mod native {
    use objc2::{sel, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
    use objc2_foundation::NSObjectProtocol;

    /// (Puppeteer is active, frontmost app's pid). `None` off the main thread.
    pub fn focus_state() -> Option<(bool, Option<i32>)> {
        let mtm = MainThreadMarker::new()?;
        let active = NSApplication::sharedApplication(mtm).isActive();
        let front = NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier());
        Some((active, front))
    }

    pub fn is_active() -> bool {
        MainThreadMarker::new().is_some_and(|mtm| NSApplication::sharedApplication(mtm).isActive())
    }

    /// Ask `pid` to become active. `false` when it is gone or refuses.
    pub fn activate(pid: i32) -> bool {
        let Some(mtm) = MainThreadMarker::new() else { return false };
        let Some(target) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
            return false;
        };
        if target.isTerminated() {
            return false;
        }
        let app = NSApplication::sharedApplication(mtm);
        // macOS 14+ cooperative activation: the active app must yield first, else the
        // request below may be refused.
        if app.respondsToSelector(sel!(yieldActivationToApplication:)) {
            app.yieldActivationToApplication(&target);
        }
        target.activateWithOptions(NSApplicationActivationOptions(0))
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    pub fn focus_state() -> Option<(bool, Option<i32>)> {
        None
    }

    pub fn is_active() -> bool {
        false
    }

    pub fn activate(_pid: i32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(was_active: bool, prev_pid: Option<i32>, moved_in_app: bool) -> Capture {
        Capture { was_active, prev_pid, moved_in_app }
    }

    #[test]
    fn hands_focus_back_after_an_answer_from_another_app() {
        let c = capture(false, Some(42), false);
        assert_eq!(hand_back_target(Some(&c), true, true), Some(42));
    }

    #[test]
    fn keeps_todays_close_in_every_other_case() {
        assert_eq!(hand_back_target(Some(&capture(true, Some(42), false)), true, true), None, "was active");
        assert_eq!(hand_back_target(Some(&capture(false, Some(42), false)), false, true), None, "not key");
        assert_eq!(hand_back_target(Some(&capture(false, Some(42), false)), true, false), None, "not answered");
        assert_eq!(hand_back_target(Some(&capture(false, Some(42), true)), true, true), None, "moved in app");
        assert_eq!(hand_back_target(Some(&capture(false, None, false)), true, true), None, "no previous app");
        assert_eq!(hand_back_target(None, true, true), None, "no capture");
    }

    #[test]
    fn the_previous_app_is_never_ourselves_and_only_when_inactive() {
        assert_eq!(previous_app(false, Some(42), 7), Some(42));
        assert_eq!(previous_app(false, Some(7), 7), None);
        assert_eq!(previous_app(false, None, 7), None);
        assert_eq!(previous_app(true, Some(42), 7), None);
    }

    #[test]
    fn focus_on_another_puppeteer_window_marks_every_capture_moved() {
        let mut c = FocusCaptures::default();
        c.record("permission-a", false, Some(42));
        c.record("remote-permission-b", false, Some(42));
        c.on_focused("main");
        assert!(c.take("permission-a").unwrap().moved_in_app);
        assert!(c.take("remote-permission-b").unwrap().moved_in_app);
    }

    #[test]
    fn focus_moving_between_permission_windows_is_not_a_move() {
        let mut c = FocusCaptures::default();
        c.record("permission-a", false, Some(42));
        c.on_focused("remote-permission-x");
        c.on_focused("permission-a");
        assert_eq!(c.take("permission-a"), Some(capture(false, Some(42), false)));
    }

    #[test]
    fn a_new_capture_replaces_the_old_one() {
        let mut c = FocusCaptures::default();
        c.record("permission-a", false, Some(42));
        c.on_focused("main");
        c.record("permission-a", false, Some(43));
        assert_eq!(c.take("permission-a"), Some(capture(false, Some(43), false)));
    }

    #[test]
    fn take_and_forget_remove_the_capture() {
        let mut c = FocusCaptures::default();
        c.record("permission-a", true, None);
        assert_eq!(c.take("permission-a"), Some(capture(true, None, false)));
        assert_eq!(c.take("permission-a"), None);
        c.record("permission-b", false, Some(42));
        c.forget("permission-b");
        assert_eq!(c.take("permission-b"), None);
    }

    #[test]
    fn permission_labels_local_and_remote() {
        assert!(is_permission_label("permission-abc"));
        assert!(is_permission_label("remote-permission-abc"));
        assert!(!is_permission_label("main"));
        assert!(!is_permission_label("remote-desktop"));
        assert!(!is_permission_label("session-permission-abc"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn off_macos_the_native_calls_do_nothing() {
        assert_eq!(native::focus_state(), None);
        assert!(!native::is_active());
        assert!(!native::activate(42));
    }

    #[test]
    fn the_commands_are_registered_local_only_and_hooked() {
        let lib = concat!(include_str!("../lib.rs"), include_str!("../handlers.rs"));
        for name in ["permission_focus_capture", "permission_focus_release"] {
            assert!(lib.contains(&format!("permission_focus::{name},")), "{name} is not in generate_handler!");
            assert!(crate::remote::guard::is_local_only_command(name), "{name}");
            assert!(!crate::remote::guard::audited_command(name), "{name}");
        }
        assert!(lib.contains("permission_focus::on_window_focused(&label)"), "no focus hook");
        assert!(lib.contains("permission_focus::forget(&label)"), "no destroy hook");
    }
}
