//! A project pins a Claude / Codex account that no longer exists. Its runs
//! cannot start on that account; clearing the pin makes them follow the
//! engine's default account.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, engine, project_plan, project_route, split_key, ENGINES};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;

pub(crate) const NAME: &str = "account_project_pin_missing";
const MESSAGE: &str = "configHealth.issue.account_project_pin_missing";
const FIX: &str = "clear_project_account_pin";
const FIX_LABEL: &str = "configHealth.fix.clear_project_account_pin";

pub(crate) struct AccountProjectPinMissing;

#[async_trait]
impl Check for AccountProjectPinMissing {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

fn missing_sql(engine: &str, one_project: bool) -> String {
    format!(
        "SELECT p.id, p.name, p.{engine}_account_id FROM projects p WHERE p.deleted_at IS NULL \
         AND p.{engine}_account_id IS NOT NULL \
         AND NOT EXISTS (SELECT 1 FROM {engine}_accounts a WHERE a.id = p.{engine}_account_id){} ORDER BY p.name",
        if one_project { " AND p.id = ?" } else { "" }
    )
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let mut out = Vec::new();
    for engine in ENGINES {
        let rows: Vec<(String, String, String)> =
            sqlx::query_as(&missing_sql(engine, false)).fetch_all(db).await.map_err(db_error)?;
        for (id, name, account) in rows {
            out.push(
                HealthIssue::new(NAME, &format!("{id}:{engine}"), Severity::Error, MESSAGE, HealthEntity::new("project", &id, name))
                    .project(&id)
                    .param("engine", engine)
                    .param("account", account)
                    .fix(FIX, FIX_LABEL, true)
                    .open(project_route(&id, "accounts")),
            );
        }
    }
    Ok(out)
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    let Some((project_id, engine)) = split_key(key).and_then(|(p, e)| Some((p, engine(e)?))) else {
        return Ok(None);
    };
    let row: Option<(String, String, String)> =
        sqlx::query_as(&missing_sql(engine, true)).bind(project_id).fetch_optional(&mut *conn).await.map_err(db_error)?;
    let Some((_, name, account)) = row else { return Ok(None) };
    let default: Option<String> = sqlx::query_scalar(&format!(
        "SELECT label FROM {engine}_accounts WHERE is_default = 1 ORDER BY created_at LIMIT 1"
    ))
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error)?;
    let to = default.unwrap_or_default();
    project_plan(conn, FIX, project_id, &name, &account, &to, Some(engine), &[("engine", engine)]).await.map(Some)
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    let Some((project_id, engine)) = split_key(key).and_then(|(p, e)| Some((p, engine(e)?))) else {
        return Err(format!("health_issue_invalid: {key}"));
    };
    sqlx::query(&format!(
        "UPDATE projects SET {engine}_account_id = NULL WHERE id = ? \
         AND NOT EXISTS (SELECT 1 FROM {engine}_accounts a WHERE a.id = projects.{engine}_account_id)"
    ))
    .bind(project_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::add_account;
    use crate::config_health::test_support::{ids, memory_db, project, run, set_project};

    #[tokio::test]
    async fn reports_when_broken_for_both_engines() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        set_project(&db, "p1", "claude_account_id", Some("gone-c")).await;
        set_project(&db, "p1", "codex_account_id", Some("gone-x")).await;
        let issues = run(&AccountProjectPinMissing, &db).await;
        assert_eq!(ids(&issues), ["account_project_pin_missing:p1:claude", "account_project_pin_missing:p1:codex"]);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[1].params["account"], "gone-x");
        assert_eq!(issues[0].fix.as_ref().map(|f| f.impact), Some(true));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Trashed", "/x/old").await;
        set_project(&db, "p1", "claude_account_id", Some("c1")).await;
        set_project(&db, "p1", "codex_account_id", Some("x1")).await;
        set_project(&db, "p2", "claude_account_id", Some("gone")).await;
        set_project(&db, "p2", "deleted_at", Some("2026-12-01T00:00:00Z")).await;
        assert!(run(&AccountProjectPinMissing, &db).await.is_empty());
    }
}
