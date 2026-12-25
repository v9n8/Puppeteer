//! A project's own default model (`projects.default_model_*`) that the CLI no longer
//! lists is cleared to NULL, which means "follows the global default" (0033), when the
//! catalog repair runs (`catalog::repair_defaults`), and the main window is told which.
//!
//! Only absence from a ready catalog is repaired (`model_policy::catalog_gate`): a
//! default the user's list turns off is `save::save_enabled_models`' job, and a project's
//! default engine is left for the health check to report.

use serde::Serialize;
use sqlx::Row;
use tauri::{AppHandle, Emitter};

use super::ModelCaches;
use crate::model_policy::catalog_gate;

/// Emitted once per engine with cleared projects (`src/lib/projectDefaultsRepaired.ts`).
pub(crate) const EVENT: &str = "models:project_defaults_repaired";

/// A project default the repair cleared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Cleared {
    #[serde(skip)]
    pub engine: &'static str,
    pub id: String,
    pub name: String,
    pub from: String,
}

/// Clear, inside the repair's transaction, every project default the catalog of the
/// project's account (its pin, else the engine's active source) no longer lists.
/// A project whose catalog is not ready is skipped: no proof the model is gone.
pub(super) async fn clear_gone(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, caches: &ModelCaches) -> Result<Vec<Cleared>, String> {
    let mut cleared = Vec::new();
    // Fixed statements per engine: no column name ever comes from input.
    for (engine, active, select, update) in [
        (
            "claude",
            &caches.claude_active_key,
            "SELECT id, name, default_model_claude AS model, claude_account_id AS account FROM projects WHERE TRIM(COALESCE(default_model_claude, '')) != ''",
            "UPDATE projects SET default_model_claude = NULL WHERE id = ?",
        ),
        (
            "codex",
            &caches.codex_active_key,
            "SELECT id, name, default_model_codex AS model, codex_account_id AS account FROM projects WHERE TRIM(COALESCE(default_model_codex, '')) != ''",
            "UPDATE projects SET default_model_codex = NULL WHERE id = ?",
        ),
    ] {
        let rows = sqlx::query(select).fetch_all(&mut **tx).await.map_err(|e| e.to_string())?;
        for row in rows {
            let account: Option<String> = row.get("account");
            let key = account.as_deref().map(str::trim).filter(|a| !a.is_empty()).unwrap_or(active);
            let Some((catalog, aliases)) = catalog_gate::ready_from(caches, engine, key) else { continue };
            let model: String = row.get("model");
            let model = model.trim().to_string();
            if !catalog_gate::not_listed(engine, &model, &aliases, &catalog) {
                continue;
            }
            let id: String = row.get("id");
            sqlx::query(update).bind(&id).execute(&mut **tx).await.map_err(|e| e.to_string())?;
            tracing::info!(event = "project_default_model_cleared", engine, project_id = %id, from = %model);
            cleared.push(Cleared { engine, id, name: row.get("name"), from: model });
        }
    }
    Ok(cleared)
}

/// One `{ engine, projects: [{id, name, from}] }` per engine with cleared projects.
pub(super) fn payloads(cleared: &[Cleared]) -> Vec<serde_json::Value> {
    ["claude", "codex"]
        .into_iter()
        .filter_map(|engine| {
            let projects: Vec<&Cleared> = cleared.iter().filter(|c| c.engine == engine).collect();
            (!projects.is_empty()).then(|| serde_json::json!({ "engine": engine, "projects": projects }))
        })
        .collect()
}

pub(super) fn announce(app: &AppHandle, cleared: &[Cleared]) {
    for payload in payloads(cleared) {
        if let Err(e) = app.emit(EVENT, payload) {
            tracing::warn!(event = "project_defaults_repaired_emit_failed", error = %e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleared(engine: &'static str, id: &str, from: &str) -> Cleared {
        Cleared { engine, id: id.into(), name: format!("Project {id}"), from: from.into() }
    }

    #[test]
    fn payloads_group_projects_by_engine() {
        assert!(payloads(&[]).is_empty());
        let got = payloads(&[cleared("codex", "p3", "gpt-gone"), cleared("claude", "p1", "claude-gone"), cleared("claude", "p2", "claude-old")]);
        let got: Vec<String> = got.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            got,
            [
                r#"{"engine":"claude","projects":[{"from":"claude-gone","id":"p1","name":"Project p1"},{"from":"claude-old","id":"p2","name":"Project p2"}]}"#,
                r#"{"engine":"codex","projects":[{"from":"gpt-gone","id":"p3","name":"Project p3"}]}"#,
            ]
        );
    }
}
