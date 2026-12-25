//! A project's default Claude / Codex model is no longer offered: the last
//! good scan does not list it, or Settings › Model / the project's own list
//! turns it off. New sessions then silently start on another model. Judged
//! only on a ready catalog (never while it scans or before its first scan).

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, engine, project_models, project_plan, project_route, split_key, ENGINES};
use crate::commands::models::ModelCaches;
use crate::config_health::fixes::FixCtx;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;
use crate::model_policy::{self, EnabledModels};

pub(crate) const NAME: &str = "model_project_default_unlisted";
const MESSAGE: &str = "configHealth.issue.model_project_default_unlisted";
const FIX: &str = "clear_project_default_model";
const FIX_LABEL: &str = "configHealth.fix.clear_project_default_model";

pub(crate) struct ModelProjectDefaultUnlisted;

#[async_trait]
impl Check for ModelProjectDefaultUnlisted {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// `(id, name, model, own list, pinned account)`.
type Row = (String, String, String, Option<String>, Option<String>);

fn rows_sql(engine: &str, one_project: bool) -> String {
    format!(
        "SELECT id, name, TRIM(default_model_{engine}), enabled_models, {engine}_account_id FROM projects \
         WHERE deleted_at IS NULL AND TRIM(COALESCE(default_model_{engine}, '')) <> ''{} ORDER BY name",
        if one_project { " AND id = ?" } else { "" }
    )
}

/// The default is not among the models the project may pick (a Claude alias
/// counts by the id it runs).
fn unlisted(caches: &ModelCaches, global: &EnabledModels, engine: &str, row: &Row) -> bool {
    let (_, _, model, own, pinned) = row;
    let Some(ids) = project_models(caches, global, own.as_deref(), engine, pinned.as_deref()) else {
        return false;
    };
    let resolved = if engine == "claude" { global.resolve_alias(model) } else { model.as_str() };
    !ids.iter().any(|id| id == model || id == resolved)
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let caches = crate::commands::models::snapshot(db).await?;
    let global = model_policy::load_enabled(db).await;
    let mut out = Vec::new();
    for engine in ENGINES {
        let rows: Vec<Row> = sqlx::query_as(&rows_sql(engine, false)).fetch_all(db).await.map_err(db_error)?;
        for row in rows.iter().filter(|row| unlisted(&caches, &global, engine, row)) {
            let (id, name, model, _, _) = row;
            out.push(
                HealthIssue::new(NAME, &format!("{id}:{engine}"), Severity::Warn, MESSAGE, HealthEntity::new("project", id, name))
                    .project(id)
                    .param("engine", engine)
                    .param("model", model)
                    .fix(FIX, FIX_LABEL, true)
                    .open(project_route(id, "session")),
            );
        }
    }
    Ok(out)
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, ctx: &FixCtx, key: &str) -> Result<Option<ImpactPlan>, String> {
    let Some((project_id, engine)) = split_key(key).and_then(|(p, e)| Some((p, engine(e)?))) else {
        return Ok(None);
    };
    let row: Option<Row> =
        sqlx::query_as(&rows_sql(engine, true)).bind(project_id).fetch_optional(&mut *conn).await.map_err(db_error)?;
    let Some(row) = row.filter(|row| unlisted(&ctx.caches, &ctx.enabled, engine, row)) else {
        return Ok(None);
    };
    // Without a project default, a session takes the app's (Settings › Engines).
    let to: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(format!("{engine}_model"))
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_error)?;
    let (_, name, model, _, _) = &row;
    let to = to.unwrap_or_default();
    project_plan(conn, FIX, project_id, name, model, &to, Some(engine), &[("engine", engine)]).await.map(Some)
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    let Some((project_id, engine)) = split_key(key).and_then(|(p, e)| Some((p, engine(e)?))) else {
        return Err(format!("health_issue_invalid: {key}"));
    };
    sqlx::query(&format!("UPDATE projects SET default_model_{engine} = NULL WHERE id = ?"))
        .bind(project_id)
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
        set(&db, "enabled_models", r#"{"claude":["claude-a-1"],"codex":null}"#).await;
        db
    }

    /// Written after the last scan (an import, another writer): a completed scan
    /// clears the defaults it dropped itself (`catalog` → `project_defaults`).
    async fn defaults(db: &Db) {
        set_project(db, "p1", "default_model_claude", Some("claude-gone-1")).await;
        set_project(db, "p1", "default_model_codex", Some("gpt-gone")).await;
        // Listed, but Settings › Model turns it off.
        set_project(db, "p2", "default_model_claude", Some("claude-b-1")).await;
    }

    #[tokio::test]
    async fn reports_when_broken_for_both_engines() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1", "claude-b-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        defaults(&db).await;
        let issues = run(&ModelProjectDefaultUnlisted, &db).await;
        let mut found = ids(&issues);
        found.sort();
        assert_eq!(
            found,
            [
                "model_project_default_unlisted:p1:claude",
                "model_project_default_unlisted:p1:codex",
                "model_project_default_unlisted:p2:claude"
            ]
        );
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1", "claude-gone-1"], None).await;
        scanned(&db, "codex", &["gpt-gone"], None).await;
        defaults(&db).await;
        set_project(&db, "p2", "default_model_claude", Some("claude-a-1")).await;
        set(&db, "enabled_models", r#"{"claude":null,"codex":null}"#).await;
        assert!(run(&ModelProjectDefaultUnlisted, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_while_scanning() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        mark_scanning(&db, "claude").await;
        mark_scanning(&db, "codex").await;
        defaults(&db).await;
        assert!(run(&ModelProjectDefaultUnlisted, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_when_absent() {
        let db = setup().await;
        defaults(&db).await;
        assert!(run(&ModelProjectDefaultUnlisted, &db).await.is_empty());
    }
}
