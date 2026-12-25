//! A managed MCP server copied from a config file (`mcp_servers.source_ref`,
//! migration 0035) whose file is gone: the copy no longer follows anything.
//! claude.ai connectors have no file and are skipped.

use std::path::Path;

use async_trait::async_trait;

use super::db_error;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::mcp_discovery::state::CLAUDEAI_KIND;

pub(crate) const NAME: &str = "mcp_source_gone";
const MESSAGE: &str = "configHealth.issue.mcp_source_gone";

pub(crate) struct McpSourceGone;

#[async_trait]
impl Check for McpSourceGone {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

// TODO(CG-09): use the shared MCP source state (its `Gone`).
/// The file part of a source ref: a path, or `<path>#<local key>`.
fn source_file(source_ref: &str) -> &str {
    source_ref.split('#').next().unwrap_or_default().trim()
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, source_kind, source_ref FROM mcp_servers \
         WHERE source_kind IS NOT NULL AND source_kind <> ? AND deleted_at IS NULL ORDER BY name",
    )
    .bind(CLAUDEAI_KIND)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let mut out = Vec::new();
    for (id, name, kind, source_ref) in rows {
        let file = source_file(source_ref.as_deref().unwrap_or_default());
        if file.is_empty() || Path::new(file).exists() {
            continue;
        }
        out.push(
            HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE, HealthEntity::new("mcp_server", &id, name))
                .param("source", file)
                .param("kind", kind)
                .open("/settings/mcp"),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, run, temp_dir};

    async fn managed(db: &Db, id: &str, kind: &str, source_ref: &str) {
        exec(
            db,
            &format!(
                "INSERT INTO mcp_servers (id, name, transport, url, enabled, created_at, source_kind, source_ref) \
                 VALUES ('{id}', '{id}', 'http', 'https://x', 1, 'c', '{kind}', '{source_ref}')"
            ),
        )
        .await;
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        let gone = temp_dir("mcp-src").join("gone.json");
        managed(&db, "m1", "claude", &format!("{}#local", gone.to_string_lossy())).await;
        let issues = run(&McpSourceGone, &db).await;
        assert_eq!(ids(&issues), ["mcp_source_gone:m1"]);
        assert_eq!(issues[0].params["source"], gone.to_string_lossy());
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        let dir = temp_dir("mcp-src");
        let file = dir.join("mcp.json");
        std::fs::write(&file, "{}").unwrap();
        managed(&db, "m1", "codex", &file.to_string_lossy()).await;
        managed(&db, "m2", CLAUDEAI_KIND, "/nowhere/claude.ai").await;
        managed(&db, "m3", "claude", "").await;
        assert!(run(&McpSourceGone, &db).await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
