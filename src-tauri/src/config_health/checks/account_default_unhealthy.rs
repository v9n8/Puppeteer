//! The default Claude / Codex account needs a new sign-in (`needs_login`) or
//! its last check failed (`error`, Claude only): every run that follows the
//! default will fail until the user fixes it in Settings.

use async_trait::async_trait;

use super::{db_error, ENGINES};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "account_default_unhealthy";
const MESSAGE: &str = "configHealth.issue.account_default_unhealthy";

pub(crate) struct AccountDefaultUnhealthy;

#[async_trait]
impl Check for AccountDefaultUnhealthy {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let mut out = Vec::new();
    for engine in ENGINES {
        let rows: Vec<(String, String, String)> = sqlx::query_as(&format!(
            "SELECT id, label, status FROM {engine}_accounts \
             WHERE is_default = 1 AND status IN ('needs_login', 'error') ORDER BY created_at"
        ))
        .fetch_all(db)
        .await
        .map_err(db_error)?;
        for (id, label, status) in rows {
            out.push(
                HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE, HealthEntity::new("account", &id, label))
                    .param("engine", engine)
                    .param("status", status)
                    .open("/settings/engines"),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::add_account;
    use crate::config_health::test_support::{exec, ids, memory_db, run};

    #[tokio::test]
    async fn reports_when_broken_for_both_engines() {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "codex", "x1", true).await;
        exec(&db, "UPDATE claude_accounts SET status = 'error'").await;
        exec(&db, "UPDATE codex_accounts SET status = 'needs_login'").await;
        let issues = run(&AccountDefaultUnhealthy, &db).await;
        assert_eq!(ids(&issues), ["account_default_unhealthy:c1", "account_default_unhealthy:x1"]);
        assert_eq!(issues[1].params["status"], "needs_login");
        assert!(issues[0].fix.is_none());
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "codex", "x1", true).await;
        // Not the default: only that account's own pins are affected.
        add_account(&db, "codex", "x2", false).await;
        exec(&db, "UPDATE codex_accounts SET status = 'needs_login' WHERE id = 'x2'").await;
        assert!(run(&AccountDefaultUnhealthy, &db).await.is_empty());
    }
}
