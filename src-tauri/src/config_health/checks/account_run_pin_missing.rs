//! An unfinished run (running, or waiting to be resumed) pins an account that
//! no longer exists, so a resume would fail. Clearing the pin lets it resume on
//! the engine's default account.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, ENGINES};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;

pub(crate) const NAME: &str = "account_run_pin_missing";
const MESSAGE: &str = "configHealth.issue.account_run_pin_missing";
const FIX: &str = "clear_run_account_pin";
const FIX_LABEL: &str = "configHealth.fix.clear_run_account_pin";

pub(crate) struct AccountRunPinMissing;

#[async_trait]
impl Check for AccountRunPinMissing {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// Unfinished = the definition storage cleanup uses (`storage_cleanup`).
fn missing_sql(engine: &str, one_run: bool) -> String {
    format!(
        "SELECT r.id, r.project_id, COALESCE(NULLIF(TRIM(r.title), ''), r.id), r.{engine}_account_id FROM runs r \
         WHERE (r.status = 'running' OR r.interrupted_pending = 1) AND r.engine = '{engine}' \
         AND r.{engine}_account_id IS NOT NULL \
         AND NOT EXISTS (SELECT 1 FROM {engine}_accounts a WHERE a.id = r.{engine}_account_id){} ORDER BY r.created_at",
        if one_run { " AND r.id = ?" } else { "" }
    )
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let mut out = Vec::new();
    for engine in ENGINES {
        let rows: Vec<(String, String, String, String)> =
            sqlx::query_as(&missing_sql(engine, false)).fetch_all(db).await.map_err(db_error)?;
        for (id, project_id, title, account) in rows {
            out.push(
                HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE, HealthEntity::new("run", &id, title))
                    .project(&project_id)
                    .param("engine", engine)
                    .param("account", account)
                    .fix(FIX, FIX_LABEL, false)
                    .open(format!("/projects/{project_id}/run/{id}")),
            );
        }
    }
    Ok(out)
}

/// The run row, if it still has the problem: `(engine, title)`.
async fn broken(conn: &mut SqliteConnection, run_id: &str) -> Result<Option<(&'static str, String)>, String> {
    for engine in ENGINES {
        let row: Option<(String, String, String, String)> =
            sqlx::query_as(&missing_sql(engine, true)).bind(run_id).fetch_optional(&mut *conn).await.map_err(db_error)?;
        if let Some((_, _, title, _)) = row {
            return Ok(Some((engine, title)));
        }
    }
    Ok(None)
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    Ok(broken(conn, key).await?.map(|(_, title)| ImpactPlan::new(FIX, title).finish()))
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    let Some((engine, _)) = broken(conn, key).await? else { return Ok(()) };
    sqlx::query(&format!("UPDATE runs SET {engine}_account_id = NULL WHERE id = ?"))
        .bind(key)
        .execute(&mut *conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::add_account;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run};

    async fn add_run(db: &Db, id: &str, engine: &str, status: &str, pending: i64, account: &str) {
        sqlx::query(&format!(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, interrupted_pending, {engine}_account_id) \
             VALUES (?, 'p1', 'chat', ?, ?, 'c', ?, ?)"
        ))
        .bind(id)
        .bind(status)
        .bind(engine)
        .bind(pending)
        .bind(account)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn reports_when_broken_for_both_engines() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        add_run(&db, "r1", "claude", "running", 0, "gone-c").await;
        add_run(&db, "r2", "codex", "cancelled", 1, "gone-x").await;
        let issues = run(&AccountRunPinMissing, &db).await;
        assert_eq!(ids(&issues), ["account_run_pin_missing:r1", "account_run_pin_missing:r2"]);
        assert_eq!(issues[1].params["engine"], "codex");
        assert_eq!(issues[0].open_target.as_deref(), Some("/projects/p1/run/r1"));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "codex", "x1", true).await;
        add_run(&db, "r1", "claude", "running", 0, "c1").await;
        add_run(&db, "r2", "codex", "running", 0, "x1").await;
        // Finished: nothing will resume it.
        add_run(&db, "r3", "claude", "completed", 0, "gone").await;
        exec(&db, "UPDATE runs SET finished_at = 'f' WHERE id = 'r3'").await;
        assert!(run(&AccountRunPinMissing, &db).await.is_empty());
    }
}
