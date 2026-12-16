//! Quit, then hand over instead of exiting: an update's restart (POSIX) or its installer
//! (Windows). Declared inside `quit.rs` so it reads [`QuitState`] without widening it.
//!
//! [`request_handover`] stores the handover and asks the quit question exactly like a quit.
//! The handover runs only after the cleanup: at once when no question is needed, or when the
//! user accepts it ([`run_stored`] from `resolve_quit`, after `finish`). Cancel and every
//! ordinary quit drop it, so a plain quit never restarts the app or runs an installer. A
//! question that is lost (the webview reloaded) never answers: [`clear_stale`] drops its
//! handover so the next request asks again.

use super::QuitState;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// What runs instead of the exit once the quit is confirmed.
pub type Handover = Box<dyn FnOnce(&AppHandle) + Send>;

/// At most one stored handover; a newer one replaces it.
pub struct Slot<H>(Mutex<Option<Stored<H>>>);

struct Stored<H> {
    h: H,
    /// It waits for an open question's answer. Until then the quit check is still running,
    /// and the question not being pending yet must not read as a lost one.
    asked: bool,
}

impl<H> Default for Slot<H> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<H> Slot<H> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Stored<H>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn store(&self, h: H) {
        *self.lock() = Some(Stored { h, asked: false });
    }

    fn mark_asked(&self) {
        if let Some(stored) = self.lock().as_mut() {
            stored.asked = true;
        }
    }

    pub(super) fn take(&self) -> Option<H> {
        self.lock().take().map(|s| s.h)
    }

    fn take_asked(&self) -> Option<H> {
        let mut slot = self.lock();
        if !slot.as_ref().is_some_and(|s| s.asked) {
            return None;
        }
        slot.take().map(|s| s.h)
    }

    pub(super) fn clear(&self) {
        self.take();
    }
}

/// The protocol, over the quit question's answers. A question already open keeps the new
/// handover for its answer and never force-quits (a second click cannot skip consent).
/// Otherwise `ask` runs the quit check: `true` means the cleanup is done, so the handover
/// runs now; `false` means the question is open and its answer decides. An ordinary quit that
/// came in while the check was still running (not yet confirmed) dropped the handover; the
/// cleanup is done, so `exit` quits instead (that quit may still wait on a leave check, and
/// nothing else would exit a confirmed quit).
fn request<H>(
    slot: &Slot<H>,
    pending: bool,
    h: H,
    ask: impl FnOnce() -> bool,
    run: impl FnOnce(H),
    exit: impl FnOnce(),
) -> bool {
    slot.store(h);
    if pending || !ask() {
        slot.mark_asked();
        return false;
    }
    match slot.take() {
        Some(h) => run(h),
        None => exit(),
    }
    true
}

/// Quit with the usual question and cleanup, then run `h` instead of exiting. `true`: the
/// cleanup is done and `h` ran (or the app exits, see [`request`]). `false`: the main window
/// asks; accepting runs it, cancelling drops it. Blocking (the quit check reads the DB with
/// `block_on`): call it from `spawn_blocking`.
pub fn request_handover(app: &AppHandle, h: Handover) -> bool {
    let qs = app.state::<QuitState>();
    request(&qs.handover, qs.is_pending(), h, || super::ask(app), |h| h(app), || super::exit_confirmed(app))
}

/// Drop a stored handover whose question was lost: asked, no longer pending (the webview
/// reloaded, or nobody answered in time), and the quit not confirmed (no cleanup or handover
/// under way). Its answer can never come, and whatever it holds (the staged package) would
/// stay held until the app quits. `true` when one was dropped.
pub fn clear_stale(app: &AppHandle) -> bool {
    // Dropped here, outside the slot's lock.
    take_stale(&app.state::<QuitState>()).is_some()
}

fn take_stale(qs: &QuitState) -> Option<Handover> {
    if qs.is_pending() || qs.confirmed.load(Ordering::SeqCst) {
        return None;
    }
    qs.handover.take_asked()
}

/// An ordinary quit request (menu / tray Quit, a native close) drops a stored handover, also
/// when it only raises the open question: the answer then quits instead of handing over. The
/// question stays open and nothing is confirmed, so a repeat never counts as consent. Call it
/// only while the quit is not confirmed: a confirmed handover is already under way.
pub fn drop_for_quit(app: &AppHandle) {
    drop_stored(&app.state::<QuitState>());
}

fn drop_stored(qs: &QuitState) {
    qs.handover.clear();
}

/// After an accepted question's cleanup: run the stored handover, if any. `true` when one
/// ran; the caller then skips its own exit.
pub(super) async fn run_stored(app: &AppHandle) -> bool {
    let Some(h) = app.state::<QuitState>().handover.take() else {
        return false;
    };
    let app = app.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || h(&app)).await {
        tracing::error!(event = "quit_handover_failed", error = %e);
    }
    true
}

/// The handover failed after the cleanup (the Windows installer did not start): the app
/// keeps running, so a later quit asks again.
pub fn reopen_after_failed_handover(app: &AppHandle) {
    reopen(&app.state::<QuitState>());
}

fn reopen(qs: &QuitState) {
    qs.confirmed.store(false, Ordering::SeqCst);
}

#[cfg(test)]
#[path = "quit_handover_tests.rs"]
mod tests;
