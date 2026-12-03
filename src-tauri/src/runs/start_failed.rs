//! A start or resume marks the run `running` before it spawns the sidecar. A
//! step that fails in between (a wrong `node_path`, a spawn error, the broker,
//! MCP assembly) returned the error but left the row `running` with nothing
//! left to finish it: the composer stayed locked until the next launch's
//! `reconcile_interrupted_runs`. [`arm`] guards that window.
//!
//! The run ends `failed` with no `end_reason` (the UI already reads that pair).
//! The guard also holds the run's claim (`claim`) until the row is settled.

use std::collections::HashMap;

use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::runs::claim::RunClaim;
use crate::runs::{RunHandles, RunRegistry};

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
    /// Released with a registered run (its entry refuses the next claim), or
    /// once the `failed` flip has landed: a retry right after the error must
    /// not read the half-failed `running` row and be refused.
    claim: Option<RunClaim>,
}

pub(crate) fn arm(app: &AppHandle, db: &Db, registry: &RunRegistry, run_id: &str, claim: RunClaim) -> StartGuard {
    let armed_at = chrono::Utc::now().to_rfc3339();
    let (app, db, registry, run_id) = (app.clone(), db.clone(), registry.clone(), run_id.to_string());
    StartGuard { app, db, registry, run_id, armed_at, claim: Some(claim) }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        // The common case, a run that started: nothing to do, no task spawned.
        if self.registry.try_lock().is_ok_and(|reg| reg.contains_key(&self.run_id)) {
            return;
        }
        let (app, db, registry) = (self.app.clone(), self.db.clone(), self.registry.clone());
        let (run_id, armed_at) = (std::mem::take(&mut self.run_id), std::mem::take(&mut self.armed_at));
        let claim = self.claim.take();
        tauri::async_runtime::spawn(async move {
            mark_start_failed(&app, &db, &registry, &run_id, &armed_at).await;
            drop(claim);
        });
    }
}

/// Marks a run that never reached the registry `failed` and tells the UI the
/// way a finished turn does (`run:done`). A registered run is left to its drain.
pub(crate) async fn mark_start_failed(app: &AppHandle, db: &Db, registry: &RunRegistry, run_id: &str, armed_at: &str) {
    // Held through `run:done`, like the drain's final write: a resume sent right
    // after the error can't register (and announce) its turn before this one ends.
    let reg = registry.lock().await;
    let Some(role) = flip_unregistered(db, &reg, run_id, armed_at).await else {
        return;
    };
    tracing::warn!(event = "run_start_failed", run_id = %run_id);
    crate::runs::unread::mark_finished_unread(app, db, run_id).await;
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.to_string(),
            status: "failed".to_string(),
            worker: role.as_deref() == Some("worker"),
            end_reason: None,
        });
    }
    let _ = app.emit(&format!("run:done:{run_id}"), serde_json::json!({ "run_id": run_id, "status": "failed" }));
    drop(reg);
}

/// `running` → `failed` for a run with no registry entry whose turn started
/// by `armed_at` (both RFC 3339 UTC from chrono, so they compare as text).
/// Returns the run's role when the row changed, None when it was left alone.
async fn flip_unregistered(db: &Db, reg: &HashMap<String, RunHandles>, run_id: &str, armed_at: &str) -> Option<Option<String>> {
    if reg.contains_key(run_id) {
        return None;
    }
    sqlx::query_scalar(
        "UPDATE runs SET status = 'failed', finished_at = ? WHERE id = ? AND status = 'running' \
         AND (started_at IS NULL OR started_at <= ?) RETURNING role",
    )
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
        let role = flip_unregistered(&db, &HashMap::new(), "r1", &now()).await;
        assert_eq!(role, Some(Some("worker".to_string())));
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
        assert!(flip_unregistered(&db, &HashMap::new(), "r1", &now()).await.is_some());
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
        assert_eq!(flip_unregistered(&db, &HashMap::new(), "r1", &armed_at).await, None);
        assert_eq!(status_of(&db).await.0, "running");
    }

    #[tokio::test]
    async fn a_run_not_running_is_left_alone() {
        for status in ["done", "failed", "cancelled", "fetched"] {
            let db = db_with_run(status).await;
            assert_eq!(flip_unregistered(&db, &HashMap::new(), "r1", &now()).await, None);
            assert_eq!(status_of(&db).await.0, status);
        }
    }

    // The stand-in sidecar is `cat`, which Windows does not ship.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_registered_run_is_left_to_its_drain() {
        use std::sync::Arc;
        use tokio::sync::Mutex;
        let db = db_with_run("running").await;
        let child = tokio::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: None,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(String::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: Default::default(),
                generation: 0,
            },
        );
        assert_eq!(flip_unregistered(&db, &*registry.lock().await, "r1", &now()).await, None);
        assert_eq!(status_of(&db).await.0, "running");
    }

    /// The window between the `running` UPDATE and the registry insert: the
    /// guard is armed on the very next statement (before any `?` or early
    /// return) and kept alive for the rest of the start.
    #[test]
    fn every_failure_after_mark_running_goes_through_the_guard() {
        let src = include_str!("../commands/runs.rs").replace("\r\n", "\n");
        let section = |start: &str, end: &str| -> String {
            let from = src.find(start).unwrap_or_else(|| panic!("missing {start}"));
            let rest = &src[from..];
            rest[..rest.find(end).unwrap_or(rest.len())].to_string()
        };
        let cases = [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]", "UPDATE runs SET status = 'running'"),
            ("pub(crate) async fn resume_run_with(", "\n}\n", "sqlx::query(&mark_running)"),
        ];
        for (head, end, update) in cases {
            let body = section(head, end);
            let at = body.find(update).unwrap_or_else(|| panic!("{head}: missing {update}"));
            let after_update = at + body[at..].find("?;").expect("the UPDATE's own `?`") + 2;
            let insert = body.find("reg.register(").unwrap_or_else(|| panic!("{head}: missing registry insert"));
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
        let flip = body.find("mark_start_failed(&app, &db, &registry, &run_id, &armed_at).await;").expect("the flip");
        let release = body.find("drop(claim);").expect("the release");
        assert!(flip < release, "released after the flip");
        assert!(body.contains("let claim = self.claim.take();"), "moved into the flip's task");
    }
}
