//! Baselines set by a fork or a rewind rather than by a live turn: `unknown`
//! (running totals go on from a figure no result of the run shows) and `fresh`
//! (a new engine session).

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
async fn an_unknown_total_only_sets_the_baseline_then_differences() {
    let db = db().await;
    set(&db, "F", &Baseline::unknown()).await;
    // First turn: the carried-over total is not this turn's; nothing recorded.
    let cur = opus(300, 3.5);
    let pm = live_turn_usage(&db, "F", &cur, Some("2.1.288"), 0).await;
    assert_eq!(pm, Some(ModelUsage::new()));
    let b = Baseline { usage: cur.clone(), carries_over: true };
    assert_eq!(commit_live_turn(&db, &meta("F"), pm.as_ref(), &serde_json::json!({}), &b).await.unwrap(), 0);
    assert_eq!(row_count(&db, "F").await, 0);
    assert_eq!(load_baseline(&db, "F").await, Some(b));
    // Second turn: its own share.
    let pm = live_turn_usage(&db, "F", &opus(340, 4.0), Some("2.1.288"), 0).await.unwrap();
    assert_eq!(pm["opus"].cache_read, 40);
    assert!((pm["opus"].cost - 0.5).abs() < 1e-9);
}

#[tokio::test]
async fn an_unknown_total_on_a_cli_that_restarts_its_totals_is_all_new() {
    let db = db().await;
    set(&db, "F", &Baseline::unknown()).await;
    let cur = opus(300, 3.5);
    assert_eq!(live_turn_usage(&db, "F", &cur, Some("2.1.268"), 0).await, Some(cur));
}

#[tokio::test]
async fn a_fresh_session_is_all_new_even_with_earlier_rows() {
    let db = db().await;
    let old = Baseline { usage: opus(600, 6.0), carries_over: true };
    commit_live_turn(&db, &meta("R"), Some(&old.usage), &serde_json::json!({}), &old).await.unwrap();
    set(&db, "R", &Baseline::fresh()).await;
    // Costs more than the old total: still not differenced against it.
    let cur = opus(700, 7.0);
    assert_eq!(live_turn_usage(&db, "R", &cur, Some("2.1.288"), 0).await, Some(cur));
}

#[tokio::test]
async fn a_fresh_session_is_all_new_after_an_earlier_result_in_its_process() {
    let db = db().await;
    set(&db, "R", &Baseline::fresh()).await;
    // An earlier result of this process had no `modelUsage`, so no baseline replaced the fresh one.
    let cur = opus(300, 3.5);
    assert_eq!(live_turn_usage(&db, "R", &cur, Some("2.1.288"), 1).await, Some(cur));
}
