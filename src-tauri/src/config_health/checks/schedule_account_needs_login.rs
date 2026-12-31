//! The account an enabled schedule's next firing runs on (its own pin, else the
//! Project's, else the default) needs a new sign-in. The status may be stale, so
//! the start is not blocked: if it is really signed out, the firing fails. No
//! fix: only the user can sign in again.

use async_trait::async_trait;

use super::{db_error, effective_account, schedule_rows};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "schedule_account_needs_login";
const MESSAGE: &str = "configHealth.issue.schedule_account_needs_login";

pub(crate) struct ScheduleAccountNeedsLogin;

#[async_trait]
impl Check for ScheduleAccountNeedsLogin {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let mut out = Vec::new();
    for row in schedule_rows(db).await? {
        let Some((account, source)) = effective_account(db, &row).await? else { continue };
        let table = if row.engine == "codex" { "codex_accounts" } else { "claude_accounts" };
        let label: Option<String> =
            sqlx::query_scalar(&format!("SELECT label FROM {table} WHERE id = ? AND status = 'needs_login'"))
                .bind(&account)
                .fetch_optional(db)
                .await
                .map_err(db_error)?;
        let Some(label) = label else { continue };
        out.push(
            HealthIssue::new(NAME, &row.id, Severity::Warn, MESSAGE, HealthEntity::new("schedule", &row.id, &row.name))
                .project(&row.project_id)
                .param("schedule", &row.name)
                .param("project", &row.project)
                .param("engine", row.engine)
                .param("account", label)
                .param("source", source)
                .open("/settings/engines"),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::add_account;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, schedule, set_project};

    async fn setup() -> Db {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "claude", "c2", false).await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Docs", "/x/docs").await;
        db
    }

    #[tokio::test]
    async fn reports_the_account_the_run_uses() {
        let db = setup().await;
        exec(&db, "UPDATE claude_accounts SET status = 'needs_login' WHERE id = 'c2'").await;
        exec(&db, "UPDATE codex_accounts SET status = 'needs_login' WHERE id = 'x1'").await;
        // Own pin on c2.
        schedule(&db, "s1", "p1", "Own", Some("claude")).await;
        exec(&db, "UPDATE schedules SET account_id = 'c2' WHERE id = 's1'").await;
        // Follows p2, linked to c2.
        schedule(&db, "s2", "p2", "Linked", Some("claude")).await;
        set_project(&db, "p2", "claude_account_id", Some("c2")).await;
        // Follows the default Codex account.
        schedule(&db, "s3", "p1", "Default", Some("codex")).await;
        let issues = run(&ScheduleAccountNeedsLogin, &db).await;
        let mut found: Vec<(&str, &str, &str)> =
            issues.iter().map(|i| (i.entity.id.as_str(), i.params["source"].as_str(), i.params["account"].as_str())).collect();
        found.sort();
        assert_eq!(found, [("s1", "schedule", "claude c2"), ("s2", "project", "claude c2"), ("s3", "default", "codex x1")]);
        assert!(issues.iter().all(|i| i.severity == Severity::Warn && i.fix.is_none()));
        assert_eq!(issues[0].open_target.as_deref(), Some("/settings/engines"));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = setup().await;
        exec(&db, "UPDATE claude_accounts SET status = 'error' WHERE id = 'c1'").await;
        exec(&db, "UPDATE claude_accounts SET status = 'unknown' WHERE id = 'c2'").await;
        // Not the account this schedule uses.
        add_account(&db, "codex", "x2", false).await;
        exec(&db, "UPDATE codex_accounts SET status = 'needs_login' WHERE id = 'x2'").await;
        schedule(&db, "s1", "p1", "Default", Some("claude")).await;
        schedule(&db, "s2", "p1", "Own", Some("claude")).await;
        exec(&db, "UPDATE schedules SET account_id = 'c2' WHERE id = 's2'").await;
        schedule(&db, "s3", "p1", "Codex", Some("codex")).await;
        // Off: never fires.
        schedule(&db, "off", "p1", "Off", Some("codex")).await;
        exec(&db, "UPDATE schedules SET account_id = 'x2', enabled = 0 WHERE id = 'off'").await;
        assert!(ids(&run(&ScheduleAccountNeedsLogin, &db).await).is_empty());
    }
}
