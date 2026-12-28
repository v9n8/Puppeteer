use super::*;
use crate::commands::mcp::{import_backup_mcp, resolve_run_mcp_servers, McpLaunch};
use crate::commands::mcp_effective::{require_server_on_app_wide, servers_on};
use crate::commands::run_mcp::{list_run_mcp, run_uses_server, set_override};
use crate::commands::settings_backup::Upsert;
use crate::import::apply::{import_server, OnConflict, Pick, Status};
use crate::secrets;
use crate::slack_threads::token::{self, AuthCache, SecretLookup};
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// `alpha` (`live`) and `slack` (`gone`, holding a Slack token as secret env) are on app-wide
/// and for project `p1`, which has session `r1`. Each test sends `gone` to the Trash. The
/// secret store is shared by the test binary, so `gone` is a fresh id per test.
struct Fx {
    db: Db,
    gone: String,
}

async fn fixture() -> Fx {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let gone = uuid::Uuid::new_v4().to_string();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')".to_string(),
        "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')".to_string(),
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('live', 'alpha', 'stdio', 'npx', 1, 'c1')"
            .to_string(),
        format!(
            "INSERT INTO mcp_servers (id, name, transport, command, env_keys, enabled, created_at, source_kind, source_ref, source_name) \
             VALUES ('{gone}', 'slack', 'stdio', 'slack-mcp', '[\"{}\"]', 1, 'c2', 'S2', '/x/.claude.json', 'slack')",
            token::TOKEN_ENV_KEY
        ),
        format!("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', 'live', 'c'), ('p1', '{gone}', 'c')"),
    ] {
        sqlx::query(&sql).execute(&db).await.unwrap();
    }
    let env = HashMap::from([(token::TOKEN_ENV_KEY.to_string(), "xoxp-test-token".to_string())]);
    secrets::set_mcp_secrets(&gone, &env, &HashMap::new()).unwrap();
    Fx { db, gone }
}

async fn count(db: &Db, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar(sql).bind(id).fetch_one(db).await.unwrap()
}

fn names(servers: Vec<McpServer>) -> Vec<String> {
    servers.into_iter().map(|s| s.name).collect()
}

fn launch() -> McpLaunch {
    McpLaunch {
        node_bin: "/opt/node".into(),
        launcher: "/l.mjs".into(),
        broker_sock: "/tmp/b.sock".into(),
        project_id: "p1".into(),
        run_id: "r1".into(),
        proxy_url: None,
    }
}

#[tokio::test]
async fn trash_keeps_row_secrets_links_and_overrides() {
    let Fx { db, gone } = fixture().await;
    sqlx::query("INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES ('r1', ?, 0, 'c')")
        .bind(format!("server:{gone}"))
        .execute(&db)
        .await
        .unwrap();
    assert!(trash(&db, &gone).await.unwrap());
    assert!(!trash(&db, &gone).await.unwrap(), "in the Trash already");
    assert!(is_trashed(&db, &gone).await.unwrap());
    assert_eq!(names(live_servers(&db).await.unwrap()), ["alpha"]);
    assert!(live_server(&db, &gone).await.unwrap_err().starts_with("MCP server not found"));
    assert_eq!(live_server(&db, "live").await.unwrap().name, "alpha");
    assert_eq!(secrets::get_mcp_secrets(&gone).env[token::TOKEN_ENV_KEY], "xoxp-test-token", "secrets stay until a purge");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_mcp_servers WHERE server_id = ?", &gone).await, 1);
    let key = format!("server:{gone}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM run_mcp_overrides WHERE server_key = ?", &key).await, 1);
}

#[tokio::test]
async fn trashed_server_is_not_injected_for_claude_or_codex() {
    let Fx { db, gone } = fixture().await;
    let ids: HashSet<String> = ["live".to_string(), gone.clone()].into();
    for engine in ["claude", "codex"] {
        let (map, _) = resolve_run_mcp_servers(&db, &ids, engine, &launch(), None).await;
        assert!(map.get("slack").is_some() && map.get("alpha").is_some(), "{engine}: both before: {map}");
    }
    assert!(run_uses_server(&db, "p1", "r1", &gone).await.unwrap());

    trash(&db, &gone).await.unwrap();
    for engine in ["claude", "codex"] {
        let (map, skipped) = resolve_run_mcp_servers(&db, &ids, engine, &launch(), None).await;
        assert!(map.get("slack").is_none() && map.get("alpha").is_some(), "{engine}: {map}");
        assert!(!skipped.iter().any(|s| s.server == "slack"), "{engine}: not even named");
    }
    let only_live: HashSet<String> = ["live".to_string()].into();
    assert_eq!(servers_on(&db, None).await.unwrap(), only_live);
    assert_eq!(servers_on(&db, Some("p1")).await.unwrap(), only_live);
    assert!(!run_uses_server(&db, "p1", "r1", &gone).await.unwrap());
    let refused = crate::runs::broker::mcp_creds::server_for_run(&db, "p1", "r1", &gone).await;
    assert!(refused.is_err(), "the broker hands out nothing");
}

#[tokio::test]
async fn trashed_server_is_hidden_from_run_menu_and_switches() {
    let Fx { db, gone } = fixture().await;
    let key = format!("server:{gone}");
    let keys = |menu: Vec<crate::commands::run_mcp::RunMcpEntry>| menu.into_iter().map(|e| e.key).collect::<Vec<_>>();
    assert!(keys(list_run_mcp(&db, "r1").await.unwrap()).contains(&key));
    sqlx::query(
        "INSERT INTO mcp_servers (id, name, transport, enabled, created_at, deleted_at) \
         VALUES ('conn', 'claude_ai_Drive-global', 'claudeai', 1, 'c', 'd')",
    )
    .execute(&db)
    .await
    .unwrap();

    trash(&db, &gone).await.unwrap();
    assert!(!keys(list_run_mcp(&db, "r1").await.unwrap()).contains(&key));
    assert!(set_override(&db, "r1", &key, Some(false)).await.unwrap_err().starts_with("unknown MCP server"));
    assert!(require_server_on_app_wide(&db, &gone).await.unwrap_err().starts_with("unknown MCP server"));
    use crate::mcp_discovery::connectors::{set_connector_access, set_connector_enabled};
    assert!(set_connector_enabled(&db, "conn", false).await.is_err());
    assert!(set_connector_access(&db, "conn", "read").await.is_err());
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM mcp_servers WHERE id = 'conn'").fetch_one(&db).await.unwrap();
    assert!(enabled, "a trashed connector is not switched");
}

#[tokio::test]
async fn backup_skips_trashed_and_import_revives_it() {
    let Fx { db, gone } = fixture().await;
    sqlx::query(
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at, proposed, deleted_at) \
         VALUES ('prop', 'proposed', 'stdio', 'npx', 0, 'c', 1, 'd')",
    )
    .execute(&db)
    .await
    .unwrap();
    let saved = {
        let row = sqlx::query(&format!("SELECT {SELECT_COLS} FROM mcp_servers WHERE id = ?"))
            .bind(&gone)
            .fetch_one(&db)
            .await
            .unwrap();
        row_to_server(&row)
    };
    trash(&db, &gone).await.unwrap();

    let backup = crate::commands::mcp_proposed::backup_servers(&db).await.unwrap();
    assert_eq!(names(backup), ["alpha"], "no trashed server, so none of its secrets either");
    assert!(crate::commands::mcp_sources::collect(&db).await.unwrap().is_empty(), "its source stays out");
    let linked: Vec<String> = sqlx::query_scalar(BACKUP_PROJECT_NAMES).bind("p1").fetch_all(&db).await.unwrap();
    assert_eq!(linked, ["alpha"]);
    // Left out of the file, yet the import writes to them: the preview says "overwrite".
    let unexported: Vec<String> = sqlx::query_scalar(UNEXPORTED_NAMES).fetch_all(&db).await.unwrap();
    assert_eq!(unexported, ["proposed", "slack"]);

    let (outcome, _) = import_backup_mcp(&db, &gone, &saved, None).await.unwrap();
    assert_eq!(outcome, Upsert::Updated, "same fields, but it came back from the Trash");
    assert!(!is_trashed(&db, &gone).await.unwrap());
    assert_eq!(names(live_servers(&db).await.unwrap()), ["alpha", "slack"]);
    assert_eq!(secrets::get_mcp_secrets(&gone).env.len(), 1, "its secrets come back with it");
    let (again, _) = import_backup_mcp(&db, &gone, &saved, None).await.unwrap();
    assert_eq!(again, Upsert::Unchanged);
}

#[tokio::test]
async fn remote_toggles_hide_trashed_server() {
    let Fx { db, gone } = fixture().await;
    let ids = |v: serde_json::Value| {
        v["mcp_servers"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let before = serde_json::to_value(crate::remote::data::project_toggles(&db, "p1").await.unwrap()).unwrap();
    assert!(ids(before).contains(&gone));
    assert!(!remote_toggle_refused(&db, TABLE, &gone).await);
    trash(&db, &gone).await.unwrap();
    let after = serde_json::to_value(crate::remote::data::project_toggles(&db, "p1").await.unwrap()).unwrap();
    assert_eq!(ids(after), ["live"]);
    // The phone's toggle (`remote::data::toggle_set`) refuses it, and only it.
    assert!(remote_toggle_refused(&db, TABLE, &gone).await);
    assert!(!remote_toggle_refused(&db, TABLE, "live").await);
    assert!(!remote_toggle_refused(&db, "skills", &gone).await, "other tables are not MCP servers");
    // The event handlers need an AppHandle (no mock runtime here): check they ask.
    let remote = include_str!("../remote/data.rs").replace("\r\n", "\n");
    assert!(remote.contains("if refused || !exists(db, table, &id).await"));
}

#[tokio::test]
async fn test_connection_reuses_stored_secrets_of_a_live_server_only() {
    let Fx { db, gone } = fixture().await;
    let lent = |s: McpSecrets| s.env.get(token::TOKEN_ENV_KEY).cloned();
    assert_eq!(lent(stored_secrets_if_live(&db, Some(gone.as_str())).await).as_deref(), Some("xoxp-test-token"));
    assert_eq!(lent(stored_secrets_if_live(&db, None).await), None, "a new server has none");
    // Secrets left in the store under an id with no row (a purge whose secret delete failed).
    let orphan = uuid::Uuid::new_v4().to_string();
    let env = HashMap::from([(token::TOKEN_ENV_KEY.to_string(), "xoxp-test-token".to_string())]);
    secrets::set_mcp_secrets(&orphan, &env, &HashMap::new()).unwrap();
    assert_eq!(lent(secrets::get_mcp_secrets(&orphan)).as_deref(), Some("xoxp-test-token"));
    assert_eq!(lent(stored_secrets_if_live(&db, Some(orphan.as_str())).await), None, "no row");
    trash(&db, &gone).await.unwrap();
    assert_eq!(lent(stored_secrets_if_live(&db, Some(gone.as_str())).await), None, "in the Trash");
    let mcp = include_str!("../commands/mcp.rs").replace("\r\n", "\n");
    assert!(mcp.contains("let prev = mcp_server::stored_secrets_if_live(db.inner(), payload.id.as_deref()).await;"));
}

#[test]
fn a_failed_secret_delete_is_a_purge_leftover_naming_the_server_only() {
    let leftover = secrets_leftover("id-1", "slack", Err(anyhow::anyhow!("store locked: xoxp-secret"))).unwrap();
    assert!(leftover.contains("'slack'"), "{leftover}");
    assert!(!leftover.contains("locked") && !leftover.contains("xoxp"), "the error stays out: {leftover}");
    assert_eq!(secrets_leftover("id-1", "slack", Ok(())), None);
    let src = include_str!("mcp_server.rs").replace("\r\n", "\n");
    assert!(src.contains("outcome.leftovers.extend(secrets_leftover(id, &name, crate::secrets::delete_mcp_secrets(id)));"));
}

#[tokio::test]
async fn a_failed_trash_read_lends_no_secrets_and_refuses_the_toggle() {
    let Fx { db, gone } = fixture().await;
    db.close().await;
    assert!(stored_secrets_if_live(&db, Some(gone.as_str())).await.env.is_empty());
    assert!(remote_toggle_refused(&db, TABLE, &gone).await);
}

#[tokio::test]
async fn slack_token_and_channel_sources_skip_trashed() {
    let Fx { db, gone } = fixture().await;
    let lookup: SecretLookup = Arc::new(|_: &str| Some("xoxp-test-token".to_string()));
    let cache = AuthCache::default();
    let token_ids = |s: Vec<token::TokenSource>| s.into_iter().map(|t| t.server_id).collect::<Vec<_>>();
    assert_eq!(token_ids(token::sources(&db, &lookup, Some("p1")).await.unwrap()), [gone.clone()]);
    let channel_ids = |s: Vec<crate::slack_threads::channel_info::SlackChannelSource>| {
        s.into_iter().map(|c| c.server_id).collect::<Vec<_>>()
    };
    assert_eq!(channel_ids(crate::slack_threads::channel_info::list(&db, &lookup, &cache).await.unwrap()), [gone.clone()]);

    trash(&db, &gone).await.unwrap();
    assert!(token::sources(&db, &lookup, Some("p1")).await.unwrap().is_empty());
    assert!(token::sources(&db, &lookup, None).await.unwrap().is_empty());
    assert!(crate::slack_threads::channel_info::list(&db, &lookup, &cache).await.unwrap().is_empty());
}

#[tokio::test]
async fn name_in_trash_blocks_create_and_rename() {
    let Fx { db, gone } = fixture().await;
    trash(&db, &gone).await.unwrap();
    let in_trash = check_name_free(&db, "slack", None).await.unwrap_err();
    assert!(in_trash.starts_with("trash_name_in_trash: 'slack' "), "{in_trash}");
    let renamed = check_name_free(&db, "slack", Some("live")).await.unwrap_err();
    assert!(renamed.starts_with("trash_name_in_trash: 'slack' "), "{renamed}");
    assert_eq!(check_name_free(&db, "alpha", None).await, Err("MCP server 'alpha' already exists".to_string()));
    assert_eq!(check_name_free(&db, "alpha", Some("live")).await, Ok(()), "its own name");
    assert_eq!(check_name_free(&db, "beta", None).await, Ok(()));
    assert!(name_held_by_trashed(&db, "SLACK").await.unwrap(), "case-insensitive like the import");
    assert!(!name_held_by_trashed(&db, "alpha").await.unwrap());
    assert!(!name_held_by_trashed(&db, "beta").await.unwrap());
}

#[tokio::test]
async fn import_on_a_trashed_name() {
    let Fx { db, gone } = fixture().await;
    trash(&db, &gone).await.unwrap();
    let export = crate::commands::mcp::McpServerExport {
        name: "slack".into(),
        description: String::new(),
        transport: "stdio".into(),
        command: Some("other".into()),
        args: vec![],
        url: None,
        env: HashMap::new(),
        headers: HashMap::new(),
        enabled: true,
    };
    let cand = crate::import::mcp_candidate(std::path::Path::new("/x/.mcp.json"), "slack", export);
    let no_secrets = |_: &str, _: &HashMap<String, String>, _: &HashMap<String, String>| -> Result<(), String> { Ok(()) };
    let pick = |on_conflict| Pick { id: cand.id.clone(), name: None, on_conflict };
    for on_conflict in [OnConflict::Skip, OnConflict::Overwrite] {
        let err = import_server(&db, &cand, &pick(on_conflict), &no_secrets).await.unwrap_err();
        assert!(err.starts_with("trash_name_in_trash: 'slack' "), "{on_conflict:?}: {err}");
    }
    let renamed = import_server(&db, &cand, &pick(OnConflict::Rename), &no_secrets).await.unwrap();
    assert_eq!(renamed, (Status::Imported, "slack-2".to_string()));
    let trashed: (String, Option<String>) = sqlx::query_as("SELECT command, deleted_at FROM mcp_servers WHERE id = ?")
        .bind(&gone)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(trashed.0, "slack-mcp", "the trashed row is untouched");
    assert!(trashed.1.is_some());
}

#[tokio::test]
async fn list_restore_and_twin() {
    let Fx { db, gone } = fixture().await;
    assert!(list(&db).await.unwrap().is_empty());
    trash(&db, &gone).await.unwrap();
    trash(&db, "live").await.unwrap();
    sqlx::query("UPDATE mcp_servers SET deleted_at = CASE id WHEN 'live' THEN '2026-12-02' ELSE '2026-12-01' END")
        .execute(&db)
        .await
        .unwrap();
    let items = list(&db).await.unwrap();
    assert_eq!(
        items[1],
        TrashItem {
            kind: TrashKind::McpServer,
            id: gone.clone(),
            name: "slack".into(),
            project_id: None,
            project_name: None,
            deleted_at: "2026-12-01".into(),
            created_at: "c2".into(),
            detail: Some("stdio".into()),
        }
    );
    assert_eq!(items[0].id, "live", "last trashed first");

    // The UNIQUE column keeps a live twin from existing: the twin query finds none.
    let twin: Option<String> = sqlx::query_scalar(TWIN_SQL).bind(&gone).fetch_optional(&db).await.unwrap();
    assert_eq!(twin, None);
    restore(&db, &gone).await.unwrap();
    assert_eq!(restore(&db, &gone).await, Err(shared::NOT_IN_TRASH.to_string()), "live already");
    assert_eq!(names(live_servers(&db).await.unwrap()), ["slack"]);
    assert_eq!(secrets::get_mcp_secrets(&gone).env.len(), 1);
    let ids = servers_on(&db, Some("p1")).await.unwrap();
    assert!(ids.contains(&gone), "back in its project");
}

#[tokio::test]
async fn purge_refuses_live_and_removes_row_links_overrides_secrets() {
    let Fx { db, gone } = fixture().await;
    let app_data = std::env::temp_dir();
    let key = format!("server:{gone}");
    sqlx::query("INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES ('r1', ?, 0, 'c')")
        .bind(&key)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(purge(&db, &app_data, &gone).await, Err(shared::NOT_IN_TRASH.to_string()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM mcp_servers WHERE id = ?", &gone).await, 1, "a live one stays");

    trash(&db, &gone).await.unwrap();
    assert_eq!(purge(&db, &app_data, &gone).await, Ok(PurgeOutcome::default()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM mcp_servers WHERE id = ?", &gone).await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_mcp_servers WHERE server_id = ?", &gone).await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM run_mcp_overrides WHERE server_key = ?", &key).await, 0);
    assert!(secrets::get_mcp_secrets(&gone).env.is_empty(), "its secrets are gone");
    assert_eq!(purge(&db, &app_data, &gone).await, Err(shared::NOT_IN_TRASH.to_string()), "gone for good");
}

#[tokio::test]
async fn saving_project_list_keeps_trashed_links() {
    let Fx { db, gone } = fixture().await;
    trash(&db, &gone).await.unwrap();
    {
        let mut conn = db.acquire().await.unwrap();
        clear_project_links(&mut *conn, "p1").await.unwrap();
    }
    let left: Vec<String> = sqlx::query_scalar("SELECT server_id FROM project_mcp_servers WHERE project_id = 'p1'")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(left, [gone.clone()], "the live link is cleared, the trashed one kept");
}

/// Through the shared Trash commands' dispatch (`trash_kinds/mod.rs`).
#[tokio::test]
async fn the_trash_commands_reach_this_kind() {
    let Fx { db, gone } = fixture().await;
    trash(&db, &gone).await.unwrap();
    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.iter().map(|i| (i.kind, i.id.as_str())).collect::<Vec<_>>(), [(TrashKind::McpServer, gone.as_str())]);
    restore_item_inner(&db, TrashKind::McpServer, &gone).await.unwrap();
    assert_eq!(names(live_servers(&db).await.unwrap()), ["alpha", "slack"]);
    trash(&db, &gone).await.unwrap();
    purge_item_inner(&db, &std::env::temp_dir(), TrashKind::McpServer, &gone).await.unwrap();
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

/// A Restore landing between the purge's Trash check and its DELETE: the guarded delete
/// refuses the live server, so the purge never reaches its secrets.
#[tokio::test]
async fn the_guarded_delete_keeps_a_live_server_and_its_secrets() {
    let Fx { db, gone } = fixture().await;
    assert_eq!(delete_trashed_row(&db, &gone).await, Err(shared::NOT_IN_TRASH.to_string()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM mcp_servers WHERE id = ?", &gone).await, 1, "a live one stays");
    assert_eq!(secrets::get_mcp_secrets(&gone).env.len(), 1, "with its secrets");
}
