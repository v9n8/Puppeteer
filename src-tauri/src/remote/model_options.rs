//! The engines, models and defaults a paired controller may offer. Everything
//! comes from the host's verified catalog (`commands::models`): no curated table,
//! no saved ID, and no list of another account stands in for a missing scan.

use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::BTreeMap;

use super::protocol::{DiscoveredModel, EngineOption, ModelOption};
use crate::commands::models::{self, ModelCaches};
use crate::commands::session_defaults::ENGINES;
use crate::db::Db;

/// One usable source's eligible models (Settings › Model filter applied). A
/// project's own list narrows them further on the controller.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSourceWire {
    pub engine: String,
    /// `None` = the native CLI profile.
    pub account_id: Option<String>,
    pub models: Vec<DiscoveredModel>,
    pub default_model: Option<String>,
    pub reported_default: Option<String>,
}

/// A project's saved overrides for new sessions; `None` follows the app value.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectDefaultsWire {
    pub engine: Option<String>,
    pub model_claude: Option<String>,
    pub model_codex: Option<String>,
    pub claude_account_id: Option<String>,
    pub codex_account_id: Option<String>,
}

/// The catalog half of the `engine_model_options` frame.
#[derive(Debug, Default)]
pub struct CatalogFrame {
    /// Engines with at least one eligible model on the app's active source.
    pub engines: Vec<EngineOption>,
    /// The active source's verified rows, before the enabled-models filter.
    pub claude_models: Vec<DiscoveredModel>,
    pub codex_models: Vec<DiscoveredModel>,
    pub model_sources: Vec<ModelSourceWire>,
    pub project_defaults: BTreeMap<String, ProjectDefaultsWire>,
    pub default_engine: Option<String>,
}

fn wire(m: models::ModelOption) -> DiscoveredModel {
    DiscoveredModel {
        value: m.value,
        label: m.label,
        description: m.description,
        effort_levels: m.effort_levels,
        context_window: m.context_window,
    }
}

/// Account keys of `engine` with a completed scan, active source first.
fn scanned_keys(caches: &ModelCaches, engine: &str) -> (String, Vec<String>) {
    let (map, active) = match engine {
        "codex" => (&caches.codex, &caches.codex_active_key),
        _ => (&caches.claude, &caches.claude_active_key),
    };
    let mut keys: Vec<String> = map
        .iter()
        .filter(|(_, e)| e.refreshed_at.is_some())
        .map(|(k, _)| k.clone())
        .collect();
    keys.sort_by_key(|k| (k != active, k.clone()));
    (active.clone(), keys)
}

async fn source(db: &Db, caches: &ModelCaches, engine: &str, key: &str) -> Result<ModelSourceWire, String> {
    let account = (key != "default").then_some(key);
    let ids = models::eligible_model_ids(db, engine, None, account).await?;
    let rows = caches.models(engine, key).into_iter().filter(|m| ids.contains(&m.value));
    let reported = match engine {
        "codex" => caches.codex.get(key),
        _ => caches.claude.get(key),
    }
    .and_then(|e| e.reported_default.clone());
    Ok(ModelSourceWire {
        engine: engine.to_string(),
        account_id: account.map(str::to_string),
        models: rows.map(wire).collect(),
        default_model: models::default_model_id(db, engine, None, account).await?,
        reported_default: reported,
    })
}

/// A Claude Project default saved as an alias (`opus`), as the id the scan of the
/// project's account (else the active source) maps it to: the controller compares the
/// default with eligible ids by exact id, as `models::selection` does after mapping.
fn mapped_claude(caches: &ModelCaches, account: Option<&str>, model: Option<String>) -> Option<String> {
    let entry = account.and_then(|a| caches.claude.get(a)).or_else(|| caches.claude.get(&caches.claude_active_key));
    model.map(|m| entry.and_then(|e| e.aliases.get(m.trim())).cloned().unwrap_or(m))
}

async fn project_defaults(db: &Db, caches: &ModelCaches) -> Result<BTreeMap<String, ProjectDefaultsWire>, String> {
    let rows = sqlx::query(
        "SELECT id, default_engine_override, default_model_claude, default_model_codex, claude_account_id, codex_account_id
         FROM projects WHERE deleted_at IS NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    for r in rows {
        let claude_account: Option<String> = r.get("claude_account_id");
        let defaults = ProjectDefaultsWire {
            engine: r.get("default_engine_override"),
            model_claude: mapped_claude(caches, claude_account.as_deref(), r.get("default_model_claude")),
            model_codex: r.get("default_model_codex"),
            claude_account_id: claude_account,
            codex_account_id: r.get("codex_account_id"),
        };
        if defaults != ProjectDefaultsWire::default() {
            out.insert(r.get("id"), defaults);
        }
    }
    Ok(out)
}

/// Build the frame from the stored catalog. Starts no scan.
pub async fn catalog_frame(db: &Db) -> Result<CatalogFrame, String> {
    let caches = models::snapshot(db).await?;
    let mut frame = CatalogFrame {
        project_defaults: project_defaults(db, &caches).await?,
        default_engine: Some(crate::commands::settings::resolve_default_engine(db).await),
        ..Default::default()
    };
    for &engine in ENGINES {
        let (active, keys) = scanned_keys(&caches, engine);
        let rows: Vec<_> = caches.models(engine, &active).into_iter().map(wire).collect();
        if engine == "codex" {
            frame.codex_models = rows;
        } else {
            frame.claude_models = rows;
        }
        for key in keys {
            let src = source(db, &caches, engine, &key).await?;
            if key == active && !src.models.is_empty() {
                frame.engines.push(EngineOption {
                    id: engine.to_string(),
                    label: if engine == "codex" { "Codex" } else { "Claude" }.to_string(),
                    models: src.models.iter().map(|m| ModelOption { id: m.value.clone(), label: m.label.clone() }).collect(),
                    default_model: src.default_model.clone(),
                });
            }
            frame.model_sources.push(src);
        }
    }
    Ok(frame)
}

#[cfg(test)]
#[path = "model_options_tests.rs"]
mod tests;
