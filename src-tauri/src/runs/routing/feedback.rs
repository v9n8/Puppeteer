//! QO-FR08-07: the user's 👍 / 👎 on a sub-agent's or a worker's result card.
//! The rating goes on the work's `routing_decisions` row (`feedback`, 1 | -1)
//! and decides its outcome over every other signal (`report::outcome`).
//!
//! A card names its work by what the screen knows: a sub-agent by its `Agent`
//! call's `tool_use_id`, a worker by its run id. A worker's rows are its
//! `session_spawn` and each escalation retry, not one per turn it was sent:
//! its card rates the latest one that ended, which later follow-up turns
//! share. Only an ended row can be rated: an open one is still being worked on.

use serde::Serialize;

use crate::db::Db;

/// The rating of one ended piece of work of a run, as its card asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Rating {
    /// The sub-agent's `tool_use_id`, or the worker's run id.
    pub target: String,
    /// `subagent` | `worker`.
    pub kind: String,
    /// -1 | 1; `None` = not rated.
    pub value: Option<i64>,
}

/// The ended rows of a run that a card can rate: every sub-agent call, and
/// each worker's latest ended row (its spawn or an escalation retry).
pub async fn of_run(db: &Db, run_id: &str) -> Result<Vec<Rating>, String> {
    sqlx::query_as(
        "SELECT CASE d.kind WHEN 'worker' THEN d.worker_run_id ELSE d.tool_use_id END AS target, \
                d.kind AS kind, d.feedback AS value \
         FROM routing_decisions d \
         WHERE d.run_id = ?1 AND d.status IS NOT NULL \
           AND ((d.kind = 'subagent' AND d.tool_use_id IS NOT NULL) \
             OR (d.kind = 'worker' AND d.worker_run_id IS NOT NULL AND d.rowid = ( \
                 SELECT MAX(w.rowid) FROM routing_decisions w \
                 WHERE w.run_id = ?1 AND w.kind = 'worker' AND w.worker_run_id = d.worker_run_id \
                   AND w.status IS NOT NULL))) \
         ORDER BY d.rowid",
    )
    .bind(run_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

/// Rate one ended piece of work of the run: `1` good, `-1` not acceptable,
/// `0` removes the rating. Exactly one of `tool_use_id` (a sub-agent) and
/// `worker_run_id` (a worker's latest ended row) names it.
pub async fn set(db: &Db, run_id: &str, tool_use_id: Option<&str>, worker_run_id: Option<&str>, value: i64) -> Result<(), String> {
    let feedback = match value {
        -1 | 1 => Some(value),
        0 => None,
        _ => return Err(format!("routing feedback must be -1, 0 or 1, not {value}")),
    };
    let (kind, column, target) = match (tool_use_id, worker_run_id) {
        (Some(id), None) => ("subagent", "tool_use_id", id),
        (None, Some(id)) => ("worker", "worker_run_id", id),
        _ => return Err("routing feedback needs exactly one of a sub-agent call and a worker".into()),
    };
    let done = sqlx::query(&format!(
        "UPDATE routing_decisions SET feedback = ?1 WHERE id = ( \
             SELECT id FROM routing_decisions \
             WHERE run_id = ?2 AND kind = ?3 AND {column} = ?4 AND status IS NOT NULL \
             ORDER BY rowid DESC LIMIT 1)"
    ))
    .bind(feedback)
    .bind(run_id)
    .bind(kind)
    .bind(target)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    if done.rows_affected() == 0 {
        return Err(format!("no ended {kind} {target} in run {run_id} to rate"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::guard::{audited_command, is_local_only_command};
    use crate::runs::routing::report::{outcome, DecisionRow, Outcome, ROW_COLUMNS};
    use crate::runs::routing::update;

    /// Rows of run `c`: a worker `w` with two ended turns and an open one, an
    /// ended sub-agent `a`, an open sub-agent `b`; run `x` has its own `a`.
    async fn db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        for (id, run, kind, tool_use, worker, status, verification) in [
            ("w1", "c", "worker", None, Some("w"), Some("completed"), Some("fail")),
            ("w2", "c", "worker", None, Some("w"), Some("completed"), Some("pass")),
            ("w3", "c", "worker", None, Some("w"), None, None),
            ("s1", "c", "subagent", Some("a"), None, Some("completed"), None),
            ("s2", "c", "subagent", Some("b"), None, None, None),
            ("x1", "x", "subagent", Some("a"), None, Some("completed"), None),
        ] {
            sqlx::query(
                "INSERT INTO routing_decisions (id, run_id, created_at, kind, decided_by, task_kind, resolved_model, \
                 requested_effort, tool_use_id, worker_run_id, status, verification) \
                 VALUES (?, ?, 'c', ?, 'agent', 'implement', 'claude-opus-5-5', 'medium', ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(run)
            .bind(kind)
            .bind(tool_use)
            .bind(worker)
            .bind(status)
            .bind(verification)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    async fn feedback_of(db: &Db, id: &str) -> Option<i64> {
        sqlx::query_scalar("SELECT feedback FROM routing_decisions WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    async fn row(db: &Db, id: &str) -> DecisionRow {
        sqlx::query_as(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions WHERE id = ?")).bind(id).fetch_one(db).await.unwrap()
    }

    /// QO-AC80: 👎 on a worker whose own check said PASS makes it a failure,
    /// in its outcome and in the counts the policy update reads.
    #[tokio::test]
    async fn a_thumbs_down_fails_a_worker_that_passed_its_check() {
        let db = db().await;
        assert_eq!(outcome(&row(&db, "w2").await), Outcome::Success { objective: false });

        set(&db, "c", None, Some("w"), -1).await.unwrap();
        let rated = row(&db, "w2").await;
        assert_eq!((rated.verification.as_deref(), rated.feedback), (Some("pass"), Some(-1)));
        assert_eq!(outcome(&rated), Outcome::Failure);
        let stats = update::stats(&[rated]);
        let failures: u32 = stats.values().map(|b| b.failures).sum();
        let successes: u32 = stats.values().map(|b| b.successes).sum();
        assert_eq!((failures, successes), (1, 0));

        set(&db, "c", None, Some("w"), 0).await.unwrap();
        assert_eq!(feedback_of(&db, "w2").await, None, "0 removes the rating");
        assert_eq!(outcome(&row(&db, "w2").await), Outcome::Success { objective: false });
    }

    #[tokio::test]
    async fn a_worker_rating_goes_on_its_latest_ended_turn() {
        let db = db().await;
        set(&db, "c", None, Some("w"), 1).await.unwrap();
        let rated = [feedback_of(&db, "w1").await, feedback_of(&db, "w2").await, feedback_of(&db, "w3").await];
        assert_eq!(rated, [None, Some(1), None]);
    }

    #[tokio::test]
    async fn a_sub_agent_rating_goes_on_its_call_in_that_run() {
        let db = db().await;
        set(&db, "c", Some("a"), None, 1).await.unwrap();
        assert_eq!((feedback_of(&db, "s1").await, feedback_of(&db, "x1").await), (Some(1), None));
    }

    #[tokio::test]
    async fn a_bad_rating_request_is_refused_and_changes_nothing() {
        let db = db().await;
        assert!(set(&db, "c", Some("a"), None, 2).await.is_err(), "value out of range");
        assert!(set(&db, "c", Some("b"), None, 1).await.is_err(), "open sub-agent");
        assert!(set(&db, "c", Some("a"), Some("w"), 1).await.is_err(), "both targets");
        assert!(set(&db, "c", None, None, 1).await.is_err(), "no target");
        assert!(set(&db, "c", Some("nope"), None, 1).await.is_err(), "no such call");
        assert!(set(&db, "x", None, Some("w"), 1).await.is_err(), "another run's worker");
        let all: Vec<Option<i64>> = sqlx::query_scalar("SELECT feedback FROM routing_decisions").fetch_all(&db).await.unwrap();
        assert!(all.iter().all(Option::is_none), "{all:?}");
    }

    #[tokio::test]
    async fn a_run_lists_its_ended_work_once_per_card() {
        let db = db().await;
        set(&db, "c", Some("a"), None, -1).await.unwrap();
        let rating = |target: &str, kind: &str, value| Rating { target: target.into(), kind: kind.into(), value };
        assert_eq!(of_run(&db, "c").await.unwrap(), vec![rating("w", "worker", None), rating("a", "subagent", Some(-1))]);
        assert_eq!(of_run(&db, "x").await.unwrap(), vec![rating("a", "subagent", None)]);
        assert_eq!(of_run(&db, "none").await.unwrap(), vec![]);
    }

    /// The remote mode (roadmap §1): a remote controller may rate (the routing
    /// policy learns from it, so it is audited, like "Update now"); reading is not.
    #[test]
    fn rating_from_a_remote_desktop_is_audited_and_reading_is_not() {
        assert!(audited_command("set_routing_feedback"));
        assert!(!audited_command("get_routing_feedback"));
        assert!(!is_local_only_command("set_routing_feedback"));
        assert!(!is_local_only_command("get_routing_feedback"));
    }
}
