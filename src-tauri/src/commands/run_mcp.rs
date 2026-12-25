//! MCP per session (UX-27).
//!
//! A session gets the MCP servers its project switches on (`project_mcp_servers`, and
//! the built-ins not in `project_builtin_mcp_disabled`), and can switch one of them off
//! for itself. It can only narrow: a server off for its project or off app-wide stays
//! off (`mcp_effective`). Only that difference is stored (`run_mcp_overrides`), so a
//! project change still reaches every session that has not overridden that server. An
//! "on" row stored before sessions could only narrow is ignored.
//!
//! [`run_mcp_selection`] is the one place that merges the two: the run launch (start and
//! resume, `runs::assemble_run_mcp`) and the credential broker both read it. App-wide
//! switches (a server's `enabled`, the built-in switches and features) still apply on
//! top, at launch. The engines load MCP servers when their process starts, so a change
//! reaches a session at its next start or resume, not the turn in flight.
//!
//! A Conductor worker is a run of its own: it gets its project's set and its own
//! overrides, never the conductor's.

use crate::commands::mcp::{builtin_mcp_globally_enabled, BUILTIN_MCP_NAMES};
use crate::db::Db;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use tauri::State;

/// `server_key` of a user server: this prefix and its `mcp_servers.id`.
pub(crate) const SERVER_KEY: &str = "server:";
/// `server_key` of a built-in server: this prefix and its name.
const BUILTIN_KEY: &str = "builtin:";

/// The servers one run is set to get: its project's set with the run's overrides.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunMcpSelection {
    /// `mcp_servers.id` of the user servers.
    pub servers: HashSet<String>,
    /// Names of the built-in servers.
    pub builtins: HashSet<String>,
}

/// Project set minus the servers the session switched off. An "on" override never adds
/// a server: a session may only narrow what its project gives it.
fn effective_selection(
    project_servers: &[String],
    project_builtins_off: &[String],
    overrides: &[(String, bool)],
) -> RunMcpSelection {
    let mut servers: HashSet<String> = project_servers.iter().cloned().collect();
    let mut builtins: HashSet<String> = BUILTIN_MCP_NAMES
        .iter()
        .filter(|n| !project_builtins_off.iter().any(|off| off == *n))
        .map(|n| n.to_string())
        .collect();
    for (key, _) in overrides.iter().filter(|(_, on)| !on) {
        let (set, name) = if let Some(id) = key.strip_prefix(SERVER_KEY) {
            (&mut servers, id)
        } else if let Some(name) = key.strip_prefix(BUILTIN_KEY) {
            (&mut builtins, name)
        } else {
            continue;
        };
        set.remove(name);
    }
    RunMcpSelection { servers, builtins }
}

async fn project_servers(db: &Db, project_id: &str) -> Result<Vec<String>, String> {
    sqlx::query_scalar("SELECT server_id FROM project_mcp_servers WHERE project_id = ?")
        .bind(project_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
}

async fn project_builtins_off(db: &Db, project_id: &str) -> Result<Vec<String>, String> {
    sqlx::query_scalar("SELECT name FROM project_builtin_mcp_disabled WHERE project_id = ?")
        .bind(project_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
}

async fn overrides(db: &Db, run_id: &str) -> Result<Vec<(String, bool)>, String> {
    sqlx::query_as::<_, (String, bool)>(
        "SELECT server_key, enabled FROM run_mcp_overrides WHERE run_id = ?",
    )
    .bind(run_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

/// What run `run_id` of `project_id` is set to get (see the module docs).
pub async fn run_mcp_selection(db: &Db, project_id: &str, run_id: &str) -> Result<RunMcpSelection, String> {
    Ok(effective_selection(
        &project_servers(db, project_id).await?,
        &project_builtins_off(db, project_id).await?,
        &overrides(db, run_id).await?,
    ))
}

/// Whether the run may use user server `id` now: in its set and switched on app-wide.
pub async fn run_uses_server(db: &Db, project_id: &str, run_id: &str, id: &str) -> Result<bool, String> {
    let on: Option<i64> = sqlx::query_scalar("SELECT 1 FROM mcp_servers WHERE id = ? AND enabled = 1 AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(on.is_some() && run_mcp_selection(db, project_id, run_id).await?.servers.contains(id))
}

/// Whether the run may use built-in `name` now: in its set and on app-wide.
pub async fn run_uses_builtin(db: &Db, project_id: &str, run_id: &str, name: &str) -> Result<bool, String> {
    Ok(builtin_mcp_globally_enabled(db, name).await
        && run_mcp_selection(db, project_id, run_id).await?.builtins.contains(name))
}

/// One server in the session's MCP menu.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct RunMcpEntry {
    /// What [`set_run_mcp_override`] takes: `server:<id>` or `builtin:<name>`.
    pub key: String,
    pub name: String,
    pub builtin: bool,
    /// `stdio` | `http` | `sse`; `None` for a built-in.
    pub transport: Option<String>,
    pub description: String,
    /// Switched on app-wide (a built-in: its switch and feature). Off, the server is
    /// not injected whatever the session says.
    pub available: bool,
    pub enabled_for_project: bool,
    /// What the session gets: on app-wide, on for the project, and not switched off
    /// by the session.
    pub enabled: bool,
    /// `override` when the session switched it off, `project` when it follows the project.
    pub source: &'static str,
    /// The level that keeps it off, which the session cannot undo: `app` (wins when
    /// both are off) or `project`; `None` when the session may switch it.
    pub locked_by: Option<&'static str>,
}

/// The level that keeps a server off for a session: app-wide wins over the project.
fn lock_level(available: bool, enabled_for_project: bool) -> Option<&'static str> {
    if !available {
        Some("app")
    } else if !enabled_for_project {
        Some("project")
    } else {
        None
    }
}

async fn run_project(db: &Db, run_id: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT project_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("unknown run: {run_id}"))
}

/// The session's MCP menu: the built-ins, then every user server by name.
pub async fn list_run_mcp(db: &Db, run_id: &str) -> Result<Vec<RunMcpEntry>, String> {
    use sqlx::Row;
    let project_id = run_project(db, run_id).await?;
    let in_project: HashSet<String> = project_servers(db, &project_id).await?.into_iter().collect();
    let builtins_off = project_builtins_off(db, &project_id).await?;
    let overridden: HashMap<String, bool> = overrides(db, run_id).await?.into_iter().collect();
    let tree = crate::features::commands::load(db).await.unwrap_or_default();

    let entry = |key: String, name: String, builtin, transport, description, available: bool, project: bool| {
        let off = overridden.get(&key) == Some(&false);
        let locked_by = lock_level(available, project);
        RunMcpEntry {
            enabled: locked_by.is_none() && !off,
            source: if off { "override" } else { "project" },
            locked_by,
            key,
            name,
            builtin,
            transport,
            description,
            available,
            enabled_for_project: project,
        }
    };

    let mut out = Vec::new();
    for name in BUILTIN_MCP_NAMES {
        out.push(entry(
            format!("{BUILTIN_KEY}{name}"),
            name.to_string(),
            true,
            None,
            String::new(),
            crate::commands::mcp_effective::builtin_on_app_wide(db, &tree, name).await,
            !builtins_off.iter().any(|off| off == name),
        ));
    }
    let rows = sqlx::query("SELECT id, name, description, transport, enabled, connector_account FROM mcp_servers \
         WHERE deleted_at IS NULL ORDER BY name")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    // claude.ai connectors: only the run's Claude profile's (none for Codex, none when the
    // profile cannot be resolved), like the launch.
    let profile = crate::mcp_discovery::connectors::profile_of_run(db, run_id).await.unwrap_or(None);
    for row in rows {
        let connector_account: Option<String> = row.get("connector_account");
        if row.get::<String, _>("transport") == "claudeai" && (profile.is_none() || connector_account != profile) {
            continue;
        }
        let id: String = row.get("id");
        let project = in_project.contains(&id);
        out.push(entry(
            format!("{SERVER_KEY}{id}"),
            row.get("name"),
            false,
            Some(row.get("transport")),
            row.try_get::<Option<String>, _>("description").ok().flatten().unwrap_or_default(),
            row.get::<i64, _>("enabled") != 0,
            project,
        ));
    }
    Ok(out)
}

/// Switch server `key` off for one session, or follow the project again
/// (`enabled` = `None` or `Some(true)`). Only a server on app-wide and for the
/// project can be switched: `Some(true)` on any other is refused, since a
/// session may only narrow. Setting what the project already says clears the
/// override, so only a real difference is stored. Returns the updated menu.
pub async fn set_override(
    db: &Db,
    run_id: &str,
    key: &str,
    enabled: Option<bool>,
) -> Result<Vec<RunMcpEntry>, String> {
    let project_id = run_project(db, run_id).await?;
    let (name, available, project_value) = if let Some(id) = key.strip_prefix(SERVER_KEY) {
        let row: Option<(String, bool)> = sqlx::query_as("SELECT name, enabled FROM mcp_servers WHERE id = ? AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        let Some((name, available)) = row else {
            return Err(format!("unknown MCP server: {id}"));
        };
        (name, available, project_servers(db, &project_id).await?.iter().any(|s| s == id))
    } else if let Some(name) = key.strip_prefix(BUILTIN_KEY).filter(|n| BUILTIN_MCP_NAMES.contains(n)) {
        (
            name.to_string(),
            crate::commands::mcp_effective::builtin_on_app_wide_now(db, name).await,
            !project_builtins_off(db, &project_id).await?.iter().any(|off| off == name),
        )
    } else {
        return Err(format!("unknown MCP server key: {key}"));
    };
    if enabled == Some(true) {
        match lock_level(available, project_value) {
            Some("app") => return Err(format!("MCP server '{name}' is off app-wide")),
            Some(_) => return Err(format!("MCP server '{name}' is off for this project")),
            None => {}
        }
    }

    match enabled {
        Some(on) if on != project_value => {
            sqlx::query(
                "INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES (?, ?, ?, ?) \
                 ON CONFLICT (run_id, server_key) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
            )
            .bind(run_id)
            .bind(key)
            .bind(on)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        }
        _ => {
            sqlx::query("DELETE FROM run_mcp_overrides WHERE run_id = ? AND server_key = ?")
                .bind(run_id)
                .bind(key)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    list_run_mcp(db, run_id).await
}

#[tauri::command]
pub async fn get_run_mcp(db: State<'_, Db>, run_id: String) -> Result<Vec<RunMcpEntry>, String> {
    list_run_mcp(db.inner(), &run_id).await
}

#[tauri::command]
pub async fn set_run_mcp_override(
    db: State<'_, Db>,
    run_id: String,
    key: String,
    enabled: Option<bool>,
) -> Result<Vec<RunMcpEntry>, String> {
    set_override(db.inner(), &run_id, &key, enabled).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c'), ('p2', 'b', '/b', 'c')",
            "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c'), ('r2', 'p1', 'session', 'c')",
            "INSERT INTO mcp_servers (id, name, transport, url, enabled, created_at) VALUES
                ('m1', 'alpha', 'http', 'https://a', 1, 'c'),
                ('m2', 'beta', 'http', 'https://b', 1, 'c'),
                ('m3', 'gamma', 'http', 'https://g', 0, 'c')",
            "INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', 'm1', 'c'), ('p1', 'm3', 'c')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    async fn stored_overrides(db: &Db) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM run_mcp_overrides").fetch_one(db).await.unwrap()
    }

    fn entry<'a>(menu: &'a [RunMcpEntry], key: &str) -> &'a RunMcpEntry {
        menu.iter().find(|e| e.key == key).unwrap()
    }

    #[test]
    fn the_effective_set_is_the_project_set_minus_what_the_session_switched_off() {
        let project = vec!["m1".to_string(), "m2".to_string()];
        let off = vec!["google".to_string()];
        // No override: the project set.
        let s = effective_selection(&project, &off, &[]);
        assert_eq!((s.servers, s.builtins), (set(&["m1", "m2"]), set(&["puppeteer"])));
        // "Off" narrows; "on" never widens; unknown prefixes are ignored.
        let s = effective_selection(
            &project,
            &off,
            &[
                ("server:m2".into(), false),
                ("server:m9".into(), true),
                ("builtin:google".into(), true),
                ("builtin:puppeteer".into(), false),
                ("m1".into(), false),
            ],
        );
        assert_eq!((s.servers, s.builtins), (set(&["m1"]), set(&[])));
    }

    #[tokio::test]
    async fn a_session_without_overrides_follows_the_project() {
        let db = test_db().await;
        let s = run_mcp_selection(&db, "p1", "r1").await.unwrap();
        assert_eq!(s.servers, set(&["m1", "m3"]));
        assert_eq!(s.builtins, set(&["puppeteer", "google"]));

        // The project changes: the session follows.
        crate::commands::mcp::set_project_mcp_server_enabled(&db, "p1", "m2", true).await.unwrap();
        crate::commands::mcp::set_project_builtin_mcp(&db, "p1", "google", false).await.unwrap();
        let s = run_mcp_selection(&db, "p1", "r1").await.unwrap();
        assert_eq!(s.servers, set(&["m1", "m2", "m3"]));
        assert_eq!(s.builtins, set(&["puppeteer"]));
    }

    #[tokio::test]
    async fn a_session_can_switch_off_a_server_its_project_gives_it_and_reset_clears_it() {
        let db = test_db().await;
        set_override(&db, "r1", "server:m1", Some(false)).await.unwrap();
        let menu = set_override(&db, "r1", "builtin:puppeteer", Some(false)).await.unwrap();
        let s = run_mcp_selection(&db, "p1", "r1").await.unwrap();
        assert_eq!(s.servers, set(&["m3"]));
        assert_eq!(s.builtins, set(&["google"]));
        // Only r1: r2 keeps the project set.
        assert_eq!(run_mcp_selection(&db, "p1", "r2").await.unwrap().servers, set(&["m1", "m3"]));

        let alpha = entry(&menu, "server:m1");
        assert_eq!((alpha.enabled, alpha.enabled_for_project, alpha.source, alpha.locked_by), (false, true, "override", None));
        // Built-ins first, then servers by name.
        let keys: Vec<_> = menu.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["builtin:puppeteer", "builtin:google", "server:m1", "server:m2", "server:m3"]);

        // Reset (or "on", which is what the project says): back to the project.
        set_override(&db, "r1", "server:m1", None).await.unwrap();
        set_override(&db, "r1", "builtin:puppeteer", Some(true)).await.unwrap();
        let s = run_mcp_selection(&db, "p1", "r1").await.unwrap();
        assert_eq!((s.servers, s.builtins), (set(&["m1", "m3"]), set(&["puppeteer", "google"])));
        assert_eq!(stored_overrides(&db).await, 0);
    }

    #[tokio::test]
    async fn a_session_cannot_switch_on_a_server_that_is_off_for_its_project_or_app_wide() {
        let db = test_db().await;
        // m2 is on app-wide but not for p1.
        let err = set_override(&db, "r1", "server:m2", Some(true)).await.unwrap_err();
        assert!(err.contains("'beta' is off for this project"), "{err}");
        // m3 is in p1's set but off app-wide: app-wide is named.
        let err = set_override(&db, "r1", "server:m3", Some(true)).await.unwrap_err();
        assert!(err.contains("'gamma' is off app-wide"), "{err}");
        // A built-in the project switched off.
        crate::commands::mcp::set_project_builtin_mcp(&db, "p1", "puppeteer", false).await.unwrap();
        assert!(set_override(&db, "r1", "builtin:puppeteer", Some(true)).await.is_err());
        assert_eq!(stored_overrides(&db).await, 0);

        let menu = list_run_mcp(&db, "r1").await.unwrap();
        let lock = |k: &str| (entry(&menu, k).enabled, entry(&menu, k).locked_by);
        assert_eq!(lock("server:m2"), (false, Some("project")));
        assert_eq!(lock("server:m3"), (false, Some("app")));
        assert_eq!(lock("builtin:puppeteer"), (false, Some("project")));
        assert_eq!(lock("server:m1"), (true, None));
    }

    #[tokio::test]
    async fn an_on_override_stored_before_sessions_could_only_narrow_is_ignored() {
        let db = test_db().await;
        sqlx::query(
            "INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES
                ('r1', 'server:m2', 1, 'c'), ('r1', 'builtin:google', 1, 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        crate::commands::mcp::set_project_builtin_mcp(&db, "p1", "google", false).await.unwrap();
        let s = run_mcp_selection(&db, "p1", "r1").await.unwrap();
        assert_eq!((s.servers, s.builtins), (set(&["m1", "m3"]), set(&["puppeteer"])));
        assert!(!run_uses_server(&db, "p1", "r1", "m2").await.unwrap());
        let menu = list_run_mcp(&db, "r1").await.unwrap();
        let beta = entry(&menu, "server:m2");
        assert_eq!((beta.enabled, beta.source, beta.locked_by), (false, "project", Some("project")));
    }

    #[tokio::test]
    async fn only_a_difference_from_the_project_is_stored() {
        let db = test_db().await;
        // m1 is already on for the project.
        let menu = set_override(&db, "r1", "server:m1", Some(true)).await.unwrap();
        assert_eq!(entry(&menu, "server:m1").source, "project");
        assert_eq!(stored_overrides(&db).await, 0);
        // Switching back to the project's value drops the override.
        set_override(&db, "r1", "server:m1", Some(false)).await.unwrap();
        assert_eq!(stored_overrides(&db).await, 1);
        set_override(&db, "r1", "server:m1", Some(true)).await.unwrap();
        assert_eq!(stored_overrides(&db).await, 0);
    }

    #[tokio::test]
    async fn bad_keys_and_unknown_runs_are_refused() {
        let db = test_db().await;
        for k in ["server:nope", "builtin:github", "m1", ""] {
            assert!(set_override(&db, "r1", k, Some(false)).await.is_err(), "{k}");
        }
        assert!(set_override(&db, "r9", "server:m1", Some(false)).await.is_err());
        assert!(list_run_mcp(&db, "r9").await.is_err());
    }

    #[tokio::test]
    async fn the_app_wide_switch_still_applies_on_top() {
        let db = test_db().await;
        // m3 is in the project set but switched off app-wide.
        assert!(!run_uses_server(&db, "p1", "r1", "m3").await.unwrap());
        assert!(run_uses_server(&db, "p1", "r1", "m1").await.unwrap());
        assert!(!run_uses_server(&db, "p1", "r1", "m2").await.unwrap());

        crate::commands::settings::set_setting(&db, "mcp_builtin_google_enabled", "true").await.unwrap();
        assert!(run_uses_builtin(&db, "p1", "r1", "google").await.unwrap());
        crate::commands::settings::set_setting(&db, "mcp_builtin_google_enabled", "false").await.unwrap();
        assert!(!run_uses_builtin(&db, "p1", "r1", "google").await.unwrap());
    }

    #[tokio::test]
    async fn overrides_go_with_their_run_and_their_server() {
        let db = test_db().await;
        set_override(&db, "r1", "server:m1", Some(false)).await.unwrap();
        set_override(&db, "r2", "server:m1", Some(false)).await.unwrap();
        set_override(&db, "r2", "builtin:google", Some(false)).await.unwrap();
        let count = |sql: &'static str| {
            let db = db.clone();
            async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&db).await.unwrap() }
        };
        // Purging a session drops its overrides.
        sqlx::query("DELETE FROM runs WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM run_mcp_overrides WHERE run_id = 'r1'").await, 0);
        assert_eq!(count("SELECT COUNT(*) FROM run_mcp_overrides WHERE run_id = 'r2'").await, 2);
        // Deleting a server drops the overrides on it.
        sqlx::query("DELETE FROM mcp_servers WHERE id = 'm1'").execute(&db).await.unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM run_mcp_overrides").await, 1);
        // Purging the project drops the rest.
        sqlx::query("DELETE FROM projects WHERE id = 'p1'").execute(&db).await.unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM run_mcp_overrides").await, 0);
    }
}
