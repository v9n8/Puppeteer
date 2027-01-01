//! Whether the CLI still lists a model, for the paths that must not hand it a dead id:
//! a Conductor worker (`runs::routing::runtime_guard::for_worker`), a resumed session
//! (`commands::runs::session_selection::checked_resume_model`) and a project's own
//! default (`commands::models::project_defaults`).
//!
//! Absence counts only on a ready catalog: the account's entry has a completed scan,
//! no scan running, no unconfirmed sign-in and at least one model. Anything less is
//! no proof, so nothing moves. A model the catalog dropped is then treated as "off",
//! so the one replacement rule ([`super::resolve_allowed`]) picks what runs instead.

use super::resolve::Catalog;
use super::{is_disabled, AliasMap, EnabledModels};
use crate::commands::models::{snapshot, ModelCaches};
use crate::db::Db;

/// The catalog and alias map of `key`'s entry on `engine`; empty before a completed scan.
fn entry_of(caches: &ModelCaches, engine: &str, key: &str) -> Option<(Catalog, AliasMap, bool)> {
    let map = match engine {
        "claude" => &caches.claude,
        "codex" => &caches.codex,
        _ => return None,
    };
    let entry = map.get(key)?;
    let catalog = Catalog {
        ids: caches.models(engine, key).into_iter().map(|m| m.value).collect(),
        reported_default: entry.reported_default.clone(),
    };
    let ready = entry.scanning.is_none() && entry.refreshed_at.is_some() && entry.check_error.is_none() && !catalog.ids.is_empty();
    Some((catalog, entry.aliases.clone(), ready))
}

/// The ready catalog of `key` (an account id, or `"default"` for the native profile)
/// and its alias map, or `None` when it is not ready (see the module doc).
pub fn ready_from(caches: &ModelCaches, engine: &str, key: &str) -> Option<(Catalog, AliasMap)> {
    entry_of(caches, engine, key).filter(|(_, _, ready)| *ready).map(|(catalog, aliases, _)| (catalog, aliases))
}

async fn caches(db: &Db, engine: &str) -> Option<ModelCaches> {
    snapshot(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "model_catalog_read_failed", engine, error = %e))
        .ok()
}

/// The catalog of the account a run resolves to (`None` = the native profile, keyed
/// `"default"` like `models::selection`), ready or not; empty when it cannot be read.
pub async fn load_for(db: &Db, engine: &str, account: Option<&str>) -> (Catalog, AliasMap) {
    let Some(caches) = caches(db, engine).await else { return Default::default() };
    entry_of(&caches, engine, account.unwrap_or("default")).map(|(c, a, _)| (c, a)).unwrap_or_default()
}

/// [`load_for`], only when that catalog is ready.
pub async fn ready_for(db: &Db, engine: &str, account: Option<&str>) -> Option<(Catalog, AliasMap)> {
    ready_from(&caches(db, engine).await?, engine, account.unwrap_or("default"))
}

/// `enabled` with `engine`'s list cut to what `catalog` lists, in catalog order: a
/// model the CLI dropped is then off for the replacement rule. The other engine and
/// the alias map stay as they are.
pub fn within(engine: &str, enabled: &EnabledModels, catalog: &Catalog) -> EnabledModels {
    let ids: Vec<String> = catalog.ids.iter().filter(|id| !is_disabled(engine, id, enabled)).cloned().collect();
    let mut out = enabled.clone();
    match engine {
        "claude" => out.claude = Some(ids),
        "codex" => out.codex = Some(ids),
        _ => {}
    }
    out
}

/// Whether `catalog` no longer lists `model`, among the values a list governs: a
/// Claude alias counts by the id `aliases` maps it to; an alias the map lacks (no
/// map from the scan) is not governed, so it is never "gone".
pub fn not_listed(engine: &str, model: &str, aliases: &AliasMap, catalog: &Catalog) -> bool {
    let listed = within(engine, &EnabledModels::default().with_claude_aliases(aliases.clone()), catalog);
    is_disabled(engine, model, &listed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::{ModelCacheEntry, ModelOption};
    use std::collections::HashMap;

    fn entry(ids: &[&str]) -> ModelCacheEntry {
        ModelCacheEntry {
            account_key: "a1".into(),
            account_label: "A".into(),
            source: "scan".into(),
            refreshed_at: Some("t".into()),
            models: ids
                .iter()
                .map(|id| ModelOption { value: id.to_string(), label: id.to_string(), description: None, effort_levels: vec![], context_window: None })
                .collect(),
            error: None,
            error_at: None,
            lifetime: "l".into(),
            fingerprint: "f".into(),
            reported_default: Some(ids.first().map_or("", |id| *id).to_string()),
            aliases: AliasMap::new(),
            scanning: None,
            check_error: None,
        }
    }

    fn caches(claude: ModelCacheEntry, codex: ModelCacheEntry) -> ModelCaches {
        ModelCaches {
            claude: HashMap::from([("a1".to_string(), claude)]),
            claude_active_key: "a1".into(),
            codex: HashMap::from([("default".to_string(), codex)]),
            codex_active_key: "default".into(),
            claude_known: HashMap::new(),
            codex_known: HashMap::new(),
        }
    }

    fn catalog(ids: &[&str]) -> Catalog {
        Catalog { ids: ids.iter().map(|s| s.to_string()).collect(), reported_default: None }
    }

    #[test]
    fn only_a_settled_non_empty_scan_is_ready() {
        let ready = caches(entry(&["claude-m1"]), entry(&["gpt-a"]));
        let (c, _) = ready_from(&ready, "claude", "a1").expect("ready");
        assert_eq!((c.ids, c.reported_default.as_deref()), (vec!["claude-m1".to_string()], Some("claude-m1")));
        assert!(ready_from(&ready, "codex", "default").is_some());
        assert!(ready_from(&ready, "claude", "default").is_none(), "no entry for that key");
        assert!(ready_from(&ready, "other", "a1").is_none());
        let not_ready = [
            ModelCacheEntry { scanning: Some("p".into()), ..entry(&["claude-m1"]) },
            ModelCacheEntry { refreshed_at: None, ..entry(&["claude-m1"]) },
            ModelCacheEntry { check_error: Some("timed out".into()), ..entry(&["claude-m1"]) },
            entry(&[]),
        ];
        for e in not_ready {
            assert!(ready_from(&caches(e.clone(), entry(&["gpt-a"])), "claude", "a1").is_none(), "{e:?}");
        }
    }

    #[test]
    fn within_cuts_the_engine_list_to_the_catalog() {
        let aliases: AliasMap = [("haiku".to_string(), "claude-haiku-5-5".to_string())].into();
        let enabled = EnabledModels { claude: Some(vec!["claude-b".into(), "claude-a".into(), "claude-x".into()]), codex: None, claude_aliases: aliases.clone() };
        let cut = within("claude", &enabled, &catalog(&["claude-a", "claude-b", "claude-c"]));
        assert_eq!(cut.claude.as_deref(), Some(&["claude-a".to_string(), "claude-b".to_string()][..]), "catalog order, user's list kept");
        assert_eq!((cut.codex, cut.claude_aliases), (None, aliases));
        let cut = within("codex", &EnabledModels::default(), &catalog(&["gpt-a", "gpt-b"]));
        assert_eq!((cut.codex.as_deref(), cut.claude), (Some(&["gpt-a".to_string(), "gpt-b".to_string()][..]), None));
    }

    #[test]
    fn not_listed_is_absence_among_governed_values() {
        let none = AliasMap::new();
        let claude = catalog(&["claude-opus-5-5", "claude-sonnet-5-5"]);
        assert!(not_listed("claude", "claude-opus-4-1", &none, &claude));
        assert!(!not_listed("claude", " claude-opus-5-5 ", &none, &claude));
        // No alias map: an alias is not governed, before or after the catalog changes.
        assert!(!not_listed("claude", "sonnet", &none, &claude));
        // Mapped to an id the catalog lacks: gone; to one it lists: there.
        let mapped: AliasMap = [("haiku", "claude-haiku-5-5"), ("sonnet", "claude-sonnet-5-5")].into_iter().map(|(a, i)| (a.to_string(), i.to_string())).collect();
        assert!(not_listed("claude", "haiku", &mapped, &claude));
        assert!(!not_listed("claude", "sonnet", &mapped, &claude));
        // Codex, and a value of the other engine (not this list's to judge).
        let codex = catalog(&["gpt-a", "gpt-b"]);
        assert!(not_listed("codex", "gpt-gone", &none, &codex));
        assert!(!not_listed("codex", "gpt-b", &none, &codex));
        assert!(!not_listed("codex", "claude-opus-4-1", &none, &codex));
        assert!(!not_listed("claude", "", &none, &claude));
    }
}
