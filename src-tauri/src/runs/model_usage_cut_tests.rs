//! Baselines set by a fork or a rewind rather than by a live turn: `unknown`
//! (running totals go on from a figure no result of the run shows) and `fresh`
//! (a new engine session).

use serde_json::json;
use sqlx::SqlitePool;

use super::model_usage::*;

fn opus(tok: i64, cost: f64) -> ModelUsage {
    [("opus".to_string(), Usage { cache_read: tok, cost, ..Default::default() })].into()
}

async fn db() -> SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

fn meta(run_id: &str) -> RowMeta<'_> {
    RowMeta { run_id, project_id: "p", project_name: "proj", engine: "claude", created_at: "c", deleted_run: false }
}

async fn row_count(db: &SqlitePool, run: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM run_usage WHERE run_id = ?").bind(run).fetch_one(db).await.unwrap()
}

async fn set(db: &SqlitePool, run: &str, b: &Baseline) {
    let mut tx = db.begin().await.unwrap();
    save_baseline(&mut tx, run, b).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn an_unknown_total_without_turn_tokens_only_sets_the_baseline_then_differences() {
    let model_usage = json!({"opus": {"cacheReadInputTokens": 300, "costUSD": 3.5}});
    let zero = json!({"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0});
    let no_usage = json!({"type": "result", "total_cost_usd": 3.5, "modelUsage": model_usage});
    let zero_usage = json!({"type": "result", "total_cost_usd": 3.5, "usage": zero, "modelUsage": model_usage});
    for (run, result) in [("F", no_usage), ("Z", zero_usage)] {
        let db = db().await;
        set(&db, run, &Baseline::unknown()).await;
        // First turn: the carried-over total is not this turn's, and the turn has no tokens of its own.
        let cur = opus(300, 3.5);
        let turn = live_turn_usage(&db, run, &cur, Some("2.1.288"), 0).await;
        assert_eq!(turn, Some(LiveTurn::FirstOfCopy));
        let b = Baseline { usage: cur.clone(), carries_over: true };
        assert_eq!(commit_live_turn(&db, &meta(run), turn.as_ref(), &result, Some("opus"), &b).await.unwrap(), 0);
        assert_eq!(row_count(&db, run).await, 0);
        assert_eq!(load_baseline(&db, run).await, Some(b));
        // Second turn: its own share.
        let Some(LiveTurn::Usage(pm)) = live_turn_usage(&db, run, &opus(340, 4.0), Some("2.1.288"), 0).await else { panic!() };
        assert_eq!(pm["opus"].cache_read, 40);
        assert!((pm["opus"].cost - 0.5).abs() < 1e-9);
    }
}

#[tokio::test]
async fn a_copys_first_turn_takes_the_result_model_then_the_init_model_then_the_totals() {
    use crate::runs::pricing::{estimate_cost, CacheWrites};
    let db = db().await;
    let usage = json!({"input_tokens": 10, "output_tokens": 20, "cache_creation_input_tokens": 400,
        "cache_creation": {"ephemeral_5m_input_tokens": 100, "ephemeral_1h_input_tokens": 300}});
    let result = |model: Option<&str>| {
        let mut r = json!({"type": "result", "total_cost_usd": 3.5, "usage": usage, "modelUsage": {"opus": {"costUSD": 3.5}}});
        if let Some(m) = model {
            r["model"] = json!(m);
        }
        r
    };
    let cases = [
        ("A", result(Some("claude-sonnet-4-6")), Some("claude-opus-4-8"), "claude-sonnet-4-6"),
        ("B", result(Some("")), Some("claude-opus-4-8"), "claude-opus-4-8"),
        ("C", result(None), None, "opus"),
    ];
    for (run, result, init_model, want) in cases {
        set(&db, run, &Baseline::unknown()).await;
        let b = Baseline { usage: opus(0, 3.5), carries_over: true };
        let n = commit_live_turn(&db, &meta(run), Some(&LiveTurn::FirstOfCopy), &result, init_model, &b).await.unwrap();
        assert_eq!(n, 1, "{run}");
        let (model, writes, cost, estimated): (String, i64, f64, i64) =
            sqlx::query_as("SELECT model, cache_creation_tokens, cost_usd, cost_estimated FROM run_usage WHERE run_id = ?")
                .bind(run)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!((model.as_str(), writes, estimated), (want, 400, 1), "{run}");
        // The 5-minute share of the cache writes is priced as such.
        let split = estimate_cost(want, 10, 20, CacheWrites::from_usage(Some(&usage)), 0);
        assert!((cost - split).abs() < 1e-12, "{run}: {cost} vs {split}");
        assert!((cost - estimate_cost(want, 10, 20, CacheWrites::unsplit(400), 0)).abs() > 1e-9, "{run}");
    }
}

/// A copy's first result without `modelUsage` takes the legacy path: its running total
/// still holds the source's history, so the cost is estimated from the turn's tokens.
#[tokio::test]
async fn a_copys_first_turn_without_model_usage_is_not_charged_the_source_total() {
    use crate::runs::pricing::{estimate_cost, CacheWrites};
    use crate::runs::sidecar::insert_usage_from_result;
    let db = db().await;
    set(&db, "F", &Baseline::unknown()).await;
    let result = json!({"type": "result", "total_cost_usd": 3.5, "usage": {"input_tokens": 10, "output_tokens": 20}});
    assert!(insert_usage_from_result(&db, "F", "p", "proj", "claude", Some("claude-opus-4-8"), &result, "c").await);
    let (cost, cumulative, estimated): (f64, Option<f64>, i64) =
        sqlx::query_as("SELECT cost_usd, cost_cumulative_usd, cost_estimated FROM run_usage WHERE run_id = 'F'")
            .fetch_one(&db)
            .await
            .unwrap();
    let estimate = estimate_cost("claude-opus-4-8", 10, 20, CacheWrites::default(), 0);
    assert!((cost - estimate).abs() < 1e-12, "{cost}");
    assert_eq!((cumulative, estimated), (Some(3.5), 1));
    // Same after a first turn with no tokens of its own: no rows, but its baseline replaced `unknown`.
    set(&db, "Q", &Baseline::unknown()).await;
    let empty = json!({"type": "result", "total_cost_usd": 3.5, "modelUsage": {"opus": {"costUSD": 3.5}}});
    let b = Baseline { usage: opus(0, 3.5), carries_over: true };
    let first = Some(&LiveTurn::FirstOfCopy);
    assert_eq!(commit_live_turn(&db, &meta("Q"), first, &empty, Some("claude-opus-4-8"), &b).await.unwrap(), 0);
    let later = json!({"type": "result", "total_cost_usd": 4.0, "usage": {"input_tokens": 10, "output_tokens": 20}});
    assert!(insert_usage_from_result(&db, "Q", "p", "proj", "claude", Some("claude-opus-4-8"), &later, "c").await);
    let cost: f64 = sqlx::query_scalar("SELECT cost_usd FROM run_usage WHERE run_id = 'Q'").fetch_one(&db).await.unwrap();
    assert!((cost - estimate).abs() < 1e-12, "{cost}");
    // A fresh session's first total is its own, as before.
    set(&db, "N", &Baseline::fresh()).await;
    assert!(insert_usage_from_result(&db, "N", "p", "proj", "claude", Some("claude-opus-4-8"), &result, "c").await);
    let cost: f64 = sqlx::query_scalar("SELECT cost_usd FROM run_usage WHERE run_id = 'N'").fetch_one(&db).await.unwrap();
    assert!((cost - 3.5).abs() < 1e-12, "{cost}");
}

#[tokio::test]
async fn an_unknown_total_on_a_cli_that_restarts_its_totals_is_all_new() {
    let db = db().await;
    set(&db, "F", &Baseline::unknown()).await;
    let cur = opus(300, 3.5);
    assert_eq!(live_turn_usage(&db, "F", &cur, Some("2.1.268"), 0).await, Some(LiveTurn::Usage(cur)));
}

#[tokio::test]
async fn a_fresh_session_is_all_new_even_with_earlier_rows() {
    let db = db().await;
    let old = Baseline { usage: opus(600, 6.0), carries_over: true };
    commit_live_turn(&db, &meta("R"), Some(&LiveTurn::Usage(old.usage.clone())), &json!({}), None, &old).await.unwrap();
    set(&db, "R", &Baseline::fresh()).await;
    // Costs more than the old total: still not differenced against it.
    let cur = opus(700, 7.0);
    assert_eq!(live_turn_usage(&db, "R", &cur, Some("2.1.288"), 0).await, Some(LiveTurn::Usage(cur)));
}

#[tokio::test]
async fn a_fresh_session_is_all_new_after_an_earlier_result_in_its_process() {
    let db = db().await;
    set(&db, "R", &Baseline::fresh()).await;
    // An earlier result of this process had no `modelUsage`, so no baseline replaced the fresh one.
    let cur = opus(300, 3.5);
    assert_eq!(live_turn_usage(&db, "R", &cur, Some("2.1.288"), 1).await, Some(LiveTurn::Usage(cur)));
}

#[tokio::test]
async fn clearing_a_baseline_deletes_it() {
    let db = db().await;
    set(&db, "R", &Baseline::fresh()).await;
    clear_baseline(&db, "R").await;
    assert_eq!(load_baseline(&db, "R").await, None);
}

/// A delete that fails leaves the stale baseline, so it must show in the log. Current-thread test:
/// the capture is thread-local.
#[tokio::test]
async fn a_failed_baseline_clear_is_logged() {
    let db = db().await;
    db.close().await;
    let (lines, guard) = crate::log_capture::at(tracing::Level::WARN).with_second_dispatcher().start();
    clear_baseline(&db, "R").await;
    drop(guard);
    let text = lines.text();
    assert!(text.contains("usage_baseline_clear_failed") && text.contains("run_id=R"), "{text}");
}
