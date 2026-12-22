//! One-time seed of the feature switches, run at startup right after the
//! migrations and before anything else reads or writes settings.
//!
//! - Fresh install (no user data yet, `used_before`): the registry defaults
//!   apply as they are. Only `inbox_api_enabled` is written (`"false"`),
//!   because builds before the registry read a missing key as on.
//! - Upgrade: every switch that can be turned off and has no stored value is
//!   written `"true"`, so the user keeps everything they had. Stored values,
//!   such as a legacy key set to `"false"`, are kept. Opt-in props (features
//!   the user never had before the registry) get no row: they keep their
//!   default, off.
//!
//! Props registered later have no row, so they get the registry default.

use super::{default_rows, owner};
use crate::db::Db;

/// Set once the seed has run; it never runs again.
pub const SEEDED_KEY: &str = "feature._seeded";

/// Tables of what a user adds, with or without a project. Migration 0001
/// already inserts `settings` rows, so they cannot tell a fresh install apart.
const USER_TABLES: &[&str] = &[
    "projects",
    "notes",
    "skills",
    "rules",
    "skill_groups",
    "rule_groups",
    "mcp_servers",
    "servers",
    "github_accounts",
    "gitlab_accounts",
    "aws_accounts",
    "azure_accounts",
    "google_accounts",
    "claude_accounts",
    "slack_threads",
    "slack_identities",
];

pub async fn seed(db: &Db) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let seeded: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(SEEDED_KEY)
        .fetch_optional(&mut *tx)
        .await?;
    if seeded.is_some() {
        return Ok(());
    }
    let (keys, value): (Vec<String>, &str) = if !used_before(&mut tx).await? {
        (vec![crate::inbox_api::ENABLED_SETTING_KEY.to_string()], "false")
    } else {
        let keep_default = |key: &String| matches!(owner(key), Some((_, Some(p))) if p.opt_in);
        (default_rows().into_keys().filter(|k| !keep_default(k)).collect(), "true")
    };
    for key in keys {
        sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, '1')")
        .bind(SEEDED_KEY)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Set once the stored Remote Desktop and File Transfer switches were turned off.
pub const REMOTE_DESKTOP_OFF_KEY: &str = "feature._remote_desktop_off";

/// The upgrade seed stored `"true"` for both on every machine, though no one
/// chose them, and Remote Desktop runs every command of this machine for the
/// other window: turn them off once. A user who turns them back on afterwards
/// keeps that choice. Only existing rows change, so a fresh install keeps the
/// registry default (off) with nothing stored.
pub async fn turn_remote_desktop_off_once(db: &Db) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let done: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(REMOTE_DESKTOP_OFF_KEY)
        .fetch_optional(&mut *tx)
        .await?;
    if done.is_some() {
        return Ok(());
    }
    for id in [crate::remote::DESKTOP_FEATURE, crate::remote::TRANSFER_FEATURE] {
        let Some((m, Some(p))) = super::entry(id) else { continue };
        sqlx::query("UPDATE settings SET value = 'false' WHERE key = ?")
            .bind(p.key(m))
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, '1')")
        .bind(REMOTE_DESKTOP_OFF_KEY)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Whether this database has any user data: a row in [`USER_TABLES`], or the
/// remote switch, which only the user turning Remote on or off writes.
/// The Secret vault lives in the Keychain, not here.
async fn used_before(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<bool, sqlx::Error> {
    let tables = USER_TABLES.iter().map(|t| format!("EXISTS (SELECT 1 FROM {t})"));
    let sql = format!(
        "SELECT {} OR EXISTS (SELECT 1 FROM settings WHERE key = ?)",
        tables.collect::<Vec<_>>().join(" OR ")
    );
    sqlx::query_scalar(&sql).bind(crate::remote::KEY_ENABLED).fetch_one(&mut **tx).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;
    use crate::features::{resolve, turned_off, ModuleState};
    use std::collections::HashMap;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    async fn add_project(db: &Db) {
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', '2026-01-01')")
            .execute(db)
            .await
            .unwrap();
    }

    async fn rows(db: &Db) -> HashMap<String, String> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT key, value FROM settings").fetch_all(db).await.unwrap();
        rows.into_iter().collect()
    }

    fn same(a: &[ModuleState], b: &[ModuleState]) -> bool {
        turned_off(a, b).is_empty() && turned_off(b, a).is_empty()
    }

    #[tokio::test]
    async fn fresh_install_keeps_the_defaults_and_closes_the_inbox_api() {
        let db = db().await;
        let before = rows(&db).await;
        seed(&db).await.unwrap();
        let after = rows(&db).await;

        assert!(same(&resolve(&after), &resolve(&HashMap::new())));
        assert!(!crate::features::is_on(&db, crate::inbox_api::server::FEATURE).await);
        assert_eq!(after.get(SEEDED_KEY).map(String::as_str), Some("1"));
        // Only the Inbox API switch and the flag were added.
        let added: Vec<&String> = after.keys().filter(|k| !before.contains_key(*k)).collect();
        assert_eq!(added.len(), 2, "{added:?}");
    }

    #[tokio::test]
    async fn upgrade_turns_everything_on_and_keeps_stored_values() {
        let db = db().await;
        add_project(&db).await;
        set_setting(&db, "mcp_builtin_puppeteer_enabled", "false").await.unwrap();
        set_setting(&db, "mcp_builtin_google_enabled", "false").await.unwrap();
        seed(&db).await.unwrap();
        let r = rows(&db).await;
        let tree = resolve(&r);

        assert!(tree.iter().all(|m| m.enabled), "every module on, remote too");
        for p in tree.iter().flat_map(|m| &m.props) {
            let opt_in = crate::features::entry(&p.id).unwrap().1.unwrap().opt_in;
            assert_eq!(p.effective, p.id != "library.builtin_mcp_puppeteer" && !opt_in, "{}", p.id);
        }
        assert_eq!(r.get("mcp_builtin_puppeteer_enabled").map(String::as_str), Some("false"));
        // Not a registry key: the MCP page switch stays off.
        assert_eq!(r.get("mcp_builtin_google_enabled").map(String::as_str), Some("false"));
        assert!(crate::features::is_on(&db, crate::inbox_api::server::FEATURE).await);
        // Remote is on as a feature, but the relay itself stays off.
        assert_eq!(r.get(crate::remote::KEY_ENABLED), None);
        // Only switches the registry has now get a row; later props keep their default.
        let feature_rows: Vec<&String> = r.keys().filter(|k| k.starts_with(crate::features::PREFIX)).collect();
        assert!(feature_rows.iter().all(|k| *k == SEEDED_KEY || default_rows().contains_key(*k)));
        assert!(!r.contains_key("feature.sessions"), "locked entries are not written");
    }

    /// An upgrade keeps what the user had; the features that came after the
    /// registry and are off by default were never theirs, so they stay off.
    #[tokio::test]
    async fn upgrade_leaves_opt_in_props_off() {
        let db = db().await;
        add_project(&db).await;
        seed(&db).await.unwrap();
        let r = rows(&db).await;

        for id in [
            crate::schedules::FEATURE,
            "orchestration.dev_servers",
            "library.skills_global",
        ] {
            let (m, p) = crate::features::entry(id).unwrap();
            assert!(p.unwrap().opt_in, "{id}");
            assert!(!r.contains_key(&p.unwrap().key(m)), "{id}");
            assert!(!crate::features::is_on(&db, id).await, "{id}");
        }
        // The off-by-default features users had before the registry still come on.
        for id in ["productivity.calendar", "productivity.secret_vault", "integrations.slack"] {
            assert!(crate::features::is_on(&db, id).await, "{id}");
        }
    }

    /// A user who never added a project still used the app: the seed must not
    /// hide the notes or accounts they have.
    #[tokio::test]
    async fn any_user_data_without_a_project_is_an_upgrade() {
        for sql in [
            "INSERT INTO notes (id, position, created_at, updated_at) VALUES ('n1', 0, 'c', 'c')",
            "INSERT INTO google_accounts (id, label, created_at) VALUES ('g1', 'me', 'c')",
            "INSERT INTO servers (id, label, host, port, username, auth_method, created_at) \
             VALUES ('v1', 'prod', 'example.com', 22, 'root', 'agent', 'c')",
            "INSERT INTO settings (key, value) VALUES ('remote_enabled', 'false')",
        ] {
            let db = db().await;
            sqlx::query(sql).execute(&db).await.unwrap();
            seed(&db).await.unwrap();
            for id in ["productivity.calendar", "productivity.notes", "integrations.google", "infra_access.vps"] {
                assert!(crate::features::is_on(&db, id).await, "{id} after {sql}");
            }
        }
    }

    #[tokio::test]
    async fn upgrade_keeps_a_legacy_key_set_to_false() {
        let db = db().await;
        add_project(&db).await;
        set_setting(&db, crate::inbox_api::ENABLED_SETTING_KEY, "false").await.unwrap();
        set_setting(&db, "mcp_builtin_puppeteer_enabled", "false").await.unwrap();
        set_setting(&db, "feature.productivity.calendar", "false").await.unwrap();
        seed(&db).await.unwrap();
        let r = rows(&db).await;

        assert_eq!(r.get(crate::inbox_api::ENABLED_SETTING_KEY).map(String::as_str), Some("false"));
        assert_eq!(r.get("mcp_builtin_puppeteer_enabled").map(String::as_str), Some("false"));
        assert_eq!(r.get("feature.productivity.calendar").map(String::as_str), Some("false"));
        assert_eq!(r.get("feature.integrations.slack").map(String::as_str), Some("true"));
    }

    #[tokio::test]
    async fn running_twice_changes_nothing() {
        for with_project in [false, true] {
            let db = db().await;
            if with_project {
                add_project(&db).await;
            }
            seed(&db).await.unwrap();
            let first = rows(&db).await;
            // A project added after the first run must not turn it into an upgrade.
            if !with_project {
                add_project(&db).await;
            }
            seed(&db).await.unwrap();
            assert_eq!(rows(&db).await, first, "with_project = {with_project}");
        }
    }

    /// A machine seeded before a prop existed has no row for it: the seed does
    /// not run again, and the prop takes its registry default.
    #[tokio::test]
    async fn a_prop_registered_after_the_seed_gets_its_default() {
        let db = db().await;
        add_project(&db).await;
        set_setting(&db, SEEDED_KEY, "1").await.unwrap();
        set_setting(&db, "feature.text_tools", "true").await.unwrap();
        set_setting(&db, "feature.text_tools.selection.translate", "true").await.unwrap();
        seed(&db).await.unwrap();
        let r = rows(&db).await;

        for id in [
            "text_tools.find_in_page",
            "text_tools.selection.quote",
            "text_tools.selection.copy_md",
            "sessions.cross_session_search",
            "sessions.rewind",
            "sessions.steer",
            "sessions.board",
            "sessions.ai_title",
            "library.agents",
            "library.commands",
            "library.import_external",
            "library.code_index",
            "app.auto_update",
            "app.whats_new",
            "app.command_palette",
            "app.storage_cleanup",
            "app.keep_awake",
            "app.disk_space_warning",
        ] {
            let (m, p) = crate::features::entry(id).unwrap();
            assert!(!r.contains_key(&p.unwrap().key(m)), "{id}");
            assert!(crate::features::is_on(&db, id).await, "{id}");
        }
    }

    /// An opt-in prop registered after the seed stays off on a machine
    /// already seeded: an upgrade does not start scheduled runs, hand an
    /// agent the dev server tools or spend quota on skill evals.
    #[tokio::test]
    async fn an_off_prop_registered_after_the_seed_stays_off() {
        let db = db().await;
        add_project(&db).await;
        set_setting(&db, SEEDED_KEY, "1").await.unwrap();
        set_setting(&db, "feature.orchestration", "true").await.unwrap();
        set_setting(&db, "feature.library", "true").await.unwrap();
        seed(&db).await.unwrap();
        let r = rows(&db).await;
        for id in [crate::schedules::FEATURE, "orchestration.dev_servers"] {
            assert!(!r.contains_key(&format!("feature.{id}")), "{id}");
            assert!(!crate::features::is_on(&db, id).await, "{id}");
        }
    }

    const REMOTE_DESKTOP_PROPS: [&str; 2] = [crate::remote::DESKTOP_FEATURE, crate::remote::TRANSFER_FEATURE];

    fn prop_key(id: &str) -> String {
        let (m, p) = crate::features::entry(id).unwrap();
        p.unwrap().key(m)
    }

    #[tokio::test]
    async fn an_upgrade_turns_remote_desktop_off_once() {
        let db = db().await;
        add_project(&db).await;
        seed(&db).await.unwrap();
        turn_remote_desktop_off_once(&db).await.unwrap();
        let r = rows(&db).await;
        assert_eq!(r.get(REMOTE_DESKTOP_OFF_KEY).map(String::as_str), Some("1"));
        for id in REMOTE_DESKTOP_PROPS {
            assert_eq!(r.get(&prop_key(id)).map(String::as_str), Some("false"), "{id}");
            assert!(!crate::features::is_on(&db, id).await, "{id}");
        }
        assert!(crate::features::is_on(&db, "remote.web_push").await);

        // Turned back on by the user: the step does not run again.
        for id in REMOTE_DESKTOP_PROPS {
            set_setting(&db, &prop_key(id), "true").await.unwrap();
        }
        turn_remote_desktop_off_once(&db).await.unwrap();
        for id in REMOTE_DESKTOP_PROPS {
            assert!(crate::features::is_on(&db, id).await, "{id}");
        }
    }

    #[tokio::test]
    async fn a_fresh_install_stores_no_remote_desktop_switch() {
        let db = db().await;
        seed(&db).await.unwrap();
        turn_remote_desktop_off_once(&db).await.unwrap();
        // Even with the module on, both keep the registry default.
        set_setting(&db, "feature.remote", "true").await.unwrap();
        let r = rows(&db).await;
        assert_eq!(r.get(REMOTE_DESKTOP_OFF_KEY).map(String::as_str), Some("1"));
        for id in REMOTE_DESKTOP_PROPS {
            assert!(!r.contains_key(&prop_key(id)), "{id}");
            assert!(!crate::features::is_on(&db, id).await, "{id}");
        }
    }

    #[tokio::test]
    async fn an_existing_flag_skips_the_seed() {
        let db = db().await;
        add_project(&db).await;
        set_setting(&db, SEEDED_KEY, "1").await.unwrap();
        let before = rows(&db).await;
        seed(&db).await.unwrap();
        assert_eq!(rows(&db).await, before);
    }
}
