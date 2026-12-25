//! A project fixes its engine (`default_engine_override`) to one that is
//! unknown or has no model it may pick on a ready catalog: its new sessions
//! cannot start. Clearing the override makes it follow the app's engine.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, engine, project_models, project_plan, project_route};
use crate::commands::models::ModelCaches;
use crate::config_health::fixes::FixCtx;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;
use crate::model_policy::{self, EnabledModels};

pub(crate) const NAME: &str = "engine_project_override_unavailable";
const MESSAGE: &str = "configHealth.issue.engine_project_override_unavailable";
const FIX: &str = "clear_project_engine_override";
const FIX_LABEL: &str = "configHealth.fix.clear_project_engine_override";

pub(crate) struct EngineProjectOverrideUnavailable;

#[async_trait]
impl Check for EngineProjectOverrideUnavailable {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// `(id, name, override, own list, claude pin, codex pin)`.
type Row = (String, String, String, Option<String>, Option<String>, Option<String>);

fn rows_sql(one_project: bool) -> String {
    format!(
        "SELECT id, name, TRIM(default_engine_override), enabled_models, claude_account_id, codex_account_id \
         FROM projects WHERE deleted_at IS NULL AND TRIM(COALESCE(default_engine_override, '')) <> ''{} ORDER BY name",
        if one_project { " AND id = ?" } else { "" }
    )
}

fn unavailable(caches: &ModelCaches, global: &EnabledModels, row: &Row) -> bool {
    let (_, _, value, own, claude_pin, codex_pin) = row;
    let Some(engine) = engine(value) else { return true };
    let pinned = if engine == "claude" { claude_pin } else { codex_pin };
    project_models(caches, global, own.as_deref(), engine, pinned.as_deref()).is_some_and(|ids| ids.is_empty())
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<Row> = sqlx::query_as(&rows_sql(false)).fetch_all(db).await.map_err(db_error)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let caches = crate::commands::models::snapshot(db).await?;
    let global = model_policy::load_enabled(db).await;
    Ok(rows
        .iter()
        .filter(|row| unavailable(&caches, &global, row))
        .map(|(id, name, value, ..)| {
            HealthIssue::new(NAME, id, Severity::Warn, MESSAGE, HealthEntity::new("project", id, name))
                .project(id)
                .param("engine", value)
                .fix(FIX, FIX_LABEL, true)
                .open(project_route(id, "session"))
        })
        .collect())
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, ctx: &FixCtx, key: &str) -> Result<Option<ImpactPlan>, String> {
    let row: Option<Row> = sqlx::query_as(&rows_sql(true)).bind(key).fetch_optional(&mut *conn).await.map_err(db_error)?;
    let Some((_, name, value, ..)) = row.filter(|row| unavailable(&ctx.caches, &ctx.enabled, row)) else {
        return Ok(None);
    };
    let global: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_engine'")
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_error)?;
    let to = global.filter(|g| !g.trim().is_empty()).unwrap_or_else(|| "claude".to_string());
    // Only schedules without their own engine follow the project's.
    project_plan(conn, FIX, key, &name, &value, &to, None, &[]).await.map(Some)
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    sqlx::query("UPDATE projects SET default_engine_override = NULL WHERE id = ?")
        .bind(key)
        .execute(&mut *conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::{add_account, scanned};
    use crate::config_health::test_support::{ids, mark_scanning, memory_db, project, run, set, set_project};

    async fn setup() -> Db {
        let db = memory_db().await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Docs", "/x/docs").await;
        project(&db, "p3", "Blog", "/x/blog").await;
        set_project(&db, "p1", "default_engine_override", Some("codex")).await;
        set_project(&db, "p2", "default_engine_override", Some("gemini")).await;
        set_project(&db, "p3", "default_engine_override", Some("claude")).await;
        // Codex: nothing on in this project's list.
        set_project(&db, "p1", "enabled_models", Some(r#"{"codex":["gpt-b"]}"#)).await;
        set(&db, "enabled_models", r#"{"claude":null,"codex":["gpt-a"]}"#).await;
        db
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a", "gpt-b"], None).await;
        let issues = run(&EngineProjectOverrideUnavailable, &db).await;
        assert_eq!(ids(&issues), ["engine_project_override_unavailable:p2", "engine_project_override_unavailable:p1"]);
        assert_eq!(issues[0].params["engine"], "gemini");
    }

    #[tokio::test]
    async fn reports_claude_with_nothing_on() {
        let db = setup().await;
        set(&db, "enabled_models", r#"{"claude":[],"codex":null}"#).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a", "gpt-b"], None).await;
        let issues = run(&EngineProjectOverrideUnavailable, &db).await;
        assert_eq!(ids(&issues), ["engine_project_override_unavailable:p3", "engine_project_override_unavailable:p2"]);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = setup().await;
        set_project(&db, "p2", "default_engine_override", None).await;
        set_project(&db, "p1", "enabled_models", None).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        assert!(run(&EngineProjectOverrideUnavailable, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_while_scanning() {
        let db = setup().await;
        set_project(&db, "p2", "default_engine_override", None).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        mark_scanning(&db, "codex").await;
        assert!(run(&EngineProjectOverrideUnavailable, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_when_absent() {
        let db = setup().await;
        set_project(&db, "p2", "default_engine_override", None).await;
        assert!(run(&EngineProjectOverrideUnavailable, &db).await.is_empty());
    }
}
