//! A project's own model list (Project › Model) shares no model with
//! Settings › Model any more, so its sessions only get "Default (engine
//! picks)". A list the project left empty on purpose is not reported. Judged
//! only on a ready catalog, like the other model checks.

use async_trait::async_trait;

use super::{catalog_key, catalog_state, db_error, project_route, CatalogState, ENGINES};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::model_policy::{self, EnabledModels};

pub(crate) const NAME: &str = "model_project_list_empty";
const MESSAGE: &str = "configHealth.issue.model_project_list_empty";

pub(crate) struct ModelProjectListEmpty;

#[async_trait]
impl Check for ModelProjectListEmpty {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, name, enabled_models, claude_account_id, codex_account_id FROM projects \
         WHERE deleted_at IS NULL AND enabled_models IS NOT NULL ORDER BY name",
    )
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let caches = crate::commands::models::snapshot(db).await?;
    let global = model_policy::load_enabled(db).await;
    let mut out = Vec::new();
    for engine in ENGINES {
        for (id, name, raw, claude_pin, codex_pin) in &rows {
            let pinned = if engine == "claude" { claude_pin } else { codex_pin };
            let own = EnabledModels::parse(Some(raw));
            if own.list(engine).is_none_or(|ids| ids.is_empty()) {
                continue;
            }
            let both = model_policy::intersect(&global, Some(&own));
            if both.list(engine).is_some_and(|ids| !ids.is_empty()) {
                continue;
            }
            let key = catalog_key(&caches, engine, pinned.as_deref());
            if !matches!(catalog_state(&caches, engine, key), CatalogState::Ready(_)) {
                continue;
            }
            out.push(
                HealthIssue::new(NAME, &format!("{id}:{engine}"), Severity::Warn, MESSAGE, HealthEntity::new("project", id, name))
                    .project(id)
                    .param("engine", engine)
                    .open(project_route(id, "model")),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::{add_account, scanned};
    use crate::config_health::test_support::{ids, mark_scanning, memory_db, project, run, set, set_project};

    async fn setup(own: &str) -> Db {
        let db = memory_db().await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        set_project(&db, "p1", "enabled_models", Some(own)).await;
        set(&db, "enabled_models", r#"{"claude":["claude-a-1"],"codex":["gpt-a"]}"#).await;
        db
    }

    #[tokio::test]
    async fn reports_when_broken_for_both_engines() {
        let db = setup(r#"{"claude":["claude-b-1"],"codex":["gpt-b"]}"#).await;
        scanned(&db, "claude", &["claude-a-1", "claude-b-1"], None).await;
        scanned(&db, "codex", &["gpt-a", "gpt-b"], None).await;
        let issues = run(&ModelProjectListEmpty, &db).await;
        assert_eq!(ids(&issues), ["model_project_list_empty:p1:claude", "model_project_list_empty:p1:codex"]);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        // Overlap on Claude, an empty-on-purpose Codex list.
        let db = setup(r#"{"claude":["claude-a-1","claude-b-1"],"codex":[]}"#).await;
        scanned(&db, "claude", &["claude-a-1", "claude-b-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        assert!(run(&ModelProjectListEmpty, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_while_scanning() {
        let db = setup(r#"{"claude":["claude-b-1"],"codex":["gpt-b"]}"#).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        mark_scanning(&db, "claude").await;
        mark_scanning(&db, "codex").await;
        assert!(run(&ModelProjectListEmpty, &db).await.is_empty());
    }

    #[tokio::test]
    async fn model_checks_skip_when_absent() {
        let db = setup(r#"{"claude":["claude-b-1"],"codex":["gpt-b"]}"#).await;
        assert!(run(&ModelProjectListEmpty, &db).await.is_empty());
    }
}
