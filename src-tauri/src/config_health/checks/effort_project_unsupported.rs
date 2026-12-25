//! A project that fixes its engine has a default effort that engine cannot
//! take (an unknown level, or `max` on Codex). The sidecar drops it and the
//! engine's own default applies, so this only tells the user.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, engine, project_route};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;

pub(crate) const NAME: &str = "effort_project_unsupported";
const MESSAGE: &str = "configHealth.issue.effort_project_unsupported";
const FIX: &str = "clear_project_effort";
const FIX_LABEL: &str = "configHealth.fix.clear_project_effort";

pub(crate) struct EffortProjectUnsupported;

#[async_trait]
impl Check for EffortProjectUnsupported {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// The engine's own levels (`runs::effort_levels`, the run clamp's rule) for
/// its default model.
fn unsupported(engine: &str, effort: &str) -> bool {
    !crate::runs::effort_levels::levels_for(engine, None, &[]).contains(&effort)
}

fn rows_sql(one_project: bool) -> String {
    format!(
        "SELECT id, name, TRIM(default_engine_override), TRIM(default_effort) FROM projects \
         WHERE deleted_at IS NULL AND TRIM(COALESCE(default_engine_override, '')) <> '' \
         AND TRIM(COALESCE(default_effort, '')) <> ''{} ORDER BY name",
        if one_project { " AND id = ?" } else { "" }
    )
}

/// Only for an engine the app knows: an unknown one is another check's issue.
fn is_broken((_, _, value, effort): &(String, String, String, String)) -> bool {
    engine(value).is_some_and(|engine| unsupported(engine, effort))
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, String, String)> =
        sqlx::query_as(&rows_sql(false)).fetch_all(db).await.map_err(db_error)?;
    Ok(rows
        .into_iter()
        .filter(is_broken)
        .map(|(id, name, engine, effort)| {
            HealthIssue::new(NAME, &id, Severity::Info, MESSAGE, HealthEntity::new("project", &id, name))
                .project(&id)
                .param("engine", engine)
                .param("effort", effort)
                .fix(FIX, FIX_LABEL, false)
                .open(project_route(&id, "session"))
        })
        .collect())
}

async fn broken(conn: &mut SqliteConnection, key: &str) -> Result<Option<(String, String, String, String)>, String> {
    let row: Option<(String, String, String, String)> =
        sqlx::query_as(&rows_sql(true)).bind(key).fetch_optional(&mut *conn).await.map_err(db_error)?;
    Ok(row.filter(is_broken))
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    Ok(broken(conn, key).await?.map(|(_, name, ..)| ImpactPlan::new(FIX, name).finish()))
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    let Some((_, _, _, effort)) = broken(conn, key).await? else { return Ok(()) };
    sqlx::query("UPDATE projects SET default_effort = NULL WHERE id = ? AND TRIM(default_effort) = ?")
        .bind(key)
        .bind(effort)
        .execute(&mut *conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{ids, memory_db, project, run, set_project};

    async fn with(db: &Db, id: &str, engine: Option<&str>, effort: &str) {
        project(db, id, id, &format!("/x/{id}")).await;
        set_project(db, id, "default_engine_override", engine).await;
        set_project(db, id, "default_effort", Some(effort)).await;
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        with(&db, "a", Some("codex"), "max").await;
        with(&db, "b", Some("claude"), "turbo").await;
        let issues = run(&EffortProjectUnsupported, &db).await;
        assert_eq!(ids(&issues), ["effort_project_unsupported:a", "effort_project_unsupported:b"]);
        assert_eq!(issues[0].severity, Severity::Info);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        with(&db, "a", Some("claude"), "max").await;
        with(&db, "b", Some("codex"), "xhigh").await;
        // No fixed engine: the engine is only known at start (QĐ-14).
        with(&db, "c", None, "max").await;
        assert!(run(&EffortProjectUnsupported, &db).await.is_empty());
    }
}
