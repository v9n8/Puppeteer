//! An enabled schedule pins a Claude / Codex account that no longer exists (an
//! import, a sync). Its firing does not fail: it follows the Project's account,
//! else the default one, with a note in the Session's log
//! (`schedules::pins::resolve`). Clearing the pin makes that explicit. Only the
//! schedule's own pin: a dangling Project link is `account_project_pin_missing`'s.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, engine, schedule_route, schedule_rows, split_key};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::{ImpactAction, ImpactItem, ImpactKind, ImpactPlan};

pub(crate) const NAME: &str = "schedule_account_pin_missing";
const MESSAGE: &str = "configHealth.issue.schedule_account_pin_missing";
const FIX: &str = "clear_schedule_account_pin";
const FIX_LABEL: &str = "configHealth.fix.clear_schedule_account_pin";

pub(crate) struct ScheduleAccountPinMissing;

#[async_trait]
impl Check for ScheduleAccountPinMissing {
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
        let Some(account) = row.account_id.as_deref() else { continue };
        if crate::schedules::pins::account_exists(db, row.engine, account).await? {
            continue;
        }
        // The engine is part of the key: the fix checks the pin against that engine's accounts.
        let key = format!("{}:{}", row.id, row.engine);
        out.push(
            HealthIssue::new(NAME, &key, Severity::Warn, MESSAGE, HealthEntity::new("schedule", &row.id, &row.name))
                .project(&row.project_id)
                .param("schedule", &row.name)
                .param("project", &row.project)
                .param("engine", row.engine)
                .param("account", account)
                .fix(FIX, FIX_LABEL, true)
                .open(schedule_route(&row.id)),
        );
    }
    Ok(out)
}

/// The schedule of `key` while it is still enabled on `engine` (its own, or none
/// stored) with a pin `engine` has no account for: `(name, project id)`.
fn dangling_sql(engine: &str) -> String {
    format!(
        "SELECT s.name, s.project_id FROM schedules s JOIN projects p ON p.id = s.project_id \
         WHERE s.id = ? AND s.enabled = 1 AND s.proposed = 0 AND s.deleted_at IS NULL AND p.deleted_at IS NULL \
         AND TRIM(COALESCE(s.engine, '')) IN ('', '{engine}') AND TRIM(COALESCE(s.account_id, '')) <> '' \
         AND NOT EXISTS (SELECT 1 FROM {engine}_accounts a WHERE a.id = TRIM(s.account_id))"
    )
}

fn parse(key: &str) -> Option<(&str, &'static str)> {
    split_key(key).and_then(|(id, e)| Some((id, engine(e)?)))
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    let Some((id, engine)) = parse(key) else { return Ok(None) };
    let row: Option<(String, String)> =
        sqlx::query_as(&dangling_sql(engine)).bind(id).fetch_optional(&mut *conn).await.map_err(db_error)?;
    let Some((name, project_id)) = row else { return Ok(None) };
    let mut plan = ImpactPlan::new(FIX, &name);
    plan.push(ImpactItem::new(ImpactKind::Schedule, id, &name, ImpactAction::Clear).project(project_id).param("engine", engine));
    Ok(Some(plan.finish()))
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    let Some((id, engine)) = parse(key) else {
        return Err(format!("health_issue_invalid: {key}"));
    };
    sqlx::query(&format!(
        "UPDATE schedules SET account_id = NULL WHERE id = ? \
         AND NOT EXISTS (SELECT 1 FROM {engine}_accounts a WHERE a.id = TRIM(schedules.account_id))"
    ))
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::add_account;
    use crate::config_health::fixes;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, schedule, set_project};

    async fn setup() -> Db {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        db
    }

    async fn pin(db: &Db, id: &str, account: &str) {
        exec(db, &format!("UPDATE schedules SET account_id = '{account}' WHERE id = '{id}'")).await;
    }

    async fn account_of(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT account_id FROM schedules WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn reports_dangling_own_pin_for_both_engines() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", Some("claude")).await;
        schedule(&db, "s2", "p1", "Weekly", Some("codex")).await;
        pin(&db, "s1", "gone-c").await;
        pin(&db, "s2", "gone-x").await;
        let issues = run(&ScheduleAccountPinMissing, &db).await;
        assert_eq!(ids(&issues), ["schedule_account_pin_missing:s1:claude", "schedule_account_pin_missing:s2:codex"]);
        assert_eq!(issues[0].severity, Severity::Warn);
        assert_eq!((issues[0].entity.kind.as_str(), issues[0].entity.id.as_str()), ("schedule", "s1"));
        assert_eq!(issues[1].params["account"], "gone-x");
        assert_eq!(issues[0].fix.as_ref().map(|f| f.impact), Some(true));
        assert_eq!(issues[0].open_target.as_deref(), Some("/schedules?id=s1"));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = setup().await;
        project(&db, "p2", "Gone", "/x/gone").await;
        for (id, project_id) in [("live", "p1"), ("none", "p1"), ("off", "p1"), ("proposed", "p1"), ("trashed", "p1"), ("orphan", "p2")] {
            schedule(&db, id, project_id, id, Some("claude")).await;
            pin(&db, id, if id == "live" { "c1" } else { "gone" }).await;
        }
        exec(&db, "UPDATE schedules SET account_id = NULL WHERE id = 'none'").await;
        exec(&db, "UPDATE schedules SET enabled = 0 WHERE id = 'off'").await;
        exec(&db, "UPDATE schedules SET proposed = 1 WHERE id = 'proposed'").await;
        exec(&db, "UPDATE schedules SET deleted_at = 'd' WHERE id = 'trashed'").await;
        exec(&db, "UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'").await;
        // A follower of a dangling Project link: that link is the project check's issue.
        schedule(&db, "follower", "p1", "Follower", Some("claude")).await;
        set_project(&db, "p1", "claude_account_id", Some("gone-p")).await;
        assert!(run(&ScheduleAccountPinMissing, &db).await.is_empty());
    }

    #[tokio::test]
    async fn fix_clears_only_the_dangling_pin() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", Some("claude")).await;
        pin(&db, "s1", "gone-c").await;
        let id = "schedule_account_pin_missing:s1:claude";
        let plan = fixes::preview(&db, id).await.unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].kind, ImpactKind::Schedule);
        assert_eq!(plan.items[0].action, ImpactAction::Clear);
        assert_eq!(plan.items[0].label, "Nightly");
        fixes::apply(&db, id, Some(&plan.fingerprint)).await.unwrap();
        assert_eq!(account_of(&db, "s1").await, None);
        // The account came back between the preview and the fix: nothing to clear.
        pin(&db, "s1", "gone-c").await;
        let plan = fixes::preview(&db, id).await.unwrap();
        add_account(&db, "claude", "gone-c", false).await;
        let error = fixes::apply(&db, id, Some(&plan.fingerprint)).await.err().unwrap();
        assert!(error.starts_with("issue_resolved:"), "{error}");
        assert_eq!(account_of(&db, "s1").await.as_deref(), Some("gone-c"));
    }
}
