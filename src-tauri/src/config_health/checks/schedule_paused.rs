//! A schedule the app paused on its own (`paused_reason`, set after repeated
//! failures): it will not fire until the user looks at it.

use async_trait::async_trait;

use super::db_error;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "schedule_paused";
const MESSAGE: &str = "configHealth.issue.schedule_paused";

pub(crate) struct SchedulePaused;

#[async_trait]
impl Check for SchedulePaused {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT s.id, s.name, s.project_id, p.name, s.paused_reason, s.last_message \
         FROM schedules s JOIN projects p ON p.id = s.project_id \
         WHERE s.paused_reason IS NOT NULL AND s.deleted_at IS NULL AND p.deleted_at IS NULL \
         ORDER BY p.name, s.name",
    )
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    Ok(rows
        .into_iter()
        .map(|(id, name, project_id, project, reason, last_message)| {
            HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE, HealthEntity::new("schedule", &id, &name))
                .project(project_id)
                .param("schedule", name)
                .param("project", project)
                .param("reason", reason)
                .param("last_message", last_message.unwrap_or_default())
                .open("/schedules")
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, schedule};
    use crate::schedules::pause::REPEATED_FAILURES;

    /// The value CG-10's pause writes.
    async fn pause(db: &Db, id: &str) {
        sqlx::query("UPDATE schedules SET paused_reason = ? WHERE id = ?").bind(REPEATED_FAILURES).bind(id).execute(db).await.unwrap();
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        schedule(&db, "s1", "p1", "Nightly", None).await;
        pause(&db, "s1").await;
        exec(&db, "UPDATE schedules SET last_message = 'boom' WHERE id = 's1'").await;
        let issues = run(&SchedulePaused, &db).await;
        assert_eq!(ids(&issues), ["schedule_paused:s1"]);
        assert_eq!(issues[0].params["last_message"], "boom");
        assert_eq!(issues[0].project_id.as_deref(), Some("p1"));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        schedule(&db, "s1", "p1", "Nightly", None).await;
        schedule(&db, "s2", "p1", "Trashed", None).await;
        pause(&db, "s2").await;
        exec(&db, "UPDATE schedules SET deleted_at = 'd' WHERE id = 's2'").await;
        assert!(run(&SchedulePaused, &db).await.is_empty());
    }
}
