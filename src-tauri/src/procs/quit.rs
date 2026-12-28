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
use super::{ps, terminate_blocking, Counts, ProcState, ProcTracker, StopTarget};
use crate::db::Db;
use crate::runs::sidecar::kill_process_group;
use crate::runs::{RunHandles, RunRegistry};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

pub const QUIT_REQUESTED_EVENT: &str = "app:quit-requested";
pub const POLICY_KEY: &str = "quit_background_policy";
/// Grace between SIGTERM and SIGKILL when quitting (the app is waiting).
pub(super) const QUIT_GRACE: Duration = Duration::from_millis(1500);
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
    if let Err(error) = main.show() {
        tracing::warn!(event = "quit_prompt_show_failed", %error);
    }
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

    // Out of the registry first, as before: a run's drain that finds its entry
    // gone ends the run as stopped, not as failed by the signal. The handles
    // live on (input open, tracker entry held) through the grace.
    let runs = take_runs(app);
    stop_plumbing(app);
    let n = stop_runs(runs, targets, QUIT_GRACE);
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

/// Stop `targets` and the taken `runs` gracefully ([`stop_gracefully`]), then
/// SIGKILL what is left of the runs and drop their handles. Never the other
/// way round: a SIGKILL first leaves the CLI no time to finish its transcript.
pub(super) fn stop_runs(runs: Vec<RunHandles>, targets: Vec<StopTarget>, grace: Duration) -> usize {
    let run_groups: Vec<u32> = runs.iter().filter_map(|h| h.pgid).collect();
    let n = stop_gracefully(targets, &run_groups, grace);
    kill_runs(runs);
    n
}

/// SIGTERM `targets` and the run sidecars' process groups `run_groups`, wait
/// up to `grace` for them to exit, then SIGKILL what is left (Windows: the Job
/// path, no grace). A run group the targets already hold is not added again.
/// The caller holds the runs' handles until it returns: that keeps their
/// group ids from being reused.
fn stop_gracefully(targets: Vec<StopTarget>, run_groups: &[u32], grace: Duration) -> usize {
    let mut pids = Vec::new();
    let mut groups = Vec::new();
    for t in targets {
        pids.extend(t.pids);
        groups.extend(t.groups);
    }
    let mut unlisted = Vec::new();
    for &g in run_groups {
        if !groups.contains(&g) {
            groups.push(g);
        }
        if !pids.iter().any(|(p, _)| *p == g) {
            unlisted.push(g);
        }
    }
    // The wait lasts while a listed pid lives, and a group is signalled only
    // then: list every member, stamped now, so the CLI gets the grace too when
    // its sidecar exits at once. Only groups their sidecar still leads (its
    // handle is held, so a zombie leader is still ours): a pid reused since is
    // never hit.
    if !unlisted.is_empty() {
        let rows = ps::snapshot().unwrap_or_default();
        unlisted.retain(|g| rows.iter().any(|r| r.pid == *g && r.pgid == *g));
        for r in rows {
            if unlisted.contains(&r.pgid) && !r.is_zombie() {
                pids.push((r.pid, r.start));
            }
        }
    }
    terminate_blocking(&pids, &groups, false, grace)
}

/// Kill every registered run sidecar (and its CLI) and the warm translate /
/// Slack / Skill eval / MCP setup sessions, so no
/// `claude` / `codex` process lingers burning API tokens. Idempotent; also run
/// on `RunEvent::Exit`.
pub fn stop_app_sidecars(app: &AppHandle) {
    kill_runs(take_runs(app));
    stop_plumbing(app);
}

/// Discard the parked warm sessions and take every run out of the registry.
fn take_runs(app: &AppHandle) -> Vec<RunHandles> {
    crate::runs::warm_idle::discard_all();
    let registry = app.state::<RunRegistry>().inner().clone();
    tauri::async_runtime::block_on(async move {
        let mut reg = registry.lock().await;
        let runs: Vec<RunHandles> = reg.drain().map(|(_, h)| h).collect();
        runs
    })
}

/// SIGKILL what is left of each run's group and its sidecar, then drop the
/// handles inside the runtime, as clearing the registry did.
fn kill_runs(runs: Vec<RunHandles>) {
    tauri::async_runtime::block_on(async move {
        for mut handles in runs {
            if let Some(pgid) = handles.pgid {
                kill_process_group(pgid);
            }
            let _ = handles.child.start_kill();
        }
    });
}

/// Shut down the warm translate / Slack / MCP setup / session-title sessions.
fn stop_plumbing(app: &AppHandle) {
    let translate = app
        .state::<crate::commands::translate::TranslateState>()
        .inner()
        .clone();
    let slack = app
        .state::<crate::slack_threads::SlackTranslateState>()
        .inner()
        .clone();
    let mcp_setup = app
        .try_state::<crate::commands::mcp_setup::McpSetupState>()
        .map(|s| s.inner().clone());
    let slash_title = app
        .try_state::<crate::runs::slash_title::SlashTitleState>()
        .map(|s| s.inner().clone());
    tauri::async_runtime::block_on(async move {
        translate.shutdown().await;
        slack.0.shutdown().await;
        if let Some(mcp_setup) = mcp_setup {
            mcp_setup.shutdown().await;
        }
        if let Some(slash_title) = slash_title {
            slash_title.shutdown().await;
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

    /// `finish` needs an AppHandle, so its order is pinned in the source: runs
    /// are SIGKILLed only inside `stop_runs`, after the grace.
    #[test]
    fn finish_stops_runs_only_through_the_graceful_path() {
        let src = include_str!("quit.rs").replace("\r\n", "\n");
        let body = &src[src.find("fn finish(").unwrap()..src.find("pub fn on_exit(").unwrap()];
        let take = body.find("let runs = take_runs(app);").expect("runs taken");
        let stop = body.find("stop_runs(runs, targets, QUIT_GRACE)").expect("runs stopped gracefully");
        assert!(take < stop);
        for early in ["kill_runs(", "stop_app_sidecars(", "kill_process_group("] {
            assert!(!body.contains(early), "`finish` must not call {early}");
        }
    }
}
