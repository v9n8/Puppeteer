//! Quitting with work still running.
//!
//! Every user quit (Cmd+Q, menu and tray Quit, a native close on Windows /
//! Linux) goes through `lifecycle::request_app_quit`, which ends in
//! [`request_quit`]; an update's restart or installer goes through
//! [`handover::request_handover`]. Both end in the same check: with nothing
//! but app plumbing running it quits at once. Otherwise, depending on the
//! `quit_background_policy` setting, it stops everything, keeps the
//! leftovers, or asks the main window
//! (`app:quit-requested`), which answers through [`resolve_quit`]. Asking again
//! while the question is open only waits for that answer: one input can be
//! delivered twice, and the repeat must not count as consent to stop work. A
//! hung webview is left through macOS Dock Quit ([`on_exit`]) or the OS.

use super::commands::{snapshot, BgEntry};
use super::{ps, terminate_blocking, Counts, ProcState, ProcTracker};
use crate::db::Db;
use crate::runs::sidecar::kill_process_group;
use crate::runs::RunRegistry;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

pub const QUIT_REQUESTED_EVENT: &str = "app:quit-requested";
pub const POLICY_KEY: &str = "quit_background_policy";
/// Grace between SIGTERM and SIGKILL when quitting (the app is waiting).
const QUIT_GRACE: Duration = Duration::from_millis(1500);
/// How long an unanswered question counts as open. A quit request inside this
/// window waits for the answer; after it (e.g. the webview reloaded and lost
/// the dialog) the question is asked again.
pub(crate) const PENDING_TTL: Duration = Duration::from_secs(60);

#[path = "quit_handover.rs"]
pub mod handover;

#[derive(Default)]
pub struct QuitState {
    /// When the main window was asked, if it has not answered yet.
    pending: Mutex<Option<Instant>>,
    /// Cleanup done; the next exit request goes through.
    confirmed: AtomicBool,
    /// Runs instead of the exit once the quit is confirmed ([`handover`]).
    handover: handover::Slot<handover::Handover>,
}

impl QuitState {
    fn is_pending(&self) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|at| at.elapsed() < PENDING_TTL)
    }

    fn set_pending(&self, on: bool) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = on.then(Instant::now);
    }
}

/// What a quit request may do, given the quit state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Cleanup is done: let the exit through.
    Proceed,
    /// The main window was asked and has not answered: wait for it.
    Waiting,
    /// Look at the running work and the policy.
    Evaluate,
}

fn gate(confirmed: bool, pending: bool) -> Gate {
    if confirmed {
        Gate::Proceed
    } else if pending {
        Gate::Waiting
    } else {
        Gate::Evaluate
    }
}

/// Whether the main window's quit question is open.
pub fn is_pending(app: &AppHandle) -> bool {
    app.state::<QuitState>().is_pending()
}

/// Whether the quit is confirmed (cleanup done, the exit under way).
pub fn is_confirmed(app: &AppHandle) -> bool {
    app.state::<QuitState>().confirmed.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitAction {
    /// Stop every tracked process.
    StopAll,
    /// Stop runs and app plumbing; leave leftover / orphan processes running
    /// (they are listed as orphans at the next launch).
    KeepLeftovers,
}

impl QuitAction {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "stop_all" => Some(Self::StopAll),
            "keep_leftovers" => Some(Self::KeepLeftovers),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct QuitRequest {
    counts: Counts,
    entries: Vec<BgEntry>,
}

/// The entries that warrant a quit question: not app plumbing, and not a warm
/// sidecar kept for a done session's next message (`runs::warm_idle`).
pub(crate) fn user_work(entries: Vec<BgEntry>) -> Vec<BgEntry> {
    entries
        .into_iter()
        .filter(|e| !e.infra && !e.run_id.as_deref().is_some_and(crate::runs::warm_idle::is_parked_run))
        .collect()
}

/// Decide whether the app may exit now. `true`: cleanup is done, let the exit
/// proceed. `false`: the caller must prevent it; the main window was asked (now
/// or by an earlier request) and will answer via [`resolve_quit`].
pub fn request_quit(app: &AppHandle) -> bool {
    // An ordinary quit never turns into an update's restart or installer run.
    app.state::<QuitState>().handover.clear();
    ask(app)
}

/// [`request_quit`] keeping a stored handover.
fn ask(app: &AppHandle) -> bool {
    let qs = app.state::<QuitState>();
    match gate(qs.confirmed.load(Ordering::SeqCst), qs.is_pending()) {
        Gate::Proceed => return true,
        Gate::Waiting => return false,
        Gate::Evaluate => {}
    }
    let tracker = app.state::<ProcTracker>().inner().clone();
    let db = app.state::<Db>().inner().clone();
    let registry = app.state::<RunRegistry>().inner().clone();
    let (snap, live_runs, policy) = tauri::async_runtime::block_on(async {
        let snap = snapshot(app, &tracker, &db).await;
        let live_runs = registry.lock().await.len();
        let policy: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(POLICY_KEY)
            .fetch_optional(&db)
            .await
            .ok()
            .flatten();
        (snap, live_runs, policy)
    });
    // Only user work warrants a question: live runs, and whatever runs (or a
    // previous session) left behind. App plumbing is always stopped silently.
    let entries = user_work(snap.entries);
    let count = |state: ProcState| entries.iter().filter(|e| e.state == state).count();
    let counts = Counts {
        active: count(ProcState::Active).max(live_runs),
        leftover: count(ProcState::Leftover),
        orphan: count(ProcState::Orphan),
        total_processes: entries.iter().map(|e| e.processes.len()).sum(),
    };
    if counts.active == 0 && counts.leftover == 0 && counts.orphan == 0 {
        finish(app, QuitAction::KeepLeftovers);
        return true;
    }
    if let Some(action) = policy.as_deref().and_then(QuitAction::parse) {
        finish(app, action);
        return true;
    }
    let Some(main) = app.get_webview_window("main") else {
        finish(app, QuitAction::StopAll);
        return true;
    };
    qs.set_pending(true);
    let _ = main.unminimize();
    let _ = main.show();
    let _ = main.set_focus();
    if main
        .emit(QUIT_REQUESTED_EVENT, QuitRequest { counts, entries })
        .is_err()
    {
        qs.set_pending(false);
        finish(app, QuitAction::StopAll);
        return true;
    }
    false
}

/// The main window's answer to [`QUIT_REQUESTED_EVENT`].
#[tauri::command]
pub async fn resolve_quit(
    app: AppHandle,
    db: State<'_, Db>,
    action: String,
    remember: Option<bool>,
) -> Result<(), String> {
    let qs = app.state::<QuitState>();
    if action == "cancel" {
        qs.set_pending(false);
        qs.handover.clear();
        return Ok(());
    }
    let parsed =
        QuitAction::parse(&action).ok_or_else(|| format!("Unknown quit action '{action}'"))?;
    if remember.unwrap_or(false) {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(POLICY_KEY)
            .bind(&action)
            .execute(db.inner())
            .await
            .map_err(|e| e.to_string())?;
    }
    let app2 = app.clone();
    tokio::task::spawn_blocking(move || finish(&app2, parsed))
        .await
        .map_err(|e| e.to_string())?;
    if handover::run_stored(&app).await {
        return Ok(());
    }
    exit_confirmed(&app);
    Ok(())
}

/// Exit after a confirmed quit. The other windows are destroyed, not closed:
/// `destroy()` raises no `CloseRequested`, so neither a window's unsaved-edit
/// guard nor the Windows / Linux "native close quits" rule can loop back into
/// the quit. The exit request then passes because the quit is confirmed.
pub fn exit_confirmed(app: &AppHandle) {
    for (label, win) in app.webview_windows() {
        if label != "main" {
            let _ = win.destroy();
        }
    }
    app.exit(0);
}

/// Run the cleanup for `action` (once) and mark the quit confirmed.
fn finish(app: &AppHandle, action: QuitAction) {
    let qs = app.state::<QuitState>();
    if qs.confirmed.swap(true, Ordering::SeqCst) {
        return;
    }
    qs.set_pending(false);

    let tracker = app.state::<ProcTracker>().inner().clone();
    if let Some(rows) = ps::snapshot() {
        tracker.apply_sample(&rows);
    }
    // Decide before the sidecars are stopped: stopping releases the active
    // entries, which would make them look like leftovers.
    let targets: Vec<_> = tracker
        .targets(None)
        .into_iter()
        .filter(|t| action == QuitAction::StopAll || t.state == ProcState::Active)
        .collect();

    stop_app_sidecars(app);

    let mut pids = Vec::new();
    let mut groups = Vec::new();
    for t in targets {
        pids.extend(t.pids);
        groups.extend(t.groups);
    }
    let n = terminate_blocking(&pids, &groups, false, QUIT_GRACE);
    tracing::info!(event = "quit_cleanup", action = ?action, processes = n);
    if let Some(rows) = ps::snapshot() {
        tracker.apply_sample(&rows);
    }
    tracker.persist_now();
}

/// `RunEvent::Exit`. The question could not be asked when the exit did not go
/// through [`request_quit`] — macOS Dock "Quit", logout / shutdown (they send
/// `terminate:`, which cannot be prevented). Apply the saved policy; for "ask"
/// keep the leftovers (nobody consented to stopping them) — sessions and app
/// plumbing are still stopped, and the leftovers show as orphans next launch.
pub fn on_exit(app: &AppHandle) {
    if app.state::<QuitState>().confirmed.load(Ordering::SeqCst) {
        stop_app_sidecars(app);
        return;
    }
    let db = app.state::<Db>().inner().clone();
    let policy: Option<String> = tauri::async_runtime::block_on(async move {
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(POLICY_KEY)
            .fetch_optional(&db)
            .await
            .ok()
            .flatten()
    });
    let action = policy
        .as_deref()
        .and_then(QuitAction::parse)
        .unwrap_or(QuitAction::KeepLeftovers);
    finish(app, action);
}

/// Kill every registered run sidecar (and its CLI) and the warm translate /
/// Slack / Skill eval / handoff summary / MCP setup sessions, so no
/// `claude` / `codex` process lingers burning API tokens. Idempotent; also run
/// on `RunEvent::Exit`.
pub fn stop_app_sidecars(app: &AppHandle) {
    crate::runs::warm_idle::discard_all();
    let registry = app.state::<RunRegistry>().inner().clone();
    tauri::async_runtime::block_on(async move {
        let mut reg = registry.lock().await;
        for (_, handles) in reg.iter_mut() {
            if let Some(pgid) = handles.pgid {
                kill_process_group(pgid);
            }
            let _ = handles.child.start_kill();
        }
        reg.clear();
    });
    let translate = app
        .state::<crate::commands::translate::TranslateState>()
        .inner()
        .clone();
    let slack = app
        .state::<crate::slack_threads::SlackTranslateState>()
        .inner()
        .clone();
    let handoff = app
        .try_state::<crate::runs::handoff::HandoffState>()
        .map(|s| s.inner().clone());
    let mcp_setup = app
        .try_state::<crate::commands::mcp_setup::McpSetupState>()
        .map(|s| s.inner().clone());
    let slash_title = app
        .try_state::<crate::runs::slash_title::SlashTitleState>()
        .map(|s| s.inner().clone());
    let commit_message = app
        .try_state::<crate::runs::commit_message::CommitMessageState>()
        .map(|s| s.inner().clone());
    tauri::async_runtime::block_on(async move {
        translate.shutdown().await;
        slack.0.shutdown().await;
        if let Some(handoff) = handoff {
            handoff.shutdown().await;
        }
        if let Some(mcp_setup) = mcp_setup {
            mcp_setup.shutdown().await;
        }
        if let Some(slash_title) = slash_title {
            slash_title.shutdown().await;
        }
        if let Some(commit_message) = commit_message {
            commit_message.shutdown().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmed_quit_proceeds() {
        assert_eq!(gate(true, false), Gate::Proceed);
        assert_eq!(gate(true, true), Gate::Proceed);
    }

    #[test]
    fn a_pending_question_never_proceeds() {
        // A repeat of the same input while main is asking must not act as consent.
        assert_eq!(gate(false, true), Gate::Waiting);
    }

    #[test]
    fn nothing_open_evaluates_the_work() {
        assert_eq!(gate(false, false), Gate::Evaluate);
    }
}
