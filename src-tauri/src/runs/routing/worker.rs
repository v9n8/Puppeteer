//! Layer 3a for conductor workers: one `routing_decisions` row (kind
//! `worker`) per `session_spawn` and per rework round, under the
//! conductor's run. The worker's turn result gives its verification
//! ([`super::record::parse_verification`]); the row closes when the worker's
//! run finishes, with the tokens and cost `run_usage` recorded for it since
//! the row was made and the account it ran on.

use serde_json::Value;

use super::record::Verification;
use super::tier;
use crate::conductor::defaults::EffortSource;
use crate::db::Db;

fn effort_source(source: EffortSource) -> &'static str {
    match source {
        EffortSource::Param => "param",
        EffortSource::WorkerSetting => "worker_setting",
        EffortSource::Unknown => "unknown",
    }
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Record a worker the conductor just started. The model and effort are the
/// ones the worker's run started with (resolved by `start_run_inner`); the
/// requested model is the conductor's `model`, if any, and `clamp` the model
/// turned off that the start replaced (`runtime_guard`). No prompt is kept.
pub async fn spawned(db: &Db, conductor_run_id: &str, worker_run_id: &str, args: &Value, source: EffortSource) {
    let (project_id, model, effort, policy_version): (Option<String>, Option<String>, Option<String>, Option<i64>) =
        match sqlx::query_as("SELECT project_id, model, effort, routing_policy_version FROM runs WHERE id = ?")
            .bind(worker_run_id)
            .fetch_optional(db)
            .await
        {
            Ok(Some(row)) => row,
            _ => return,
        };
    let named = arg(args, "model").is_some() || source == EffortSource::Param;
    let result = sqlx::query(
        "INSERT INTO routing_decisions (id, run_id, project_id, created_at, kind, decided_by, agent_type, task_kind, \
         requested_model, resolved_model, requested_effort, effort_source, policy_version, worker_run_id, clamp) \
         VALUES (?, ?, ?, ?, 'worker', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(conductor_run_id)
    .bind(project_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(if named { "agent" } else { "default" })
    .bind(arg(args, "role_label").unwrap_or("worker"))
    .bind(tier::kind_or_other(arg(args, "task_kind")))
    .bind(arg(args, "model"))
    .bind(model.filter(|m| !m.is_empty()))
    .bind(effort.filter(|e| !e.is_empty()))
    .bind(effort_source(source))
    .bind(policy_version)
    .bind(worker_run_id)
    .bind(super::runtime_guard::take_clamp(worker_run_id))
    .execute(db)
    .await;
    if let Err(e) = result {
        tracing::warn!(event = "routing_record_failed", run_id = %worker_run_id, error = %e);
    }
}

/// A worker's turn ended with this verification: kept on its open row (the
/// last turn's reply wins until the row closes).
pub async fn verified(db: &Db, worker_run_id: &str, verification: Verification) {
    let result = sqlx::query(
        "UPDATE routing_decisions SET verification = ? WHERE kind = 'worker' AND worker_run_id = ? AND status IS NULL",
    )
    .bind(verification.as_str())
    .bind(worker_run_id)
    .execute(db)
    .await;
    if let Err(e) = result {
        tracing::warn!(event = "routing_record_failed", run_id = %worker_run_id, error = %e);
    }
}

/// `session_send` asked for a rework: only a JSON `true` counts, so a model
/// that writes `"true"` or leaves the flag out never marks a failure.
pub fn wants_rework(args: &Value) -> bool {
    args.get("rework").and_then(Value::as_bool) == Some(true)
}

/// The conductor sent the worker back: its latest closed row
/// (its spawn, an escalation retry or an earlier round) was not acceptable,
/// so it counts as a failure, and a rework send opens a round row linked to
/// it by `rework_of`, which the round's turns and finish then fill. An open
/// row is still being worked on: it is left alone and no round is added, so a
/// repeat send adds none. No closed row → nothing to mark.
pub async fn reworked(db: &Db, worker_run_id: &str) {
    if let Err(e) = open_round(db, worker_run_id).await {
        tracing::warn!(event = "routing_record_failed", run_id = %worker_run_id, error = %e);
    }
}

/// One transaction, so a round row never exists without its marked row. The
/// round keeps the work's labels and who decided its tier (like
/// `escalate::record_retry`); the model and effort are the run's own now.
async fn open_round(db: &Db, worker_run_id: &str) -> Result<(), sqlx::Error> {
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let marked: Option<String> = sqlx::query_scalar(
        "SELECT id FROM routing_decisions WHERE kind = 'worker' AND worker_run_id = ? AND status IS NOT NULL \
         ORDER BY rowid DESC LIMIT 1",
    )
    .bind(worker_run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(marked) = marked else { return Ok(()) };
    sqlx::query("UPDATE routing_decisions SET reworked = 1 WHERE id = ?").bind(&marked).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO routing_decisions (id, run_id, project_id, created_at, kind, decided_by, agent_type, task_kind, \
         requested_model, resolved_model, requested_effort, effort_source, policy_version, worker_run_id, rework_of) \
         SELECT ?, d.run_id, d.project_id, ?, 'worker', d.decided_by, d.agent_type, d.task_kind, d.requested_model, \
                NULLIF(w.model, ''), NULLIF(w.effort, ''), d.effort_source, d.policy_version, d.worker_run_id, d.id \
         FROM routing_decisions d LEFT JOIN runs w ON w.id = d.worker_run_id \
         WHERE d.id = ? AND NOT EXISTS (SELECT 1 FROM routing_decisions o \
             WHERE o.kind = 'worker' AND o.worker_run_id = d.worker_run_id AND o.status IS NULL)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(&marked)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// A run finished: close its open worker row, if it is a worker. The status
/// follows the run's (`cancelled` → `stopped`); tokens, time and cost are the
/// worker's `run_usage` since the row was made (no priced row → no cost and no
/// `cost_source`); the account is the run's Codex account, or the Claude
/// account of its latest usage row in that span; no verification read →
/// `missing` (a Codex reply, a turn that errored).
pub async fn finished(db: &Db, run_id: &str) {
    let result = sqlx::query(
        "UPDATE routing_decisions SET \
            status = CASE (SELECT status FROM runs WHERE id = ?1) \
                WHEN 'cancelled' THEN 'stopped' WHEN 'failed' THEN 'failed' ELSE 'completed' END, \
            total_tokens = (SELECT COALESCE(SUM(u.total_tokens), 0) FROM run_usage u \
                WHERE u.run_id = ?1 AND u.created_at >= routing_decisions.created_at), \
            duration_ms = (SELECT SUM(u.duration_ms) FROM run_usage u \
                WHERE u.run_id = ?1 AND u.created_at >= routing_decisions.created_at), \
            cost_usd = (SELECT SUM(u.cost_usd) FROM run_usage u \
                WHERE u.run_id = ?1 AND u.created_at >= routing_decisions.created_at), \
            cost_source = CASE WHEN (SELECT SUM(u.cost_usd) FROM run_usage u \
                WHERE u.run_id = ?1 AND u.created_at >= routing_decisions.created_at) IS NOT NULL THEN 'ledger' END, \
            account_id = CASE (SELECT engine FROM runs WHERE id = ?1) \
                WHEN 'codex' THEN (SELECT codex_account_id FROM runs WHERE id = ?1) \
                ELSE (SELECT u.claude_account_id FROM run_usage u \
                    WHERE u.run_id = ?1 AND u.created_at >= routing_decisions.created_at \
                    ORDER BY u.created_at DESC LIMIT 1) END, \
            verification = COALESCE(verification, 'missing'), \
            finished_at = ?2 \
         WHERE kind = 'worker' AND worker_run_id = ?1 AND status IS NULL",
    )
    .bind(run_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(db)
    .await;
    if let Err(e) = result {
        tracing::warn!(event = "routing_record_failed", run_id = %run_id, error = %e);
    }
}

#[cfg(test)]
mod write_lock_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
    struct Row {
        run_id: Option<String>,
        decided_by: String,
        agent_type: Option<String>,
        task_kind: String,
        requested_model: Option<String>,
        resolved_model: Option<String>,
        requested_effort: Option<String>,
        effort_source: String,
        policy_version: Option<i64>,
        description: Option<String>,
        status: Option<String>,
        verification: Option<String>,
        total_tokens: Option<i64>,
        duration_ms: Option<i64>,
    }

    async fn db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, model, effort, routing_policy_version, status, created_at) \
             VALUES ('c', 'p1', 'session', 'claude', 'conductor', NULL, 'claude-opus-5-5', 'high', 2, 'running', 'c'), \
                    ('w', 'p1', 'session', 'claude', 'worker', 'c', 'sonnet', 'low', 2, 'running', 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn rows(db: &Db) -> Vec<Row> {
        sqlx::query_as(
            "SELECT run_id, decided_by, agent_type, task_kind, requested_model, resolved_model, requested_effort, effort_source, \
             policy_version, description, status, verification, total_tokens, duration_ms FROM routing_decisions ORDER BY rowid",
        )
        .fetch_all(db)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_spawn_is_recorded_under_its_conductor_without_the_prompt() {
        let db = db().await;
        let args = serde_json::json!({"prompt": "SECRET", "role_label": "reviewer", "model": "sonnet", "effort": "low", "task_kind": "review"});
        spawned(&db, "c", "w", &args, EffortSource::Param).await;
        assert_eq!(
            rows(&db).await,
            vec![Row {
                run_id: Some("c".into()),
                decided_by: "agent".into(),
                agent_type: Some("reviewer".into()),
                task_kind: "review".into(),
                requested_model: Some("sonnet".into()),
                resolved_model: Some("sonnet".into()),
                requested_effort: Some("low".into()),
                effort_source: "param".into(),
                policy_version: Some(2),
                description: None,
                status: None,
                verification: None,
                total_tokens: None,
                duration_ms: None,
            }]
        );
        let dump: String = sqlx::query_scalar("SELECT json_group_array(json_array(agent_type, requested_model, task_kind)) FROM routing_decisions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(!dump.contains("SECRET"));
    }

    /// An unknown kind is recorded as `other`; the effort's source is
    /// the one `conductor::defaults::worker_effort` reported.
    #[tokio::test]
    async fn an_unknown_kind_is_other_and_the_effort_source_is_kept() {
        let db = db().await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p", "task_kind": "xyz", "effort": "extreme"}), EffortSource::WorkerSetting).await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        let got: Vec<_> = rows(&db).await.into_iter().map(|r| (r.task_kind, r.effort_source, r.decided_by, r.agent_type)).collect();
        assert_eq!(
            got,
            vec![
                ("other".into(), "worker_setting".into(), "default".into(), Some("worker".into())),
                ("other".into(), "unknown".into(), "default".into(), Some("worker".into())),
            ]
        );
        // A run that is gone: nothing written, nothing fails.
        spawned(&db, "c", "gone", &serde_json::json!({}), EffortSource::Unknown).await;
        assert_eq!(rows(&db).await.len(), 2);
    }

    async fn usage(db: &Db, run_id: &str, tokens: i64, ms: i64, at: &str) {
        sqlx::query(
            "INSERT INTO run_usage (id, run_id, engine, total_tokens, duration_ms, created_at) VALUES (?, ?, 'claude', ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(run_id)
        .bind(tokens)
        .bind(ms)
        .bind(at)
        .execute(db)
        .await
        .unwrap();
    }

    async fn set_status(db: &Db, status: &str) {
        sqlx::query("UPDATE runs SET status = ? WHERE id = 'w'").bind(status).execute(db).await.unwrap();
    }

    /// The write: the turn's verification, then the close with the
    /// run's status and the usage of this piece of work only.
    #[tokio::test]
    async fn a_finished_worker_closes_its_row_once() {
        let db = db().await;
        usage(&db, "w", 5000, 100, "2000-01-01T00:00:00+00:00").await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::WorkerSetting).await;
        usage(&db, "w", 1200, 300, "2999-01-01T00:00:00+00:00").await;
        usage(&db, "w", 800, 200, "2999-01-01T00:00:01+00:00").await;
        usage(&db, "c", 99999, 1, "2999-01-01T00:00:00+00:00").await;
        verified(&db, "w", Verification::Pass).await;
        verified(&db, "w", Verification::Fail).await;
        set_status(&db, "done").await;
        finished(&db, "w").await;
        let row = &rows(&db).await[0];
        assert_eq!(
            (row.status.as_deref(), row.verification.as_deref(), row.total_tokens, row.duration_ms),
            (Some("completed"), Some("fail"), Some(2000), Some(500))
        );
        // Closed: a later turn or finish leaves it as it is.
        verified(&db, "w", Verification::Pass).await;
        set_status(&db, "failed").await;
        finished(&db, "w").await;
        assert_eq!(rows(&db).await[0].verification.as_deref(), Some("fail"));
        assert_eq!(rows(&db).await[0].status.as_deref(), Some("completed"));
        // Not a worker's row: untouched.
        finished(&db, "c").await;
    }

    async fn priced(db: &Db, run_id: &str, engine: &str, cost: f64, account: Option<&str>, at: &str) {
        sqlx::query(
            "INSERT INTO run_usage (id, run_id, engine, total_tokens, cost_usd, claude_account_id, created_at) VALUES (?, ?, ?, 10, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(run_id)
        .bind(engine)
        .bind(cost)
        .bind(account)
        .bind(at)
        .execute(db)
        .await
        .unwrap();
    }

    /// (cost_usd, cost_source, account_id) of the rows, in insertion order.
    async fn costs(db: &Db) -> Vec<(Option<f64>, Option<String>, Option<String>)> {
        sqlx::query_as("SELECT cost_usd, cost_source, account_id FROM routing_decisions ORDER BY rowid").fetch_all(db).await.unwrap()
    }

    /// The row's cost is the ledger of its own span, and its account
    /// the Claude account of that span (Codex: the run's account).
    #[tokio::test]
    async fn a_closed_worker_row_carries_its_cost_and_account() {
        let db = db().await;
        priced(&db, "w", "claude", 9.0, Some("a0"), "2000-01-01T00:00:00+00:00").await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        priced(&db, "w", "claude", 0.25, None, "2999-01-01T00:00:00+00:00").await;
        priced(&db, "w", "claude", 0.5, Some("a1"), "2999-01-01T00:00:01+00:00").await;
        set_status(&db, "done").await;
        finished(&db, "w").await;
        assert_eq!(costs(&db).await, vec![(Some(0.75), Some("ledger".into()), Some("a1".into()))]);
    }

    #[tokio::test]
    async fn a_codex_worker_row_takes_the_runs_account() {
        let db = db().await;
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('c1', 'c', '/c', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, codex_account_id, status, created_at) \
             VALUES ('x', 'p1', 'session', 'codex', 'worker', 'c', 'c1', 'done', 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        spawned(&db, "c", "x", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        priced(&db, "x", "codex", 1.5, None, "2999-01-01T00:00:00+00:00").await;
        finished(&db, "x").await;
        // A worker with no priced usage: no cost and no source.
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        usage(&db, "w", 100, 1, "2999-01-01T00:00:00+00:00").await;
        set_status(&db, "done").await;
        finished(&db, "w").await;
        assert_eq!(costs(&db).await, vec![(Some(1.5), Some("ledger".into()), Some("c1".into())), (None, None, None)]);
    }

    /// Routing rows recorded before 0058 keep their data and read no cost, no
    /// account and no links.
    #[tokio::test]
    async fn routing_rows_from_before_the_cost_columns_start_with_none() {
        use std::path::Path;
        let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        for entry in std::fs::read_dir(&all).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.as_str() < "0058" {
                std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
            }
        }
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&db).await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        sqlx::query(
            "INSERT INTO routing_decisions (id, run_id, created_at, kind, decided_by, task_kind, status, total_tokens) \
             VALUES ('d1', 'r1', 'c', 'worker', 'agent', 'implement', 'completed', 42)",
        )
        .execute(&db)
        .await
        .unwrap();

        sqlx::migrate!("./migrations").run(&db).await.unwrap();

        let row: (Option<i64>, Option<f64>, Option<String>, Option<String>, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT total_tokens, cost_usd, cost_source, account_id, rework_of, judged_by FROM routing_decisions WHERE id = 'd1'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(row, (Some(42), None, None, None, None, None));
    }

    #[tokio::test]
    async fn a_stopped_or_failed_worker_with_no_line_is_missing() {
        for (run_status, want) in [("cancelled", "stopped"), ("failed", "failed")] {
            let db = db().await;
            spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
            set_status(&db, run_status).await;
            finished(&db, "w").await;
            let row = &rows(&db).await[0];
            assert_eq!((row.status.as_deref(), row.verification.as_deref(), row.total_tokens), (Some(want), Some("missing"), Some(0)));
        }
    }

    /// The worker's own drain reads its turn's reply (`record::Recorder`).
    #[tokio::test]
    async fn the_workers_turn_result_gives_the_verification() {
        let db = db().await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        let mut recorder = super::super::record::Recorder::new(&db, "w", "claude");
        let result = |text: &str, origin: bool| {
            let mut v = serde_json::json!({"type": "result", "subtype": "success", "result": text});
            if origin {
                v["origin"] = serde_json::json!({"kind": "task-notification"});
            }
            v
        };
        recorder.observe(Some(&result("Done.\nVerification: FAIL — 2 tests red", false))).await;
        // A wake-up turn of a background task is not the user's turn: ignored.
        recorder.observe(Some(&result("Verification: PASS — x", true))).await;
        assert_eq!(rows(&db).await[0].verification.as_deref(), Some("fail"));
        // A top-level run's result writes nothing.
        let mut top = super::super::record::Recorder::new(&db, "c", "claude");
        top.observe(Some(&result("Verification: PASS — x", false))).await;
        assert_eq!(rows(&db).await[0].verification.as_deref(), Some("fail"));
    }

    #[test]
    fn only_a_json_true_asks_for_a_rework() {
        for (args, want) in [
            (serde_json::json!({}), false),
            (serde_json::json!({"rework": false}), false),
            (serde_json::json!({"rework": "true"}), false),
            (serde_json::json!({"rework": 1}), false),
            (serde_json::json!({"rework": null}), false),
            (serde_json::json!({"rework": true}), true),
        ] {
            assert_eq!(wants_rework(&args), want, "{args}");
        }
    }

    async fn outcomes(db: &Db) -> Vec<(i64, super::super::report::Outcome)> {
        use super::super::report::{outcome, DecisionRow, ROW_COLUMNS};
        let rows: Vec<DecisionRow> =
            sqlx::query_as(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions ORDER BY rowid")).fetch_all(db).await.unwrap();
        rows.iter().map(|r| (r.reworked, outcome(r))).collect()
    }

    /// What `session_send` does with its arguments (checked in its source below).
    async fn send(db: &Db, worker_run_id: &str, args: Value) {
        if wants_rework(&args) {
            reworked(db, worker_run_id).await;
        }
    }

    /// A worker's closed `pass` turn, sent back with `rework: true`,
    /// counts as a failure; without the flag nothing changes; a turn still open
    /// is not marked.
    #[tokio::test]
    async fn a_rework_send_fails_the_workers_last_closed_turn() {
        use super::super::report::Outcome;
        let db = db().await;
        spawned(&db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
        verified(&db, "w", Verification::Pass).await;
        // Still open: the worker is on it, nothing to mark yet.
        send(&db, "w", serde_json::json!({"worker_id": "w", "text": "t", "rework": true})).await;
        assert_eq!(outcomes(&db).await, vec![(0, Outcome::Success { objective: false })]);

        set_status(&db, "done").await;
        finished(&db, "w").await;
        // Flag left out (or not a JSON true): an ordinary follow-up.
        send(&db, "w", serde_json::json!({"worker_id": "w", "text": "next task"})).await;
        send(&db, "w", serde_json::json!({"worker_id": "w", "text": "t", "rework": "true"})).await;
        assert_eq!(outcomes(&db).await, vec![(0, Outcome::Success { objective: false })]);

        send(&db, "w", serde_json::json!({"worker_id": "w", "text": "fix it", "rework": true})).await;
        // The round's own row is open: not counted until it closes.
        assert_eq!(outcomes(&db).await, vec![(1, Outcome::Failure), (0, Outcome::NotCounted)]);
    }

    /// Only the worker's latest closed row is marked, not an older one nor
    /// another worker's (the last row is the round it opens); an unknown worker
    /// marks nothing and does not fail.
    #[tokio::test]
    async fn a_rework_marks_only_that_workers_latest_closed_row() {
        let db = db().await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, status, created_at) \
             VALUES ('w2', 'p1', 'session', 'codex', 'worker', 'c', 'done', 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        for worker in ["w", "w", "w2"] {
            spawned(&db, "c", worker, &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
            set_status(&db, "done").await;
            finished(&db, worker).await;
        }
        reworked(&db, "w").await;
        reworked(&db, "gone").await;
        let marks: Vec<i64> = outcomes(&db).await.into_iter().map(|(reworked, _)| reworked).collect();
        assert_eq!(marks, vec![0, 1, 0, 0]);
    }

    /// (id, rework_of, reworked) of the rows, in insertion order.
    async fn links(db: &Db) -> Vec<(String, Option<String>, i64)> {
        sqlx::query_as("SELECT id, rework_of, reworked FROM routing_decisions ORDER BY rowid").fetch_all(db).await.unwrap()
    }

    /// A rework send opens the round's own row, linked to the row it
    /// redoes; a repeat send while that round is open adds none; the round's
    /// turn and finish land on it, and the next rework links to it.
    #[tokio::test]
    async fn a_rework_send_opens_a_round_row_linked_to_the_reworked_one() {
        let db = db().await;
        let args = serde_json::json!({"prompt": "p", "model": "sonnet", "task_kind": "implement"});
        spawned(&db, "c", "w", &args, EffortSource::Param).await;
        set_status(&db, "done").await;
        finished(&db, "w").await;
        // The worker's run changed tier since its spawn: the round takes it.
        sqlx::query("UPDATE runs SET model = 'opus', effort = 'high', status = 'running' WHERE id = 'w'")
            .execute(&db)
            .await
            .unwrap();
        let rework = serde_json::json!({"worker_id": "w", "text": "fix it", "rework": true});
        send(&db, "w", rework.clone()).await;
        send(&db, "w", rework.clone()).await;
        let got = rows(&db).await;
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[1],
            Row {
                run_id: Some("c".into()),
                decided_by: "agent".into(),
                agent_type: Some("worker".into()),
                task_kind: "implement".into(),
                requested_model: Some("sonnet".into()),
                resolved_model: Some("opus".into()),
                requested_effort: Some("high".into()),
                effort_source: "param".into(),
                policy_version: Some(2),
                description: None,
                status: None,
                verification: None,
                total_tokens: None,
                duration_ms: None,
            }
        );
        let first = links(&db).await;
        assert_eq!((&first[0].1, first[0].2), (&None, 1));
        assert_eq!((first[1].1.as_deref(), first[1].2), (Some(first[0].0.as_str()), 0));

        verified(&db, "w", Verification::Pass).await;
        set_status(&db, "done").await;
        finished(&db, "w").await;
        let round = &rows(&db).await[1];
        assert_eq!((round.status.as_deref(), round.verification.as_deref()), (Some("completed"), Some("pass")));

        send(&db, "w", rework).await;
        let next = links(&db).await;
        assert_eq!(next.len(), 3);
        assert_eq!(next.iter().map(|l| l.2).collect::<Vec<_>>(), vec![1, 1, 0]);
        assert_eq!(next[2].1.as_deref(), Some(next[1].0.as_str()));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// `session_spawn` needs a running app, so its source is checked: the row
    /// is written once the worker started. The close, before the conductor is
    /// woken, is checked with the escalation that reads it
    /// (`escalate::tests::the_row_is_closed_before_anything_is_decided`).
    #[test]
    fn the_conductor_tools_write_the_row() {
        let tools = include_str!("../../conductor/tools.rs").replace("\r\n", "\n");
        let spawn = section(&tools, "async fn session_spawn(", "pub(super) async fn reserve_worker(");
        let start = spawn.find("start_run_inner(").unwrap();
        let record = spawn.find("crate::runs::routing::worker::spawned(&db, conductor_run_id, &worker_id, &args, effort_source).await;").unwrap();
        assert!(start < record);
    }

    /// `session_send` marks the rework from its own arguments, and
    /// only once the conductor's ownership of the worker is checked.
    #[test]
    fn session_send_marks_a_rework() {
        let tools = include_str!("../../conductor/tools.rs").replace("\r\n", "\n");
        let send = section(&tools, "async fn session_send(", "async fn session_cancel(");
        let owned = send.find("let worker_id = super::worker_ref::resolve_owned(&state.conductor, conductor_run_id, &worker_id)?;").unwrap();
        let wants = send.find("if crate::runs::routing::worker::wants_rework(&args) {").unwrap();
        let mark = send.find("crate::runs::routing::worker::reworked(&db, &worker_id).await;").unwrap();
        assert!(owned < wants && wants < mark);
    }

    /// A rework send refused at the worker cap (or while the worker is being
    /// retried) delivers nothing, so it must not leave an open round row: the
    /// mark comes after every early return and just before the delivery.
    #[test]
    fn a_rework_send_refused_at_the_cap_opens_no_round() {
        let tools = include_str!("../../conductor/tools.rs").replace("\r\n", "\n");
        let send = section(&tools, "async fn session_send(", "async fn session_cancel(");
        let wants = send.find("if crate::runs::routing::worker::wants_rework(&args) {").unwrap();
        let retrying = send.rfind("ensure_not_retrying(&state.conductor, &worker_id)?;").unwrap();
        let cap = send.find("return Err(cap_reached(max_workers));").unwrap();
        let resume = send.find("resume_run_with(").unwrap();
        let deliver = send.find("send_user_message_inner(").unwrap();
        assert!(retrying < wants && cap < wants && resume < wants && wants < deliver);
        assert_eq!(send.matches("wants_rework(").count(), 1);
    }
}
