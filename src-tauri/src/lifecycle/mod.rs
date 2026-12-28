//! Closing a window vs quitting the app.
//!
//! Close affects one window: the main window is hidden (never destroyed, so
//! reopening it restores its view), any other window closes, after its
//! unsaved-edit guard when it has one. Quit is a separate, app-wide flow
//! ([`request_app_quit`]): it asks the guarded windows first, then runs the
//! quit policy (`procs::quit`), which may ask the main window about running
//! work. On Windows / Linux the native close controls (title-bar ×, Alt+F4)
//! start that quit flow; closes the app starts itself never do.
//!
//! Tauri reports a native close and `Window::close()` through the same
//! `CloseRequested`, with no source. So every app-initiated close goes through
//! [`close_internal`], which leaves a short-lived *close mark* for the label
//! first; a `CloseRequested` without a mark came from the OS. The webviews close
//! windows through the `close_window` command (`core:window:allow-close` is not
//! granted), and a confirmed exit tears windows down with `destroy()`, which
//! raises no `CloseRequested` at all.
//!
//! Guarded windows (Settings, Secret Notes) register with `set_close_guard` and
//! answer [`LEAVE_CHECK_EVENT`]: for `close` they destroy themselves when the
//! user agrees, for `quit` they answer through `resolve_leave_check`. A window
//! raises itself right before it prompts, so a quit with nothing unsaved never
//! brings a minimized Settings forward.

pub mod commands;
pub mod intent;
pub mod quit_flow;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::commands::app_menu_scope::{MenuOs, MAIN_LABEL};
use crate::procs::quit as policy;
use intent::{close_action, CloseAction, CloseSource};
use quit_flow::{Answer, Begin, QuitFlow};

/// Sent to one guarded window, payload `LeaveCheck`.
pub const LEAVE_CHECK_EVENT: &str = "window:leave-check";
/// How long a close mark waits for its `CloseRequested`. The close is queued
/// on the event loop, so it normally arrives within milliseconds; a mark that
/// never got one must not turn a later native × into a plain window close.
const MARK_TTL: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
struct LeaveCheck {
    /// `"close"` (this window only) or `"quit"` (the whole app).
    purpose: &'static str,
}

/// Labels the app is closing itself, with when the close was queued.
#[derive(Debug, Default)]
pub struct CloseMarks(HashMap<String, Instant>);

impl CloseMarks {
    pub fn mark(&mut self, label: &str, now: Instant) {
        self.0.insert(label.to_string(), now);
    }

    /// Whether the close of `label` was app-initiated; consumes the mark.
    pub fn take(&mut self, label: &str, now: Instant) -> bool {
        self.0
            .remove(label)
            .is_some_and(|at| now.saturating_duration_since(at) < MARK_TTL)
    }

    pub fn forget(&mut self, label: &str) {
        self.0.remove(label);
    }
}

#[derive(Default)]
pub struct LifecycleState {
    marks: Mutex<CloseMarks>,
    /// Windows answering [`LEAVE_CHECK_EVENT`].
    guards: Mutex<BTreeSet<String>>,
    quit: Mutex<QuitFlow>,
}

/// A poisoned lock only means a panic elsewhere; the data is still usable.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `RunEvent::WindowEvent::CloseRequested` for any window. Returns whether the
/// close must be prevented.
pub fn on_close_requested(app: &AppHandle, label: &str) -> bool {
    let state = app.state::<LifecycleState>();
    let source = if lock(&state.marks).take(label, Instant::now()) {
        CloseSource::App
    } else {
        CloseSource::Native
    };
    let guarded = lock(&state.guards).contains(label);
    let exiting = policy::is_confirmed(app);
    match close_action(label, MenuOs::current(), source, exiting, guarded) {
        CloseAction::Allow => false,
        CloseAction::HideMain => {
            if let Err(e) = hide_main(app) {
                tracing::warn!(event = "hide_main_failed", error = %e);
            }
            true
        }
        CloseAction::AskGuard => {
            send_leave_check(app, label, "close");
            true
        }
        CloseAction::Quit => {
            request_app_quit(app);
            true
        }
    }
}

/// `RunEvent::WindowEvent::Destroyed`: the window can no longer answer, so a
/// quit waiting on it goes on.
pub fn on_destroyed(app: &AppHandle, label: &str) {
    let state = app.state::<LifecycleState>();
    lock(&state.marks).forget(label);
    lock(&state.guards).remove(label);
    let answer = lock(&state.quit).forget(label);
    if answer == Answer::RunPolicy {
        run_policy(app);
    }
}

/// `RunEvent::Reopen` (Dock click).
#[cfg(target_os = "macos")]
pub fn on_reopen(app: &AppHandle, has_visible_windows: bool) {
    let Some(main) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    let main_visible = main.is_visible().unwrap_or(true);
    if intent::reopen_shows_main(main_visible, has_visible_windows) {
        show_main(app);
    }
}

/// Start the app-wide quit (menu / tray Quit, a native close off macOS). Call
/// from a non-async context: the quit policy blocks on the database.
///
/// One input may arrive more than once; while a question is open (leave check
/// or the main window's quit dialog) a repeat only raises it, it never counts
/// as an answer.
pub fn request_app_quit(app: &AppHandle) {
    // A confirmed quit (cleanup or an update's handover under way) is left alone.
    if policy::is_confirmed(app) {
        return;
    }
    // Otherwise an ordinary quit never turns into an update's restart or
    // installer run, also when it only raises the open question below. If an
    // update's quit check is still running, its handover finds the slot empty
    // and exits (`handover::request`).
    policy::handover::drop_for_quit(app);
    if policy::is_pending(app) {
        show_main(app);
        return;
    }
    let state = app.state::<LifecycleState>();
    let registered: Vec<String> = lock(&state.guards).iter().cloned().collect();
    let guarded: Vec<String> = registered
        .into_iter()
        .filter(|l| app.get_webview_window(l).is_some())
        .collect();
    let begin = lock(&state.quit).begin(guarded, Instant::now(), policy::PENDING_TTL);
    match begin {
        Begin::Ignore(raise) => {
            if let Some(label) = raise {
                raise_window(app, &label);
            }
        }
        // No raise here: most guarded windows have nothing unsaved and answer
        // at once. A window that is about to prompt brings itself forward.
        Begin::Ask(labels) => {
            for label in labels {
                send_leave_check(app, &label, "quit");
            }
        }
        Begin::RunPolicy => run_policy(app),
    }
}

/// A guarded window's answer to a `quit` leave check.
pub(crate) fn answer_leave_check(app: &AppHandle, label: &str, ok: bool) {
    let answer = lock(&app.state::<LifecycleState>().quit).answer(label, ok);
    if answer == Answer::RunPolicy {
        run_policy(app);
    }
}

/// Register / unregister `label` as answering leave checks. A window that
/// stops guarding has nothing left to lose, so a quit waiting on it goes on.
pub(crate) fn set_guard(app: &AppHandle, label: &str, on: bool) {
    let state = app.state::<LifecycleState>();
    if on {
        lock(&state.guards).insert(label.to_string());
        return;
    }
    lock(&state.guards).remove(label);
    let answer = lock(&state.quit).forget(label);
    if answer == Answer::RunPolicy {
        run_policy(app);
    }
}

/// Every leave check answered yes: the quit policy decides (and may ask main).
fn run_policy(app: &AppHandle) {
    if policy::request_quit(app) {
        policy::exit_confirmed(app);
    }
}

fn send_leave_check(app: &AppHandle, label: &str, purpose: &'static str) {
    if let Err(e) = app.emit_to(label, LEAVE_CHECK_EVENT, LeaveCheck { purpose }) {
        tracing::warn!(event = "leave_check_emit_failed", label, purpose, error = %e);
    }
}

/// Close `win` as the app (not the user): its guard still runs, but the close
/// can never be taken for a native × and quit the app.
pub fn close_internal(app: &AppHandle, win: &WebviewWindow) -> Result<(), String> {
    let state = app.state::<LifecycleState>();
    lock(&state.marks).mark(win.label(), Instant::now());
    win.close().map_err(|e| {
        lock(&state.marks).forget(win.label());
        e.to_string()
    })
}

/// Hide (not close) the main window, so it keeps its view for reopening.
pub fn hide_main(app: &AppHandle) -> Result<(), String> {
    match app.get_webview_window(MAIN_LABEL) {
        Some(main) => main.hide().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

pub fn show_main(app: &AppHandle) {
    raise_window(app, MAIN_LABEL);
}

fn raise_window(app: &AppHandle, label: &str) {
    if let Some(win) = app.get_webview_window(label) {
        let _ = win.unminimize();
        if let Err(error) = win.show() {
            tracing::warn!(event = "raise_window_show_failed", label, %error);
        }
        let _ = win.set_focus();
    }
}
