//! The ledger rebuild from logs against the app's real database file: waiting for another
//! writer, retrying a run whose rebuild failed, and leaving a run without per-model usage alone.

use super::*;
use crate::db::test_support::AppDb;

const LOG: &str = concat!(
    r#"{"type":"system","subtype":"init","claude_code_version":"2.1.288"}"#,
    "\n",
    r#"{"type":"result","total_cost_usd":1.0,"num_turns":1,"usage":{"input_tokens":10},"modelUsage":{"opus":{"cacheReadInputTokens":100,"costUSD":1.0}}}"#,
);

/// A result from a CLI that predates `modelUsage`: it had a legacy row but has no per-model split.
const RESULT_NO_MODEL_USAGE: &str = r#"{"type":"result","total_cost_usd":1.0,"num_turns":1,"usage":{"input_tokens":10}}"#;

async fn legacy_row(db: &SqlitePool, run: &str) {
    sqlx::query(
        "INSERT INTO run_usage (id, run_id, project_id, project_name, engine, model, total_tokens, \
         cost_usd, created_at) VALUES (?, ?, 'p', 'proj', 'claude', 'opus', 10, 9.9, '2026-10-10T00:00:00+00:00')",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(run)
    .execute(db)
    .await
    .unwrap();
}

async fn setting(db: &SqlitePool, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

async fn usage_rows(db: &SqlitePool, run: &str) -> Vec<(String, String, i64, f64, String)> {
    sqlx::query_as("SELECT id, model, total_tokens, cost_usd, created_at FROM run_usage WHERE run_id = ? ORDER BY rowid")
        .bind(run)
        .fetch_all(db)
        .await
        .unwrap()
}

/// A Claude run `BAD` with one legacy ledger row and a log with one result, whose rebuild
/// fails while the trigger is in place. Returns the log path (the caller removes it).
async fn failing_run(app: &AppDb) -> std::path::PathBuf {
    let log = std::env::temp_dir().join(format!("puppeteer-usage-log-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&log, LOG).unwrap();
    app.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/w/proj', 'c')").await;
    sqlx::query("INSERT INTO runs (id, project_id, type, engine, output_path, created_at) VALUES ('BAD', 'p', 'session', 'claude', ?, 'c')")
        .bind(log.to_string_lossy().to_string())
        .execute(&app.db)
        .await
        .unwrap();
    legacy_row(&app.db, "BAD").await;
    app.exec(
        "CREATE TRIGGER fail_bad_rebuild BEFORE DELETE ON run_usage WHEN OLD.run_id = 'BAD' \
         BEGIN SELECT RAISE(ABORT, 'boom'); END",
    )
    .await;
    log
}

/// A rebuild reads the run's rows before it replaces them; it waits for another writer
/// instead of failing with "database is locked".
#[tokio::test]
async fn rebuilding_a_run_waits_for_a_concurrent_writer() {
    let app = AppDb::open().await;
    legacy_row(&app.db, "R").await;
    let (turns, base) = turns_from_log(LOG);
    assert!(app.under_concurrent_writer(rebuild_run(&app.db, "R", &turns, base.as_ref())).await.unwrap());
    assert!(load_baseline(&app.db, "R").await.is_some());
    app.close().await;
}

#[tokio::test]
async fn a_failed_run_keeps_the_rebuild_open_and_is_retried() {
    let app = AppDb::open().await;
    let log = failing_run(&app).await;

    rebuild_from_logs(&app.db).await.unwrap();
    assert_eq!(setting(&app.db, REBUILD_KEY).await, None, "a failed run keeps the rebuild open");
    assert!(load_baseline(&app.db, "BAD").await.is_none());

    // The cause goes away; the next start rebuilds the run and closes the rebuild.
    app.exec("DROP TRIGGER fail_bad_rebuild").await;
    rebuild_from_logs(&app.db).await.unwrap();
    assert!(load_baseline(&app.db, "BAD").await.is_some());
    assert!(setting(&app.db, REBUILD_KEY).await.is_some());

    let _ = std::fs::remove_file(log);
    app.close().await;
}

#[tokio::test]
async fn the_rebuild_is_closed_after_three_failed_passes() {
    let app = AppDb::open().await;
    let log = failing_run(&app).await;

    for pass in 1..=2 {
        rebuild_from_logs(&app.db).await.unwrap();
        assert_eq!(setting(&app.db, REBUILD_KEY).await, None, "pass {pass}");
    }
    rebuild_from_logs(&app.db).await.unwrap();
    assert!(setting(&app.db, REBUILD_KEY).await.is_some(), "a run that always fails stops the retries");
    assert!(load_baseline(&app.db, "BAD").await.is_none());

    let _ = std::fs::remove_file(log);
    app.close().await;
}

/// A log without per-model usage has nothing to replace the legacy row with: the run keeps it.
#[tokio::test]
async fn a_log_without_per_model_usage_keeps_the_legacy_rows() {
    let app = AppDb::open().await;
    legacy_row(&app.db, "R").await;
    let before = usage_rows(&app.db, "R").await;
    let log = [r#"{"type":"system","subtype":"init","claude_code_version":"2.1.288"}"#, RESULT_NO_MODEL_USAGE].join("\n");
    let (turns, base) = turns_from_log(&log);
    assert!(!rebuild_run(&app.db, "R", &turns, base.as_ref()).await.unwrap());
    assert_eq!(before.len(), 1);
    assert_eq!(usage_rows(&app.db, "R").await, before);
    assert!(load_baseline(&app.db, "R").await.is_none());
    app.close().await;
}

/// One result lacking per-model usage leaves the whole run as it was, and the pass still closes.
#[tokio::test]
async fn a_log_with_one_result_lacking_per_model_usage_is_left_whole() {
    let app = AppDb::open().await;
    let log = std::env::temp_dir().join(format!("puppeteer-usage-log-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&log, [LOG, RESULT_NO_MODEL_USAGE].join("\n")).unwrap();
    app.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/w/proj', 'c')").await;
    sqlx::query("INSERT INTO runs (id, project_id, type, engine, output_path, created_at) VALUES ('M', 'p', 'session', 'claude', ?, 'c')")
        .bind(log.to_string_lossy().to_string())
        .execute(&app.db)
        .await
        .unwrap();
    legacy_row(&app.db, "M").await;
    legacy_row(&app.db, "M").await;
    let before = usage_rows(&app.db, "M").await;

    rebuild_from_logs(&app.db).await.unwrap();
    assert_eq!(usage_rows(&app.db, "M").await, before);
    assert!(load_baseline(&app.db, "M").await.is_none());
    assert!(setting(&app.db, REBUILD_KEY).await.is_some(), "a skipped run does not keep the rebuild open");

    let _ = std::fs::remove_file(log);
    app.close().await;
}
