//! The stored secrets of the MCP servers a run starts with, read on the blocking pool: a Keychain
//! read can wait behind a macOS prompt, and on an async worker it would stall every task queued
//! there at each run start.

use super::mcp::{row_to_server, McpServer};
use crate::secrets::{self, McpSecrets};
use sqlx::sqlite::SqliteRow;
use std::collections::HashSet;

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
        forget(&b);
        assert_eq!(map["a"]["command"], "my-server", "{map}");
        assert_eq!(map["b"]["command"], "/opt/node", "{map}");
        assert_eq!(map["b"]["args"], serde_json::json!(["/l.mjs", "env", b]), "{map}");
    }
}
