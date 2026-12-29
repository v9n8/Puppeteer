//! Tauri commands of the feature registry: `get_features` reads it,
//! `set_feature` and `reset_features` change it. None is reachable from the
//! phone Controller.

use super::{apply, default_rows, entry, owner, resolve, turned_off, ModuleState, MODULES};
use crate::commands::settings::set_setting;
use crate::db::Db;
use sqlx::{QueryBuilder, Sqlite};
use std::collections::HashMap;
use std::future::Future;
use tauri::{AppHandle, State};

/// Every `settings` key the registry owns: module keys, prop keys, legacy keys.
fn owned_keys() -> impl Iterator<Item = String> {
    MODULES.iter().flat_map(|m| std::iter::once(m.key()).chain(m.props.iter().map(move |p| p.key(m))))
}

/// The resolved tree from the `settings` table.
pub(crate) async fn load(db: &Db) -> Result<Vec<ModuleState>, String> {
    // Only the registry's rows: every gate reads this, some in background
    // loops, and the table also holds large values no switch needs.
    let mut query = QueryBuilder::<Sqlite>::new("SELECT key, value FROM settings WHERE key IN (");
    let mut keys = query.separated(", ");
    for key in owned_keys() {
        keys.push_bind(key);
    }
    query.push(")");
    let rows: Vec<(String, String)> = query.build_query_as().fetch_all(db).await.map_err(|e| e.to_string())?;
    let rows: HashMap<String, String> = rows.into_iter().filter(|(k, _)| owner(k).is_some()).collect();
    Ok(resolve(&rows))
}

/// Write one switch (its legacy key when it has one); returns the trees before
/// and after.
async fn set(db: &Db, id: &str, enabled: bool) -> Result<(Vec<ModuleState>, Vec<ModuleState>), String> {
    let (key, locked, unavailable) = match entry(id) {
        Some((m, None)) => (m.key(), m.locked, m.unavailable),
        Some((m, Some(p))) => (p.key(m), p.locked, m.unavailable),
        None => return Err(format!("unknown feature: {id}")),
    };
    if locked {
        return Err(format!("feature is locked: {id}"));
    }
    // Refused both ways: the stored value is kept for when the module comes back.
    if unavailable {
        return Err(format!("feature is unavailable: {id}"));
    }
    let before = load(db).await?;
    set_setting(db, &key, &enabled.to_string()).await?;
    Ok((before, load(db).await?))
}

/// Run `write`, an older switch's own command writing a key the registry owns
/// (`inbox_api_enabled`, `mcp_builtin_puppeteer_enabled`); returns the trees
/// before and after when the write changed them.
async fn tracked<F>(db: &Db, write: F) -> Result<Option<(Vec<ModuleState>, Vec<ModuleState>)>, String>
where
    F: Future<Output = Result<(), String>>,
{
    let before = load(db).await?;
    write.await?;
    let after = load(db).await?;
    Ok((before != after).then_some((before, after)))
}

/// [`tracked`], then what `set_feature` runs after a write: the hooks and
/// `features:changed`, so every window follows the older switches too.
pub(crate) async fn write_legacy<F>(app: &AppHandle, db: &Db, write: F) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    if let Some((before, after)) = tracked(db, write).await? {
        apply::changed(app, &before, &after);
    }
    Ok(())
}

/// Write the fresh-install value of every switch; returns the trees before and
/// after.
async fn reset(db: &Db) -> Result<(Vec<ModuleState>, Vec<ModuleState>), String> {
    let before = load(db).await?;
    for (key, value) in default_rows() {
        set_setting(db, &key, &value).await?;
    }
    Ok((before, load(db).await?))
}

/// The resolved module → prop tree.
#[tauri::command]
pub async fn get_features(db: State<'_, Db>) -> Result<Vec<ModuleState>, String> {
    load(db.inner()).await
}

/// Turn a module or prop (full id) on or off; returns the new tree. Locked,
/// unavailable and unknown ids are refused.
#[tauri::command]
pub async fn set_feature(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    enabled: bool,
) -> Result<Vec<ModuleState>, String> {
    let (before, after) = set(db.inner(), &id, enabled).await?;
    apply::changed(&app, &before, &after);
    Ok(after)
}

/// Put every switch back to its fresh-install value. Returns the ids this
/// turns off; with `dry_run` nothing is written, so the UI can ask first.
#[tauri::command]
pub async fn reset_features(app: AppHandle, db: State<'_, Db>, dry_run: bool) -> Result<Vec<String>, String> {
    if dry_run {
        return Ok(turned_off(&load(db.inner()).await?, &resolve(&default_rows())));
    }
    let (before, after) = reset(db.inner()).await?;
    apply::changed(&app, &before, &after);
    Ok(turned_off(&before, &after))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    async fn value(db: &Db, key: &str) -> Option<String> {
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(db)
            .await
            .unwrap()
    }

    fn effective(tree: &[ModuleState], id: &str) -> bool {
        tree.iter().flat_map(|m| &m.props).find(|p| p.id == id).unwrap().effective
    }

    #[tokio::test]
    async fn load_reads_only_owned_rows_and_resolves_as_before() {
        let db = db().await;
        let big = "x".repeat(1 << 20);
        for (key, value) in [
            ("feature.productivity", "false"),
            ("feature.integrations.inbox_api", "false"),
            ("inbox_api_enabled", "true"),
            ("mcp_builtin_puppeteer_enabled", "false"),
            ("feature.security.secret_vault", "true"),
            ("feature.gone.prop", "true"),
            ("big_blob", big.as_str()),
        ] {
            set_setting(&db, key, value).await.unwrap();
        }
        // The read before the narrowing: the whole table, kept by owner.
        let all: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM settings").fetch_all(&db).await.unwrap();
        let old = resolve(&all.into_iter().filter(|(k, _)| owner(k).is_some()).collect());

        let tree = load(&db).await.unwrap();
        assert_eq!(tree, old);
        assert!(effective(&tree, "integrations.inbox_api"), "the legacy key wins over feature.*");
        assert!(!effective(&tree, "library.builtin_mcp_puppeteer"));
        assert!(!tree.iter().find(|m| m.module == "productivity").unwrap().enabled);
    }

    #[tokio::test]
    async fn locked_and_unknown_ids_are_refused() {
        let db = db().await;
        let count = || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM settings").fetch_one(&db);
        let rows = count().await.unwrap();
        for id in ["sessions", "sessions.core", "library.skills", "code_hosting.issue_pr_runs"] {
            assert_eq!(set(&db, id, false).await.unwrap_err(), format!("feature is locked: {id}"));
        }
        for id in ["nope", "feature.remote", "text_tools.selection", "inbox_api_enabled"] {
            assert_eq!(set(&db, id, true).await.unwrap_err(), format!("unknown feature: {id}"));
        }
        assert_eq!(count().await.unwrap(), rows, "a refused write leaves no row");
    }

    /// V3-69: the two dropped props may still sit in an old DB or backup. They are no
    /// switches any more: the tree skips them and a backup does not carry them.
    #[tokio::test]
    async fn rows_of_the_dropped_skill_props_are_ignored() {
        let db = db().await;
        let before = load(&db).await.unwrap();
        for key in ["feature.library.skill_doctor", "feature.library.skill_eval"] {
            sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'true')")
                .bind(key)
                .execute(&db)
                .await
                .unwrap();
            assert!(!crate::commands::settings::is_portable_setting(key), "{key}");
        }
        assert_eq!(load(&db).await.unwrap(), before);
        for id in ["library.skill_doctor", "library.skill_eval"] {
            assert!(set(&db, id, true).await.is_err(), "{id}");
        }
    }

    #[tokio::test]
    async fn set_writes_the_feature_key_and_returns_both_trees() {
        let db = db().await;
        let (before, after) = set(&db, "text_tools.selection.translate", false).await.unwrap();
        assert_eq!(value(&db, "feature.text_tools.selection.translate").await.as_deref(), Some("false"));
        assert!(effective(&before, "text_tools.selection.translate"));
        assert!(!effective(&after, "text_tools.selection.translate"));

        // A module. Remote, locked off for this release, is refused (next test).
        set(&db, "productivity", false).await.unwrap();
        assert_eq!(value(&db, "feature.productivity").await.as_deref(), Some("false"));
    }

    #[tokio::test]
    async fn unavailable_ids_are_refused_and_write_nothing() {
        let db = db().await;
        for key in ["feature.remote", "feature.remote.remote_control", "feature.remote.web_push"] {
            set_setting(&db, key, "true").await.unwrap();
        }
        let count = || sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM settings").fetch_one(&db);
        let rows = count().await.unwrap();
        for id in ["remote", "remote.remote_control", "remote.web_push"] {
            for enabled in [true, false] {
                assert_eq!(set(&db, id, enabled).await.unwrap_err(), format!("feature is unavailable: {id}"));
            }
        }
        assert_eq!(count().await.unwrap(), rows, "a refused write leaves no row");
        for key in ["feature.remote", "feature.remote.remote_control", "feature.remote.web_push"] {
            assert_eq!(value(&db, key).await.as_deref(), Some("true"), "{key} is kept");
        }
    }

    #[tokio::test]
    async fn reset_leaves_the_unavailable_module_alone() {
        let fresh = db().await;
        let db = db().await;
        for key in ["feature.remote", "feature.remote.remote_control", "feature.remote.web_push"] {
            set_setting(&db, key, "true").await.unwrap();
        }
        let preview = turned_off(&load(&db).await.unwrap(), &resolve(&default_rows()));
        assert!(!preview.iter().any(|id| id.starts_with("remote")), "{preview:?}");
        reset(&db).await.unwrap();
        for key in ["feature.remote", "feature.remote.remote_control", "feature.remote.web_push"] {
            assert_eq!(value(&db, key).await.as_deref(), Some("true"), "{key} is kept");
        }
        // Never written on a machine that had no row.
        reset(&fresh).await.unwrap();
        assert_eq!(value(&fresh, "feature.remote").await, None);
    }

    #[tokio::test]
    async fn set_writes_a_legacy_key_instead_of_the_feature_key() {
        let db = db().await;
        let (_, after) = set(&db, "integrations.inbox_api", true).await.unwrap();
        assert_eq!(value(&db, "inbox_api_enabled").await.as_deref(), Some("true"));
        assert_eq!(value(&db, "feature.integrations.inbox_api").await, None);
        assert!(effective(&after, "integrations.inbox_api"));

        set(&db, "library.builtin_mcp_puppeteer", false).await.unwrap();
        assert_eq!(value(&db, "mcp_builtin_puppeteer_enabled").await.as_deref(), Some("false"));
        assert_eq!(value(&db, "feature.library.builtin_mcp_puppeteer").await, None);
    }

    #[tokio::test]
    async fn older_switches_report_a_change_only_when_the_tree_moves() {
        let db = db().await;
        for (key, id) in [
            ("mcp_builtin_puppeteer_enabled", "library.builtin_mcp_puppeteer"),
        ] {
            let (before, after) = tracked(&db, set_setting(&db, key, "false")).await.unwrap().unwrap();
            assert!(effective(&before, id) && !effective(&after, id), "{key}");
            let again = tracked(&db, set_setting(&db, key, "false")).await.unwrap();
            assert!(again.is_none(), "{key}: same value, nothing to tell");
        }
        let (_, after) = tracked(&db, set_setting(&db, "inbox_api_enabled", "true")).await.unwrap().unwrap();
        assert!(effective(&after, "integrations.inbox_api"));
        let failed = tracked(&db, async { Err("nope".to_string()) }).await;
        assert_eq!(failed, Err("nope".to_string()));
    }

    #[tokio::test]
    async fn reset_writes_fresh_install_values_including_legacy_keys() {
        let db = db().await;
        for (key, value) in [
            // Remote is locked off for this release, so another module stands for "on, reset to off".
            ("feature.infra_access.vps", "true"),
            ("feature.productivity.calendar", "true"),
            ("feature.productivity", "false"),
            ("inbox_api_enabled", "true"),
            ("mcp_builtin_puppeteer_enabled", "false"),
            ("theme", "dark"),
        ] {
            set_setting(&db, key, value).await.unwrap();
        }
        let before = load(&db).await.unwrap();
        // The dry run's answer, computed before anything is written.
        let preview = turned_off(&before, &resolve(&default_rows()));

        let (seen_before, after) = reset(&db).await.unwrap();
        assert_eq!(seen_before, before);
        let fresh = resolve(&HashMap::new());
        assert!(turned_off(&after, &fresh).is_empty() && turned_off(&fresh, &after).is_empty());
        assert_eq!(turned_off(&before, &after), preview);
        assert!(preview.contains(&"infra_access.vps".to_string()));
        assert!(preview.contains(&"integrations.inbox_api".to_string()));
        assert!(!preview.contains(&"productivity.calendar".to_string()), "already off: module was off");

        assert_eq!(value(&db, "feature.infra_access.vps").await.as_deref(), Some("false"));
        assert_eq!(value(&db, "feature.productivity").await.as_deref(), Some("true"));
        assert_eq!(value(&db, "feature.productivity.calendar").await.as_deref(), Some("false"));
        assert_eq!(value(&db, "inbox_api_enabled").await.as_deref(), Some("false"));
        assert_eq!(value(&db, "mcp_builtin_puppeteer_enabled").await.as_deref(), Some("true"));
        assert_eq!(value(&db, "theme").await.as_deref(), Some("dark"), "other settings untouched");
        assert_eq!(value(&db, "feature.sessions").await, None, "locked entries are not written");
    }
}
