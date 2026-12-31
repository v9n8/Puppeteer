//! The stored secrets of the MCP servers a run starts with, read on the blocking pool: a Keychain
//! read can wait behind a macOS prompt, and on an async worker it would stall every task queued
//! there at each run start.

use super::mcp::{row_to_server, McpServer};
use crate::secrets::{self, McpSecrets};
use sqlx::sqlite::SqliteRow;
use std::collections::{HashMap, HashSet};

/// The servers of `rows` whose id is in `wanted`, in row order, each with its stored secrets. Empty
/// when the read task failed (logged): the run then starts without them, as when the server list
/// cannot be read, never with servers missing their secrets.
pub(crate) async fn selected(rows: &[SqliteRow], wanted: &HashSet<String>) -> Vec<(McpServer, McpSecrets)> {
    let servers: Vec<McpServer> = rows.iter().map(row_to_server).filter(|s| wanted.contains(&s.id)).collect();
    let ids: Vec<String> = servers.iter().map(|s| s.id.clone()).collect();
    match tokio::task::spawn_blocking(move || read_all(&ids)).await {
        Ok(found) => servers.into_iter().zip(found).collect(),
        Err(e) => {
            tracing::warn!(event = "mcp_run_secrets_task_failed", error = %e);
            Vec::new()
        }
    }
}

/// One entry per id, in order: `selected` pairs them by position.
fn read_all(ids: &[String]) -> Vec<McpSecrets> {
    ids.iter().map(|id| secrets::get_mcp_secrets(id)).collect()
}

/// One server's stored secrets for the broker (each proxied MCP request, each stdio launch). A failed
/// task is an error, so the broker refuses the request rather than send it without its credentials.
pub(crate) async fn stored(id: String) -> Result<McpSecrets, String> {
    tokio::task::spawn_blocking(move || secrets::get_mcp_secrets(&id)).await.map_err(|e| {
        tracing::warn!(event = "mcp_broker_secrets_task_failed", error = %e);
        "MCP server secrets could not be read".to_string()
    })
}

/// Per Google account row (column `id`), in order, whether it has a stored token; `None` when no OAuth
/// client is stored or the read task failed (logged): the run then starts without the built-in Google
/// server.
pub(crate) async fn google_tokens(rows: &[SqliteRow]) -> Option<Vec<bool>> {
    use sqlx::Row;
    let ids: Vec<String> = rows.iter().map(|r| r.get("id")).collect();
    tokio::task::spawn_blocking(move || google_tokens_now(&ids)).await.unwrap_or_else(|e| {
        tracing::warn!(event = "builtin_google_secrets_task_failed", error = %e);
        None
    })
}

fn google_tokens_now(ids: &[String]) -> Option<Vec<bool>> {
    secrets::get_google_client()?;
    Some(token_flags(ids))
}

/// Whether each id has a stored token, in order. Apart from `google_tokens_now` so a test can check
/// the flags without storing an OAuth client in the store the whole test binary shares.
fn token_flags(ids: &[String]) -> Vec<bool> {
    ids.iter().map(|id| secrets::get_google_account_token(id).is_some()).collect()
}

/// The secret keys of a saved server that hold no value, per kind. The editor marks only the other
/// keys as stored, so a key saved blank (a catalog stub, pasted setup text) still asks for its value.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct BlankSecretKeys {
    pub env: Vec<String>,
    pub headers: Vec<String>,
}

/// `None` while the secret store is not in memory (or unreadable): answered without a Keychain read,
/// so opening a server never prompts, and the editor then shows every key as stored, as before.
#[tauri::command]
pub async fn mcp_blank_secret_keys(
    db: tauri::State<'_, crate::db::Db>,
    id: String,
) -> Result<Option<BlankSecretKeys>, String> {
    let server = crate::trash_kinds::mcp_server::live_server(db.inner(), &id).await?;
    // The cache lock is held while another thread reads the Keychain, which can wait on a prompt.
    let cached = tokio::task::spawn_blocking(move || secrets::cached_mcp_secrets(&id)).await.map_err(|e| {
        tracing::warn!(event = "mcp_blank_keys_task_failed", error = %e);
        "MCP server secrets could not be read".to_string()
    })?;
    Ok(cached.map(|s| BlankSecretKeys {
        env: blank_keys(&server.env_keys, &s.env),
        headers: blank_keys(&server.header_keys, &s.headers),
    }))
}

/// `keys` whose stored value is empty or missing, in order.
fn blank_keys(keys: &[String], stored: &HashMap<String, String>) -> Vec<String> {
    keys.iter().filter(|k| stored.get(*k).is_none_or(|v| v.is_empty())).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::mcp::{resolve_run_mcp_servers, McpLaunch, SELECT_COLS};
    use crate::db::Db;
    use std::collections::HashMap;

    /// Stdio servers `a`, `b`, `c` (ids fresh per test: the secret store is shared by the test
    /// binary), all on.
    async fn servers() -> (Db, [String; 3]) {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let ids = [(); 3].map(|_| uuid::Uuid::new_v4().to_string());
        for (id, name) in ids.iter().zip(["a", "b", "c"]) {
            sqlx::query("INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES (?, ?, 'stdio', 'my-server', 1, 'c')")
                .bind(id)
                .bind(name)
                .execute(&db)
                .await
                .unwrap();
        }
        (db, ids)
    }

    async fn rows(db: &Db) -> Vec<SqliteRow> {
        sqlx::query(&format!("SELECT {SELECT_COLS} FROM mcp_servers ORDER BY name")).fetch_all(db).await.unwrap()
    }

    /// A sync fn, so no Keychain call sits in an async body of this file.
    fn store_env(id: &str) {
        let env = HashMap::from([("API_KEY".to_string(), "test-value".to_string())]);
        secrets::set_mcp_secrets(id, &env, &HashMap::new()).unwrap();
    }

    fn forget(id: &str) {
        secrets::delete_mcp_secrets(id).unwrap();
    }

    #[test]
    fn a_key_saved_empty_or_never_saved_is_blank_and_a_filled_one_is_not() {
        let stored = HashMap::from([("FILLED".to_string(), "test-value".to_string()), ("EMPTY".to_string(), String::new())]);
        let keys = ["EMPTY", "FILLED", "MISSING"].map(String::from);
        assert_eq!(blank_keys(&keys, &stored), ["EMPTY", "MISSING"]);
    }

    /// Writing loads the store, so the cache answers for this server; another server reads as empty.
    #[test]
    fn the_cache_answers_once_the_store_is_loaded() {
        let (id, other) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        store_env(&id);
        let (mine, theirs) = (secrets::cached_mcp_secrets(&id), secrets::cached_mcp_secrets(&other));
        forget(&id);
        assert_eq!(mine.expect("store loaded").env["API_KEY"], "test-value");
        assert!(theirs.expect("store loaded").env.is_empty());
    }

    /// `with_builtin_google` pairs these flags with its rows by position.
    #[test]
    fn google_token_flags_follow_the_ids_in_order() {
        // No Google client here: the store is shared, and the broker sweep keeps its own in it.
        let ids: Vec<String> = (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect();
        secrets::set_google_account_token(&ids[1], "test-value").unwrap();
        let flags = token_flags(&ids);
        secrets::delete_google_account_token(&ids[1]).unwrap();
        assert_eq!(flags, [false, true, false]);
    }

    #[tokio::test]
    async fn selected_keeps_row_order_and_the_run_set() {
        let (db, [a, b, c]) = servers().await;
        store_env(&c);
        let wanted: HashSet<String> = [c.clone(), a.clone()].into();
        let picked = selected(&rows(&db).await, &wanted).await;
        forget(&c);
        let got: Vec<(&str, bool)> = picked.iter().map(|(s, secret)| (s.id.as_str(), secret.env.is_empty())).collect();
        assert_eq!(got, [(a.as_str(), true), (c.as_str(), false)], "b ({b}) is not in the run");
        assert_eq!(picked[1].1.env["API_KEY"], "test-value");
    }

    #[tokio::test]
    async fn a_run_gets_its_server_through_the_launcher_when_it_has_secret_env() {
        let (db, [a, b, _]) = servers().await;
        store_env(&b);
        let launch = McpLaunch {
            node_bin: "/opt/node".into(),
            launcher: "/l.mjs".into(),
            broker_sock: "/tmp/b.sock".into(),
            project_id: "p1".into(),
            run_id: "r1".into(),
            proxy_url: None,
        };
        let wanted: HashSet<String> = [a.clone(), b.clone()].into();
        let (map, _) = resolve_run_mcp_servers(&db, &wanted, "claude", &launch, None).await;
        let (codex, _) = resolve_run_mcp_servers(&db, &wanted, "codex", &launch, None).await;
        forget(&b);
        assert_eq!(map["a"]["command"], "my-server", "{map}");
        assert_eq!(map["b"]["command"], "/opt/node", "{map}");
        assert_eq!(map["b"]["args"], serde_json::json!(["/l.mjs", "env", b]), "{map}");
        // A user's server gets the broker secret by name, never the run's ssh env.
        assert_eq!(codex["b"]["env_vars"], serde_json::json!(["PUPPETEER_BROKER_AUTH"]), "{codex}");
    }
}
