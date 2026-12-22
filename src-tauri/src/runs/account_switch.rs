//! RT-04: a Claude or Codex account switch takes effect at the next turn, even
//! when the run's sidecar is still alive.
//!
//! A sidecar runs under the login it was spawned with (`CLAUDE_CONFIG_DIR` /
//! `CODEX_HOME`) for its whole life. Normally it exits when a turn ends and the
//! next message goes through `resume_run`, which spawns one on the run's current
//! account. But a session with a background task (a backgrounded Bash, a
//! Monitor, an agent) keeps its sidecar alive between turns, and a follow-up
//! then goes to that old process — still on the old, possibly exhausted,
//! account (#23).
//!
//! So when the account changes while the process is alive:
//! - no turn in flight: the process is stopped now (its background tasks with
//!   it) and the next message resumes on the new account;
//! - a turn in flight: it is left to finish; when its `result` comes and the
//!   sidecar would otherwise stay alive, the drain stops it
//!   ([`stop_if_switched`]).

use serde::Serialize;

use crate::db::Db;
use crate::runs::{RunHandles, RunRegistry};

/// `runs.end_reason` of a session stopped to switch accounts: its `run:done`
/// then tells it apart from one the user stopped.
pub const END_REASON: &str = "account_switch";

/// The log line of a Claude session stopped here.
const NOTICE: &str =
    "[stderr] --- session stopped to switch the Claude account (background tasks included); the next message resumes on it ---\n";

/// The log line of a Codex session stopped here.
const CODEX_NOTICE: &str =
    "[stderr] --- session stopped to switch the Codex account; the next message resumes on it ---\n";

/// Which login a run's process is tied to. Explicit rather than read off the
/// handles: a Codex run on the shared `~/.codex` login has no account id at
/// all, like a Claude run on the global login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Claude,
    Codex,
}

impl Engine {
    /// The account the live process was spawned on.
    pub(crate) fn spawned_with(self, handles: &RunHandles) -> Option<&str> {
        match self {
            Engine::Claude => handles.claude_account_id.as_deref(),
            Engine::Codex => handles.codex_account_id.as_deref(),
        }
    }

    fn notice(self) -> &'static str {
        match self {
            Engine::Claude => NOTICE,
            Engine::Codex => CODEX_NOTICE,
        }
    }
}

/// What a switch did to the run's live process (`set_run_claude_account`,
/// `set_run_codex_account`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchOutcome {
    /// No live process here, or it already runs on that account.
    Applied,
    /// A turn is in flight: its process is stopped once that turn ends.
    AfterTurn,
    /// The idle process (and any background task it ran) was stopped; the
    /// next message resumes on the new account.
    Restarted,
}

/// A process spawned on `spawned_with` must be replaced to run on `account`
/// (resolved account ids; `None` = the global `~/.claude` / `~/.codex` login).
pub fn needs_respawn(spawned_with: Option<&str>, account: Option<&str>) -> bool {
    fn norm(v: Option<&str>) -> Option<&str> {
        v.map(str::trim).filter(|v| !v.is_empty())
    }
    norm(spawned_with) != norm(account)
}

/// Stop the run's live process when it runs on another account than
/// `account` and no turn is in flight. Never waits for the run to end.
pub async fn stop_idle(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    engine: Engine,
    account: Option<&str>,
) -> SwitchOutcome {
    super::warm_idle::discard_if_account(registry, run_id, account).await;
    stop_idle_scoped(db, registry, run_id, engine, account, None).await
}

/// [`stop_idle`], limited to the process of sidecar generation `only` when
/// set (a drain never stops the run's next process).
async fn stop_idle_scoped(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    engine: Engine,
    account: Option<&str>,
    only: Option<u64>,
) -> SwitchOutcome {
    let mut reg = registry.lock().await;
    let Some(handles) = reg.get(run_id).filter(|h| only.is_none_or(|g| h.generation == g)) else {
        return SwitchOutcome::Applied;
    };
    if !needs_respawn(engine.spawned_with(handles), account) {
        return SwitchOutcome::Applied;
    }
    if handles.turn_gate.busy || handles.turn_gate.stopping || !handles.turn_gate.queued.is_empty() {
        return SwitchOutcome::AfterTurn;
    }
    let Some(mut handles) = reg.remove(run_id) else {
        return SwitchOutcome::Applied;
    };
    drop(reg);
    // Written before the kill, with the registry free: the drain settles only
    // after the process is gone, then reads it, so it does not take the stop
    // for a cancel, and reports it on `run:done`.
    if let Err(e) = sqlx::query("UPDATE runs SET end_reason = ? WHERE id = ?")
        .bind(END_REASON)
        .bind(run_id)
        .execute(db)
        .await
    {
        tracing::warn!(event = "account_switch_end_reason_failed", run_id = %run_id, error = %e);
    }
    handles.log_buf.lock().await.push_str(engine.notice());
    tracing::info!(event = "account_switch_stopped_sidecar", run_id = %run_id);
    if let Some(pgid) = handles.pgid {
        crate::runs::sidecar::kill_process_group(pgid);
    }
    let _ = handles.child.kill().await;
    SwitchOutcome::Restarted
}

/// Whether the drain reports its run `cancelled`, given the `TurnGate.stopping`
/// of the registry entry it takes back at the end (`None`: removed before).
///
/// An entry removed here was not cancelled: the session was stopped only once
/// its turn was over, so the run ends as that turn did. Reported `cancelled`,
/// the webview would hold the follow-ups waiting for that turn instead of
/// sending them on the new account.
pub async fn ended_as_cancelled(db: &Db, run_id: &str, stopping: Option<bool>) -> bool {
    if let Some(stopping) = stopping {
        return stopping;
    }
    let reason: Option<String> = sqlx::query_scalar("SELECT end_reason FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| tracing::warn!(event = "account_switch_end_reason_read_failed", run_id = %run_id, error = %e))
        .ok()
        .flatten()
        .flatten();
    reason.as_deref() != Some(END_REASON)
}

/// [`stop_idle`], then wait (up to `settle`) until the drain has ended the run
/// and emitted `run:done`, so the next message sees it stopped and resumes.
pub async fn apply(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    engine: Engine,
    account: Option<&str>,
    settle: std::time::Duration,
) -> SwitchOutcome {
    let outcome = stop_idle(db, registry, run_id, engine, account).await;
    if outcome == SwitchOutcome::Restarted {
        let deadline = tokio::time::Instant::now() + settle;
        while tokio::time::Instant::now() < deadline {
            let status: Option<String> = sqlx::query_scalar("SELECT status FROM runs WHERE id = ?")
                .bind(run_id)
                .fetch_optional(db)
                .await
                .ok()
                .flatten();
            if status.as_deref() != Some("running") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // The drain's tail ends once its `run:done` is out.
        crate::runs::finishing::tail_settled(registry, run_id).await;
    }
    outcome
}

/// The drain, at the end of a turn whose sidecar stays alive: stop it when the
/// run was switched to another account of its engine meanwhile. Only the
/// drain's own sidecar `generation`.
pub async fn stop_if_switched(db: &Db, registry: &RunRegistry, run_id: &str, generation: u64) -> SwitchOutcome {
    type Row = (String, Option<String>, Option<String>, Option<String>);
    let row: Option<Row> =
        sqlx::query_as("SELECT engine, project_id, claude_account_id, codex_account_id FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    let Some((engine, project_id, claude_explicit, codex_explicit)) = row else {
        return SwitchOutcome::Applied;
    };
    // An account that cannot be resolved (deleted) is not switched to: the
    // resume would refuse it anyway, so keep the session as it is.
    let (engine, account) = match engine.as_str() {
        "claude" => {
            let Ok(account) = crate::commands::claude_accounts::resolve_runtime_account(
                db,
                project_id.as_deref(),
                claude_explicit.as_deref(),
            )
            .await
            else {
                return SwitchOutcome::Applied;
            };
            (Engine::Claude, account.map(|a| a.id))
        }
        "codex" => {
            // The same resolution resume spawns with, so both agree.
            let Ok(account) = crate::commands::runs::run_codex_account(db, project_id.as_deref(), codex_explicit.as_deref()).await else {
                return SwitchOutcome::Applied;
            };
            (Engine::Codex, account.map(|a| a.id))
        }
        _ => return SwitchOutcome::Applied,
    };
    stop_idle_scoped(db, registry, run_id, engine, account.as_deref(), Some(generation)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{RunHandles, TurnGate};
    use std::sync::Arc;
    use tokio::process::Command;
    use tokio::sync::Mutex;

    #[test]
    fn only_another_account_needs_a_new_process() {
        assert!(!needs_respawn(Some("a1"), Some("a1")));
        assert!(!needs_respawn(None, Some(" ")));
        assert!(needs_respawn(Some("a1"), Some("a2")));
        assert!(needs_respawn(Some("a1"), None));
        assert!(needs_respawn(None, Some("a2")));
    }

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')").execute(&db).await.unwrap();
        seed(&db).await;
        db
    }

    /// Two accounts per engine and the live run `r1` on Claude account `a1`.
    async fn seed(db: &Db) {
        for sql in [
            "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES
                ('a1', 'One', '/tmp/a1', 'c'), ('a2', 'Two', '/tmp/a2', 'c')",
            "INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES
                ('c1', 'One', '/tmp/c1', 0, 'c'), ('c2', 'Two', '/tmp/c2', 0, 'c')",
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, claude_account_id)
                VALUES ('r1', 'p1', 'session', 'running', 'claude', 'c', 'a1')",
        ] {
            sqlx::query(sql).execute(db).await.unwrap();
        }
    }

    /// A live run `r1` spawned on `a1` whose process (`sleep`, standing in for
    /// a sidecar kept alive by a background task) is idle unless `busy`.
    async fn live(busy: bool) -> RunRegistry {
        live_on(busy, Some("a1"), None).await
    }

    /// [`live`], spawned on the given Claude / Codex accounts.
    async fn live_on(busy: bool, claude: Option<&str>, codex: Option<&str>) -> RunRegistry {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: claude.map(Into::into),
                codex_account_id: codex.map(Into::into),
                turn_gate: TurnGate { busy, ..Default::default() },
                generation: 0,
            },
        );
        registry
    }

    async fn end_reason(db: &Db) -> Option<String> {
        sqlx::query_scalar("SELECT end_reason FROM runs WHERE id = 'r1'").fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn an_idle_process_kept_alive_by_a_background_task_is_stopped_on_a_switch() {
        let db = db().await;
        let registry = live(false).await;
        let log = registry.lock().await.get("r1").map(|h| h.log_buf.clone()).unwrap();
        // Same account: nothing happens.
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Claude, Some("a1")).await, SwitchOutcome::Applied);
        assert!(registry.lock().await.contains_key("r1"));

        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Claude, Some("a2")).await, SwitchOutcome::Restarted);
        assert!(!registry.lock().await.contains_key("r1"), "the next message must resume");
        assert_eq!(end_reason(&db).await.as_deref(), Some(END_REASON));
        assert!(log.lock().await.pending().contains("switch the Claude account"));
        // Not live any more: a second switch has nothing to stop.
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Claude, Some("a1")).await, SwitchOutcome::Applied);
    }

    #[tokio::test]
    async fn a_turn_in_flight_finishes_on_the_old_account_first() {
        let db = db().await;
        let registry = live(true).await;
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Claude, Some("a2")).await, SwitchOutcome::AfterTurn);
        assert!(registry.lock().await.contains_key("r1"));
        assert_eq!(end_reason(&db).await, None);

        // The turn ends with the sidecar still alive: the drain stops it, as
        // the run row now names the other account.
        registry.lock().await.get_mut("r1").unwrap().turn_gate.busy = false;
        sqlx::query("UPDATE runs SET claude_account_id = 'a2' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Restarted);
        assert!(!registry.lock().await.contains_key("r1"));
    }

    #[tokio::test]
    async fn the_drain_leaves_a_run_on_its_own_account_alone() {
        let db = db().await;
        let registry = live(false).await;
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Applied);
        // A Codex run has no Claude account to follow.
        sqlx::query("UPDATE runs SET engine = 'codex', claude_account_id = 'a2' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Applied);
        assert!(registry.lock().await.contains_key("r1"));
    }

    /// Turn `r1` into a Codex run on `account`.
    async fn as_codex(db: &Db, account: Option<&str>) {
        sqlx::query("UPDATE runs SET engine = 'codex', claude_account_id = NULL, codex_account_id = ? WHERE id = 'r1'")
            .bind(account)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn an_idle_codex_process_is_stopped_on_a_switch() {
        let db = db().await;
        as_codex(&db, Some("c1")).await;
        let registry = live_on(false, None, Some("c1")).await;
        let log = registry.lock().await.get("r1").map(|h| h.log_buf.clone()).unwrap();
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Codex, Some("c1")).await, SwitchOutcome::Applied);
        assert!(registry.lock().await.contains_key("r1"));

        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Codex, Some("c2")).await, SwitchOutcome::Restarted);
        assert!(!registry.lock().await.contains_key("r1"), "the next message must resume");
        assert_eq!(end_reason(&db).await.as_deref(), Some(END_REASON));
        assert!(log.lock().await.pending().contains("switch the Codex account"));

        // Back to the shared `~/.codex` login is a switch too.
        let registry = live_on(false, None, Some("c1")).await;
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Codex, None).await, SwitchOutcome::Restarted);
        assert!(!registry.lock().await.contains_key("r1"));
    }

    #[tokio::test]
    async fn a_codex_turn_in_flight_is_stopped_once_it_ends() {
        let db = db().await;
        as_codex(&db, Some("c1")).await;
        let registry = live_on(true, None, Some("c1")).await;
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Codex, Some("c2")).await, SwitchOutcome::AfterTurn);
        assert!(registry.lock().await.contains_key("r1"));
        assert_eq!(end_reason(&db).await, None);

        registry.lock().await.get_mut("r1").unwrap().turn_gate.busy = false;
        sqlx::query("UPDATE runs SET codex_account_id = 'c2' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Restarted);
        assert!(!registry.lock().await.contains_key("r1"));
    }

    #[tokio::test]
    async fn the_drain_leaves_a_codex_run_on_its_own_account_alone() {
        let db = db().await;
        as_codex(&db, Some("c1")).await;
        let registry = live_on(false, None, Some("c1")).await;
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Applied);
        // An id that no longer resolves is not switched to: resume would refuse
        // it. (The foreign key nulls it on a delete; an id left from before
        // that, or written with keys off, still reaches here.)
        sqlx::query("PRAGMA foreign_keys = OFF").execute(&db).await.unwrap();
        sqlx::query("UPDATE runs SET codex_account_id = 'gone' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Applied);
        assert!(registry.lock().await.contains_key("r1"));
    }

    #[tokio::test]
    async fn a_default_swap_leaves_a_live_codex_run_alone() {
        // AU-25: the auto-balancer moves the default, never a live run.
        let db = db().await;
        as_codex(&db, Some("c1")).await;
        for q in [
            "UPDATE codex_accounts SET status = 'ready', is_default = (id = 'c1')",
            "INSERT INTO settings (key, value) VALUES ('codex_auto_balance', 'true')",
        ] {
            sqlx::query(q).execute(&db).await.unwrap();
        }
        // c1 at 60 %, c2 never ran (0 %).
        let rl = serde_json::json!({ "primary": { "usedPercent": 60, "windowDurationMins": 300 } });
        assert!(crate::commands::codex_sessions::persist_codex_plan_usage(&db, "plan_usage_codex:c1", &rl).await);
        let registry = live_on(false, None, Some("c1")).await;
        use crate::commands::account_balance::{evaluate_with, BalanceEngine, EngineGuard};
        let swapped = evaluate_with(&db, &EngineGuard::default(), BalanceEngine::Codex, chrono::Utc::now()).await.unwrap();
        assert_eq!(swapped.as_deref(), Some("c2"));

        assert_eq!(stop_if_switched(&db, &registry, "r1", 0).await, SwitchOutcome::Applied);
        assert!(registry.lock().await.contains_key("r1"));
        let account: Option<String> = sqlx::query_scalar("SELECT codex_account_id FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
        assert_eq!(account.as_deref(), Some("c1"));
        assert_eq!(end_reason(&db).await, None);
    }

    #[tokio::test]
    async fn apply_returns_once_the_run_has_ended() {
        let db = db().await;
        let registry = live(false).await;
        // No drain here: the row stands for one that already wrote the end.
        sqlx::query("UPDATE runs SET status = 'cancelled' WHERE id = 'r1'").execute(&db).await.unwrap();
        let started = std::time::Instant::now();
        let out = apply(&db, &registry, "r1", Engine::Claude, Some("a2"), std::time::Duration::from_secs(5)).await;
        assert_eq!(out, SwitchOutcome::Restarted);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    /// A busy database during the switch's `end_reason` write: the entry is
    /// already gone and the registry is free, so other runs go on.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_account_switch_stop_leaves_the_registry_free_during_its_write() {
        let mut busy = crate::runs::busy_db_tests::busy_db(std::time::Duration::from_secs(5)).await;
        seed(&busy.db).await;
        let registry = live(false).await;
        busy.hold().await;
        let stopping = tokio::spawn({
            let (db, registry) = (busy.db.clone(), registry.clone());
            async move { stop_idle(&db, &registry, "r1", Engine::Claude, Some("a2")).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let reg = tokio::time::timeout(std::time::Duration::from_millis(300), registry.lock()).await;
        assert!(reg.as_ref().is_ok_and(|reg| !reg.contains_key("r1")), "free, the entry already gone");
        drop(reg);
        assert!(!stopping.is_finished(), "the write waits on the database");
        busy.release().await;
        let out = tokio::time::timeout(std::time::Duration::from_secs(5), stopping).await.expect("stopped").unwrap();
        assert_eq!(out, SwitchOutcome::Restarted);
        assert_eq!(end_reason(&busy.db).await.as_deref(), Some(END_REASON));
    }

    /// `apply` returns only once the drain's tail is over (its `run:done`
    /// out), not when the registry lock is free.
    #[tokio::test]
    async fn the_switch_barrier_waits_for_the_tail() {
        let db = db().await;
        let registry = live(false).await;
        sqlx::query("UPDATE runs SET status = 'cancelled' WHERE id = 'r1'").execute(&db).await.unwrap();
        let tail = crate::runs::finishing::begin(&registry, "r1", 0).await;
        {
            let _reg = registry.lock().await;
            tail.enter_tail();
        }
        let applying = tokio::spawn({
            let (db, registry) = (db.clone(), registry.clone());
            async move { apply(&db, &registry, "r1", Engine::Claude, Some("a2"), std::time::Duration::from_secs(5)).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!applying.is_finished(), "waits for the tail");
        drop(tail);
        let out = tokio::time::timeout(std::time::Duration::from_millis(500), applying).await.expect("woken").unwrap();
        assert_eq!(out, SwitchOutcome::Restarted);

        let src = include_str!("account_switch.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub async fn apply(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains("crate::runs::finishing::tail_settled(registry, run_id).await;"));
        assert!(!body.contains("drop(registry.lock().await)"));
    }

    #[tokio::test]
    async fn a_session_stopped_to_switch_accounts_ends_as_its_turn_did() {
        let db = db().await;
        let registry = live(false).await;
        // The drain still finds the entry: cancelled only by a Stop.
        assert!(!ended_as_cancelled(&db, "r1", Some(false)).await);
        assert!(ended_as_cancelled(&db, "r1", Some(true)).await);
        // Removed by a cancel: no reason written.
        assert!(ended_as_cancelled(&db, "r1", None).await);
        // Removed to switch accounts once the turn was over: not a cancel, so
        // what waits for the turn's end goes out on the new account.
        assert_eq!(stop_idle(&db, &registry, "r1", Engine::Claude, Some("a2")).await, SwitchOutcome::Restarted);
        assert!(!ended_as_cancelled(&db, "r1", None).await);
        // Another stop of the system (the quota threshold) stays a cancel.
        sqlx::query("UPDATE runs SET end_reason = 'quota' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert!(ended_as_cancelled(&db, "r1", None).await);
    }

    /// An older drain's turn end does not stop the run's next process, even
    /// when the row names another account.
    #[tokio::test]
    async fn the_drain_leaves_another_generations_process_alone() {
        let db = db().await;
        let registry = live(false).await;
        registry.lock().await.get_mut("r1").unwrap().generation = 51;
        sqlx::query("UPDATE runs SET claude_account_id = 'a2' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(stop_if_switched(&db, &registry, "r1", 50).await, SwitchOutcome::Applied);
        let mut reg = registry.lock().await;
        let next = reg.get_mut("r1").expect("still registered");
        assert!(next.child.try_wait().unwrap().is_none(), "not killed");
        drop(reg);
        assert_eq!(end_reason(&db).await, None);
    }
}
