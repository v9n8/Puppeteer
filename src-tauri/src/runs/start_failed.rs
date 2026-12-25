//! A start or resume marks the run `running` before it spawns the sidecar. A
//! step that fails in between (a wrong `node_path`, a spawn error, the broker,
//! MCP assembly) returned the error but left the row `running` with nothing
//! left to finish it: the composer stayed locked until the next launch's
//! `reconcile_interrupted_runs`. [`arm`] guards that window.
//!
//! The run ends `failed` with no `end_reason` (the UI already reads that pair),
//! or `cancelled` when a Stop reached the launch first (`launch_cancel`).
//! The guard also holds the run's claim (`claim`) until the row is settled.

use std::collections::HashMap;

use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::runs::claim::RunClaim;
use crate::runs::{finishing, RunHandles, RunRegistry};

/// Armed right after the `running` UPDATE and held to the end of the start.
/// Dropping it on any return (or a panic) marks the run failed unless its
/// sidecar made it into the registry.
pub(crate) struct StartGuard {
    app: AppHandle,
    db: Db,
    registry: RunRegistry,
    run_id: String,
    /// After the `started_at` this start wrote. The guard lives through the
    /// start's tail (the workspace snapshot), when the sidecar may already have
    /// died, its drain ended the turn and a resume marked a newer one running
    /// (a later `started_at`): that turn is not this guard's to fail.
    armed_at: String,
    /// A session draft's first start: a failure gives the draft back instead.
    draft: Option<DraftSelection>,
    /// Released with a registered run (its entry refuses the next claim), or
    /// once the `failed` flip has landed: a retry right after the error must
    /// not read the half-failed `running` row and be refused.
    claim: Option<RunClaim>,
}

#[derive(Default)]
pub(crate) struct DraftSelection {
    pub engine: Option<String>,
    pub model: Option<String>,
    pub claude_account_id: Option<String>,
    pub codex_account_id: Option<String>,
}

/// `draft`: the first start of a session that never ran (see [`restore_draft`]).
pub(crate) fn arm(app: &AppHandle, db: &Db, registry: &RunRegistry, run_id: &str, draft: Option<DraftSelection>, claim: RunClaim) -> StartGuard {
    let armed_at = chrono::Utc::now().to_rfc3339();
    let (app, db, registry, run_id) = (app.clone(), db.clone(), registry.clone(), run_id.to_string());
    StartGuard { app, db, registry, run_id, armed_at, draft, claim: Some(claim) }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        // The common case, a run that started: nothing to do, no task spawned.
        if self.registry.try_lock().is_ok_and(|reg| reg.contains_key(&self.run_id)) {
            return;
        }
        let (app, db, registry) = (self.app.clone(), self.db.clone(), self.registry.clone());
        let (run_id, armed_at) = (std::mem::take(&mut self.run_id), std::mem::take(&mut self.armed_at));
        // A Stop reached this launch: its row ends as the Stop said, not failed.
        let status = if self.claim.as_ref().is_some_and(RunClaim::cancelled) { "cancelled" } else { "failed" };
        let claim = self.claim.take();
        let draft = self.draft.take();
        tauri::async_runtime::spawn(async move {
            if let Some(draft) = draft.filter(|_| status == "failed") {
                restore_draft(&app, &db, &registry, &run_id, &armed_at, &draft).await;
            } else {
                mark_start_failed(&app, &db, &registry, &run_id, &armed_at, status).await;
            }
            drop(claim);
        });
    }
}

/// Marks a run that never reached the registry `status` (`failed`, or
/// `cancelled` for a stopped launch) and tells the UI the way a finished turn
/// does (`run:done`). A registered run is left to its drain.
pub(crate) async fn mark_start_failed(app: &AppHandle, db: &Db, registry: &RunRegistry, run_id: &str, armed_at: &str, status: &'static str) {
    // No registry lock across the write: this start's claim, released only
    // after this returns (`StartGuard::drop`), keeps a resume sent right after
    // the error (and its `run:activated`) after this `run:done`.
    if left_to_its_drain(&*registry.lock().await, run_id, armed_at) {
        return;
    }
    let Some((role, side_of)) = flip(db, run_id, armed_at, status).await else {
        return;
    };
    tracing::warn!(event = "run_start_failed", run_id = %run_id, status);
    // No drain ran, so no exit signal: a `session_wait` on this worker hears it here.
    if let Some(cst) = app.try_state::<crate::conductor::ConductorState>() {
        cst.signal_status_change();
    }
    crate::runs::unread::mark_finished_unread(app, db, run_id).await;
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.to_string(),
            status: status.to_string(),
            worker: crate::runs::sidecar::skips_finish_push(role.as_deref(), side_of.as_deref()),
            end_reason: None,
        });
    }
    let _ = app.emit(&format!("run:done:{run_id}"), serde_json::json!({ "run_id": run_id, "status": status }));
}

/// A session draft whose first start failed before its sidecar registered is a
/// draft again (`fetched`, no start time): nothing ran, so its engine, account
/// and model stay open to change (`commands::runs::session_selection`). A run
/// that ran before keeps its engine through a failed retry ([`mark_start_failed`]).
async fn restore_draft(app: &AppHandle, db: &Db, registry: &RunRegistry, run_id: &str, armed_at: &str, draft: &DraftSelection) {
    if left_to_its_drain(&*registry.lock().await, run_id, armed_at) || !unstart(db, run_id, armed_at, draft).await {
        return;
    }
    tracing::warn!(event = "run_first_start_failed", run_id = %run_id);
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.to_string(),
            status: "fetched".to_string(),
            worker: false,
            end_reason: None,
        });
    }
    let _ = app.emit(&format!("run:done:{run_id}"), serde_json::json!({ "run_id": run_id, "status": "fetched" }));
}

/// `running` → `fetched` without the start time this start wrote; false when
/// the row was left alone (a newer turn, or not running).
async fn unstart(db: &Db, run_id: &str, armed_at: &str, draft: &DraftSelection) -> bool {
    sqlx::query(
        "UPDATE runs SET status = 'fetched', started_at = NULL, finished_at = NULL, engine = ?, model = ?, \
         claude_account_id = ?, codex_account_id = ? WHERE id = ? AND status = 'running' \
         AND (started_at IS NULL OR started_at <= ?)",
    )
    .bind(&draft.engine)
    .bind(&draft.model)
    .bind(&draft.claude_account_id)
    .bind(&draft.codex_account_id)
    .bind(run_id)
    .bind(armed_at)
    .execute(db)
    .await
    .map_err(|e| tracing::warn!(event = "run_draft_restore_failed", run_id = %run_id, error = %e))
    .is_ok_and(|r| r.rows_affected() > 0)
}

/// The run's sidecar made it into the registry, so its drain ends the turn:
/// still registered, still draining (a Stop removed the entry), or its final
/// write parked for the retry (`finishing`). A write parked by an older
/// turn's drain (guarded before this start) is not this start's.
fn left_to_its_drain(reg: &HashMap<String, RunHandles>, run_id: &str, armed_at: &str) -> bool {
    reg.contains_key(run_id)
        || finishing::drain_alive(reg, run_id)
        || finishing::pending(reg, run_id).is_some_and(|(_, w)| w.guard_at.as_str() > armed_at)
}

/// `running` → `status` for a run whose turn started by `armed_at` (both
/// RFC 3339 UTC from chrono, so they compare as text). Returns the run's
/// role when the row changed, None when it was left alone.
async fn flip(db: &Db, run_id: &str, armed_at: &str, status: &str) -> Option<(Option<String>, Option<String>)> {
    sqlx::query_as(
        "UPDATE runs SET status = ?, finished_at = ? WHERE id = ? AND status = 'running' \
         AND (started_at IS NULL OR started_at <= ?) RETURNING role, side_of_run_id",
    )
    .bind(status)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(run_id)
    .bind(armed_at)
    .fetch_optional(db)
    .await
    .map_err(|e| tracing::warn!(event = "run_start_failed_write_failed", run_id = %run_id, error = %e))
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db_with_run(status: &str) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, status, role, created_at) VALUES ('r1', 'p1', 'session', ?, 'worker', 'c')")
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn status_of(db: &Db) -> (String, Option<String>, Option<String>) {
        sqlx::query_as("SELECT status, finished_at, end_reason FROM runs WHERE id = 'r1'")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_running_run_never_registered_fails() {
        let db = db_with_run("running").await;
        let role = flip(&db, "r1", &now(), "failed").await;
        assert_eq!(role, Some((Some("worker".to_string()), None)));
        let (status, finished_at, end_reason) = status_of(&db).await;
        assert_eq!(status, "failed");
        assert!(finished_at.is_some());
        assert_eq!(end_reason, None, "no new end_reason (K7)");
    }

    fn now() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    #[tokio::test]
    async fn a_turn_started_by_the_guarded_start_fails() {
        let db = db_with_run("running").await;
        sqlx::query("UPDATE runs SET started_at = ? WHERE id = 'r1'").bind(now()).execute(&db).await.unwrap();
        assert!(flip(&db, "r1", &now(), "failed").await.is_some());
        assert_eq!(status_of(&db).await.0, "failed");
    }

    /// The start's sidecar died during its tail, its drain ended the turn and
    /// a resume already marked a newer turn running: the old guard leaves it.
    #[tokio::test]
    async fn a_newer_turn_started_after_the_guard_is_left_alone() {
        let db = db_with_run("running").await;
        let armed_at = now();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        sqlx::query("UPDATE runs SET started_at = ? WHERE id = 'r1'").bind(now()).execute(&db).await.unwrap();
        assert_eq!(flip(&db, "r1", &armed_at, "failed").await, None);
        assert_eq!(status_of(&db).await.0, "running");
    }

    #[tokio::test]
    async fn a_run_not_running_is_left_alone() {
        for status in ["done", "failed", "cancelled", "fetched"] {
            let db = db_with_run(status).await;
            assert_eq!(flip(&db, "r1", &now(), "failed").await, None);
            assert_eq!(status_of(&db).await.0, status);
        }
    }

    /// The check takes the registry lock, the write runs after it: a held
    /// database never stalls the other runs. `mark_start_failed` needs an
    /// AppHandle, so its body is checked to be exactly that sequence.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_start_leaves_the_registry_free_during_its_write() {
        let src = include_str!("start_failed.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub(crate) async fn mark_start_failed(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let check = body.find("if left_to_its_drain(&*registry.lock().await, run_id, armed_at) {").expect("the check");
        let write = body.find("let Some((role, side_of)) = flip(db, run_id, armed_at, status).await else {").expect("the write");
        assert!(check < write);
        assert_eq!(body.matches("registry.lock()").count(), 1, "no guard kept across the write");
        assert!(!body.contains("drop(reg)"));

        let mut busy = crate::runs::busy_db_tests::busy_db(std::time::Duration::from_secs(5)).await;
        sqlx::query("INSERT INTO runs (id, project_id, type, status, role, created_at) VALUES ('r1', 'p1', 'session', 'running', 'worker', 'c')")
            .execute(&busy.db)
            .await
            .unwrap();
        let registry = crate::runs::new_registry();
        busy.hold().await;
        let failing = tokio::spawn({
            let (db, registry, armed_at) = (busy.db.clone(), registry.clone(), now());
            async move {
                if left_to_its_drain(&*registry.lock().await, "r1", &armed_at) {
                    return None;
                }
                flip(&db, "r1", &armed_at, "failed").await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(tokio::time::timeout(std::time::Duration::from_millis(300), registry.lock()).await.is_ok());
        assert!(!failing.is_finished(), "the flip waits on the database");
        busy.release().await;
        let role = tokio::time::timeout(std::time::Duration::from_secs(5), failing).await.expect("flipped").unwrap();
        assert_eq!(role, Some((Some("worker".to_string()), None)));
    }

    /// No drain ran, so nothing else tells a `session_wait` on this worker
    /// that it stopped: the flip wakes it, or it would sit out its 5 s safety
    /// poll. `mark_start_failed` needs an AppHandle, so its body is checked.
    #[test]
    fn a_failed_start_wakes_a_session_wait_after_its_flip() {
        let src = include_str!("start_failed.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub(crate) async fn mark_start_failed(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        // Only the call: the destructure of its result changes with what the flip returns.
        let write = body.find("flip(db, run_id, armed_at, status).await").expect("the write");
        let signal = body.find("cst.signal_status_change();").expect("the signal");
        assert!(write < signal, "signalled after the row is no longer running");
        assert!(body.contains("app.try_state::<crate::conductor::ConductorState>()"));
    }

    /// Without the lock across the write, a drain that removed its entry but
    /// has not written yet, or whose write is parked, must not be overtaken by
    /// a `failed` flip. A write parked by an older turn's drain is not this
    /// start's: the flip goes ahead.
    #[tokio::test]
    async fn a_live_drain_or_its_parked_write_is_left_to_it() {
        let registry = crate::runs::new_registry();
        let armed_at = now();
        assert!(!left_to_its_drain(&*registry.lock().await, "sf-drain", &armed_at));
        let life = finishing::begin(&registry, "sf-drain", 1).await;
        assert!(left_to_its_drain(&*registry.lock().await, "sf-drain", &armed_at));
        drop(life);
        let table = crate::runs::claim::table_of(&*registry.lock().await);
        let parked = |guard_at: String| crate::runs::final_write::FinalWrite {
            status: "done",
            finished_at: "f".into(),
            output_path: "o".into(),
            guard_at,
            end_reason: None,
        };
        let older = (chrono::Utc::now() - chrono::Duration::seconds(5)).to_rfc3339();
        finishing::park_pending(table, "sf-drain", 2, parked(older));
        assert!(!left_to_its_drain(&*registry.lock().await, "sf-drain", &armed_at), "an older turn's write");
        std::thread::sleep(std::time::Duration::from_millis(2));
        finishing::park_pending(table, "sf-drain", 3, parked(now()));
        assert!(left_to_its_drain(&*registry.lock().await, "sf-drain", &armed_at), "its own sidecar's write");
        finishing::clear_pending(table, "sf-drain", 3);
    }

    #[tokio::test]
    async fn a_registered_run_is_left_to_its_drain() {
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let child = crate::runs::stand_in::sink().spawn().expect("node on PATH");
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: None,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: Default::default(),
                generation: 0,
            },
        );
        assert!(left_to_its_drain(&*registry.lock().await, "r1", &now()));
    }

    /// The window between the `running` UPDATE and the registry insert: the
    /// guard is armed on the very next statement (before any `?` or early
    /// return) and kept alive for the rest of the start.
    #[test]
    fn every_failure_after_mark_running_goes_through_the_guard() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let section = |start: &str, end: &str| -> String {
            let from = src.find(start).unwrap_or_else(|| panic!("missing {start}"));
            let rest = &src[from..];
            rest[..rest.find(end).unwrap_or(rest.len())].to_string()
        };
        let cases = [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]", "super::start_mark::mark_running("),
            ("pub(crate) async fn resume_run_with(", "\n}\n", "sqlx::query(&mark_running)"),
        ];
        for (head, end, update) in cases {
            let body = section(head, end);
            let at = body.find(update).unwrap_or_else(|| panic!("{head}: missing {update}"));
            let after_update = at + body[at..].find("?;").expect("the UPDATE's own `?`") + 2;
            let insert = body.find("crate::runs::launch_cancel::register(").unwrap_or_else(|| panic!("{head}: missing registry insert"));
            assert!(after_update < insert, "{head}: UPDATE must come before the registry insert");
            let rest = body[after_update..].trim_start();
            assert!(
                rest.starts_with("let _armed = crate::runs::start_failed::arm("),
                "{head}: the guard must be armed right after the running UPDATE"
            );
            assert!(!body.contains("drop(_armed)"), "{head}: the guard must live to the end");
        }
    }

    /// The guard releases the run's claim only after its `failed` flip, so a
    /// retry never reads the row still `running` from the failed start.
    #[test]
    fn the_guard_releases_the_claim_after_its_flip() {
        let src = include_str!("start_failed.rs").replace("\r\n", "\n");
        let body = &src[src.find("impl Drop for StartGuard").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let flip = body.find("mark_start_failed(&app, &db, &registry, &run_id, &armed_at, status).await;").expect("the flip");
        let release = body.find("drop(claim);").expect("the release");
        assert!(flip < release, "released after the flip");
        let take = body.find("let claim = self.claim.take();").expect("moved into the flip's task");
        let stopped = body.find("self.claim.as_ref().is_some_and(RunClaim::cancelled)").expect("a stopped launch is read");
        assert!(stopped < take, "read while the guard still holds the claim");
    }

    /// A side chat's failed start hands its main session's id back, so its
    /// Remote `Done` skips the phone push (`skips_finish_push`).
    #[tokio::test]
    async fn a_side_chats_failed_start_returns_its_main() {
        let db = db_with_run("running").await;
        sqlx::query("UPDATE runs SET role = NULL, side_of_run_id = 'm1' WHERE id = 'r1'").execute(&db).await.unwrap();
        let (role, side_of) = flip(&db, "r1", &now(), "failed").await.expect("flipped");
        assert_eq!((role.as_deref(), side_of.as_deref()), (None, Some("m1")));
        assert!(crate::runs::sidecar::skips_finish_push(role.as_deref(), side_of.as_deref()));
    }

    /// A launch a Stop reached, which then failed on its own: the row ends
    /// `cancelled`, as the Stop said; a row already `cancelled` is left alone.
    #[tokio::test]
    async fn a_stopped_launch_ends_cancelled_not_failed() {
        let db = db_with_run("running").await;
        assert_eq!(flip(&db, "r1", &now(), "cancelled").await, Some((Some("worker".to_string()), None)));
        let (status, finished_at, _) = status_of(&db).await;
        assert_eq!(status, "cancelled");
        assert!(finished_at.is_some());
        assert_eq!(flip(&db, "r1", &now(), "cancelled").await, None, "the launch already wrote it");
        assert_eq!(flip(&db, "r1", &now(), "failed").await, None);
        assert_eq!(status_of(&db).await.0, "cancelled");
    }

    /// A draft's failed first start gives the draft back; a run that ran before
    /// is left to the `failed` flip, and a newer turn is never touched.
    #[tokio::test]
    async fn a_drafts_failed_first_start_is_a_draft_again() {
        let db = db_with_run("running").await;
        let draft = DraftSelection { engine: Some("claude".into()), ..Default::default() };
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('cx-b', 'b', '/b', 'c')")
            .execute(&db).await.unwrap();
        sqlx::query("UPDATE runs SET started_at = ?, engine = 'codex', model = 'gpt-6.2-sol', codex_account_id = 'cx-b' WHERE id = 'r1'")
            .bind(now()).execute(&db).await.unwrap();
        let armed_at = now();
        assert!(unstart(&db, "r1", &armed_at, &draft).await);
        let row: (String, Option<String>, Option<String>, Option<String>, Option<String>) =
            sqlx::query_as("SELECT status, engine, model, codex_account_id, started_at FROM runs WHERE id = 'r1'")
                .fetch_one(&db).await.unwrap();
        assert_eq!(row, ("fetched".into(), Some("claude".into()), None, None, None));
        assert!(!unstart(&db, "r1", &armed_at, &draft).await, "not running any more");
        sqlx::query("UPDATE runs SET started_at = '9999', status = 'running' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert!(!unstart(&db, "r1", &armed_at, &draft).await, "a newer turn");
    }
}
