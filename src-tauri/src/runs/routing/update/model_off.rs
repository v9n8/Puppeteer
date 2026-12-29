//! A model turned off moves the routing table: each row that names it goes to
//! the nearest model still on ([`active::reconcile`]), as a `model_off` version.
//!
//! Settings › Model's save previews the moves and writes the version in its own
//! transaction ([`plan`], [`write`]). Every other way a model goes off shows no
//! preview — the phone or the settings form writing the list, a restored backup,
//! an old database, a catalog that lost a Codex slug — so [`reconcile`] runs at
//! app start, before each recompute and whenever the list or the catalog
//! changes, and leaves the pending notice: the user hears of it like an
//! automatic update. The stored proposal is dropped (it starts from tiers that
//! just moved and may name a model now off; the next recompute rebuilds it).
//! Automatic updates stay as they were: the table moved, the user chose nothing.

use sqlx::SqliteConnection;
use tauri::Manager;

use super::{current_table, insert_version, Change, LOCK, NOTICE_SETTING, PROPOSAL_SETTING};
use crate::db::Db;
use crate::model_policy::EnabledModels;
use crate::runs::routing::active::{self, ActiveModels};
use crate::runs::routing::policy::KindRule;
use crate::runs::routing::tier::Model;

pub(crate) const SOURCE: &str = "model_off";

/// The table once `enabled` is the list of models on.
pub(crate) struct Planned {
    /// The rows that move; none → no version.
    pub changes: Vec<Change>,
    table: Vec<KindRule>,
    /// The Claude families on, for the version's text.
    families: Vec<Model>,
}

/// Reads only, through the pool (the current table, which seeds version 1 like
/// every table read, and the live Codex list): call it before a transaction.
pub(crate) async fn plan(db: &Db, enabled: &EnabledModels) -> Result<Planned, String> {
    let (_, current) = current_table(db).await?;
    let active = ActiveModels::from_parts(enabled, &crate::commands::models::active_discovered_models(db).await);
    let (table, changes) = active::reconcile(&current, &active);
    Ok(Planned { changes, table, families: active.claude })
}

/// Inside the caller's transaction (opened IMMEDIATE, under [`LOCK`]): the
/// version, or nothing when no row moved.
pub(crate) async fn write(conn: &mut SqliteConnection, planned: &Planned) -> Result<Option<i64>, String> {
    if planned.changes.is_empty() {
        return Ok(None);
    }
    let version = insert_version(conn, SOURCE, &planned.table, &planned.changes, &planned.families).await?;
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(PROPOSAL_SETTING)
        .execute(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Some(version))
}

/// A model off where no preview showed it: the version and its notice in one
/// transaction. `None` when no row uses a model that is off.
pub(crate) async fn reconcile(db: &Db) -> Result<Option<i64>, String> {
    let _one_at_a_time = LOCK.lock().await;
    let planned = plan(db, &crate::model_policy::load_enabled(db).await).await?;
    if planned.changes.is_empty() {
        return Ok(None);
    }
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let Some(version) = write(&mut tx, &planned).await? else { return Ok(None) };
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(NOTICE_SETTING)
        .bind(version.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(event = "routing_model_off", version, moved = planned.changes.len());
    Ok(Some(version))
}

/// [`reconcile`], and the windows reload the table when it made a version.
pub(crate) async fn reconcile_and_notify(app: &tauri::AppHandle) -> Result<Option<i64>, String> {
    let db = app.state::<Db>().inner().clone();
    let version = reconcile(&db).await?;
    if let Some(version) = version {
        crate::runs::routing::commands::announce(app, version);
    }
    Ok(version)
}

/// [`reconcile_and_notify`] in the background (the list or the catalog just changed).
pub(crate) fn reconcile_soon(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = reconcile_and_notify(&app).await {
            tracing::warn!(event = "routing_model_off_failed", error = %e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::{create_version, take_notice, AUTO_SETTING};
    use super::*;
    use crate::commands::models::fixtures::{add_account, memory_db, scanned, set};
    use crate::runs::routing::policy::CodexTier;

    const HAIKU_OFF: &str = r#"{"claude":["claude-sonnet-4-6","claude-opus-4-8"],"codex":null}"#;

    async fn count(db: &Db) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM routing_policies").fetch_one(db).await.unwrap()
    }

    async fn setting(db: &Db, key: &str) -> Option<String> {
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
    }

    async fn newest(db: &Db) -> (i64, String, String) {
        sqlx::query_as("SELECT version, source, table_json FROM routing_policies ORDER BY version DESC LIMIT 1")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_model_off_where_no_preview_showed_it_moves_the_table_once() {
        let db = memory_db().await;
        assert_eq!(reconcile(&db).await.unwrap(), None, "every model on");
        let before = count(&db).await;
        // Written straight to the setting, as the phone or a restored backup does.
        set(&db, crate::model_policy::SETTING, HAIKU_OFF).await;
        let version = reconcile(&db).await.unwrap().expect("a version");
        let (newest, source, table) = newest(&db).await;
        assert_eq!((newest, source.as_str()), (version, SOURCE));
        assert!(!table.contains("haiku"), "{table}");
        assert_eq!(count(&db).await, before + 1);
        // The user is told, with the moves.
        let notice = take_notice(&db).await.unwrap().expect("a notice");
        assert_eq!(notice.version, version);
        assert!(notice.changes.iter().any(|c| c.kind == "search" && c.floor.is_some_and(|f| f.model == Model::Sonnet)), "{notice:?}");
        // Nothing left to move.
        assert_eq!(reconcile(&db).await.unwrap(), None);
        assert_eq!(count(&db).await, before + 1);
    }

    #[tokio::test]
    async fn a_model_off_version_keeps_the_auto_update_switch() {
        for auto in [Some("false"), None] {
            let db = memory_db().await;
            if let Some(auto) = auto {
                set(&db, AUTO_SETTING, auto).await;
            }
            set(&db, PROPOSAL_SETTING, r#"{"based_on":1,"created_at":"t","changes":[]}"#).await;
            set(&db, crate::model_policy::SETTING, HAIKU_OFF).await;
            assert!(reconcile(&db).await.unwrap().is_some());
            assert_eq!(setting(&db, AUTO_SETTING).await.as_deref(), auto);
            assert_eq!(setting(&db, PROPOSAL_SETTING).await, None, "the proposal started from the old tiers");
        }
    }

    /// The app's database file opened as the app opens it: start, turn Haiku off
    /// behind the app's back (a restored backup), start again, and again.
    #[tokio::test]
    async fn the_app_start_moves_the_table_off_a_model_turned_off() {
        let dir = std::env::temp_dir().join(format!("puppeteer-model-off-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.db");
        let db = crate::db::init_db(&path).await.unwrap();
        assert_ne!(newest(&db).await.1, SOURCE);
        set(&db, crate::model_policy::SETTING, HAIKU_OFF).await;
        db.close().await;

        let db = crate::db::init_db(&path).await.unwrap();
        let (version, source, _) = newest(&db).await;
        assert_eq!(source, SOURCE);
        assert_eq!(setting(&db, NOTICE_SETTING).await, Some(version.to_string()));
        let after = count(&db).await;
        db.close().await;

        let db = crate::db::init_db(&path).await.unwrap();
        assert_eq!(count(&db).await, after, "a second start adds none");
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A version whose `implement` row runs Codex on `slug` / medium.
    async fn with_codex(db: &Db, slug: &str) {
        let (_, mut table) = current_table(db).await.unwrap();
        let implement = table.iter_mut().find(|r| r.kind == "implement").unwrap();
        implement.codex = Some(CodexTier { model: Some(slug.into()), effort: "medium".into() });
        create_version(db, "app", &table, &[]).await.unwrap();
    }

    fn implement_codex(table_json: &str) -> Option<CodexTier> {
        let table: Vec<KindRule> = serde_json::from_str(table_json).unwrap();
        table.into_iter().find(|r| r.kind == "implement").unwrap().codex
    }

    #[tokio::test]
    async fn a_catalog_that_loses_a_codex_slug_moves_the_table_once() {
        let db = memory_db().await;
        add_account(&db, "codex", "x1", true).await;
        scanned(&db, "codex", &["gpt-a", "gpt-b"], None).await;
        with_codex(&db, "gpt-b").await;
        assert_eq!(reconcile(&db).await.unwrap(), None, "both listed");
        // The account's list no longer has gpt-b (an account switch or a rescan).
        let mut caches = crate::commands::models::snapshot(&db).await.unwrap().codex;
        caches.get_mut("x1").unwrap().models.retain(|m| m.value == "gpt-a");
        set(&db, "codex_models_cache_by_account", &serde_json::to_string(&caches).unwrap()).await;
        let version = reconcile(&db).await.unwrap().expect("a version");
        let (_, source, table) = newest(&db).await;
        assert_eq!(source, SOURCE);
        assert_eq!(implement_codex(&table), Some(CodexTier { model: Some("gpt-a".into()), effort: "medium".into() }));
        assert_eq!(setting(&db, NOTICE_SETTING).await, Some(version.to_string()));
        assert_eq!(reconcile(&db).await.unwrap(), None);
    }

    /// Both accounts were scanned before, so the switch scans nothing and repairs no default:
    /// only the switch itself can move the table.
    #[tokio::test]
    async fn a_switch_to_a_codex_account_without_the_slug_moves_the_table() {
        let db = memory_db().await;
        add_account(&db, "codex", "x1", true).await;
        add_account(&db, "codex", "x2", false).await;
        scanned(&db, "codex", &["gpt-a", "gpt-b"], None).await;
        let mut caches = crate::commands::models::snapshot(&db).await.unwrap().codex;
        caches.get_mut("x2").unwrap().models.retain(|m| m.value == "gpt-a");
        set(&db, "codex_models_cache_by_account", &serde_json::to_string(&caches).unwrap()).await;
        with_codex(&db, "gpt-b").await;
        assert_eq!(reconcile(&db).await.unwrap(), None, "the default lists gpt-b");
        crate::commands::codex_accounts::set_default_account(&db, "x2").await.unwrap();
        assert!(reconcile(&db).await.unwrap().is_some());
        assert_eq!(implement_codex(&newest(&db).await.2), Some(CodexTier { model: Some("gpt-a".into()), effort: "medium".into() }));
    }

    /// No test has an app handle: the paths that change the list, the catalog or the
    /// default Codex account are held to calling the reconcile by their source.
    #[test]
    fn every_path_that_changes_what_is_on_reconciles_the_table() {
        use crate::commands::accounts_sync::tests::fn_body;
        let files = [
            (include_str!("../../../model_policy/mod.rs"), &["notify_changed"][..]),
            (include_str!("../../../commands/codex_accounts.rs"), &["set_default_codex_account", "delete_codex_account"]),
            (include_str!("../../../commands/account_balance.rs"), &["evaluate_and_maybe_swap", "codex_start_account"]),
        ];
        for (src, fns) in files {
            let src = src.replace("\r\n", "\n");
            for name in fns {
                assert!(fn_body(&src, name).contains("model_off::reconcile_soon("), "{name} must reconcile the routing table");
            }
        }
        let catalog = include_str!("../../../commands/models/catalog.rs").replace("\r\n", "\n");
        assert!(fn_body(&catalog, "announce").contains("notify_changed("), "every catalog change ends in notify_changed");
    }

    #[tokio::test]
    async fn an_unknown_codex_list_moves_nothing() {
        let db = memory_db().await;
        with_codex(&db, "gpt-b").await;
        // Turned off in the setting, but no list was ever scanned: unknown is not off.
        set(&db, crate::model_policy::SETTING, r#"{"claude":null,"codex":["gpt-a"]}"#).await;
        let before = count(&db).await;
        assert_eq!(reconcile(&db).await.unwrap(), None);
        assert_eq!(count(&db).await, before);
    }
}
