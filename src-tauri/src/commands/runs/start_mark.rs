//! The `running` mark of a start (`start_run_inner`): kept apart so what a
//! first turn records can be tested without launching an engine.

use sqlx::sqlite::SqliteQueryResult;

use crate::db::Db;

/// Marks run `run_id` running with the engine, the exact model, effort and style
/// this turn runs with, started `at`. Only a row not running already changes:
/// the second half of the run claim (`runs::claim::won`).
pub(crate) async fn mark_running(
    db: &Db,
    run_id: &str,
    engine: &str,
    model: Option<&str>,
    effort: Option<&str>,
    style: Option<&str>,
    at: &str,
    account: Option<&str>,
) -> Result<SqliteQueryResult, sqlx::Error> {
    sqlx::query(
        // A fresh start is a fresh Codex thread, re-seeded by its own thread/start
        // developer instructions (the sidecar reports `_puppeteer_framing_seeded`).
        "UPDATE runs SET status = 'running', end_reason = NULL, interrupted_pending = 0, engine = ?, model = ?, effort = ?, style = ?, started_at = ?, last_activity_at = ?, framing_seeded = 0, \
         claude_account_id = CASE WHEN ? = 'claude' THEN COALESCE(?, claude_account_id) ELSE claude_account_id END, \
         codex_account_id = CASE WHEN ? = 'codex' THEN COALESCE(?, codex_account_id) ELSE codex_account_id END \
         WHERE id = ? AND status != 'running'",
    )
    .bind(engine)
    .bind(model)
    .bind(effort)
    .bind(style)
    .bind(at)
    .bind(at)
    .bind(engine)
    .bind(account)
    .bind(engine)
    .bind(account)
    .bind(run_id)
    .execute(db)
    .await
}
