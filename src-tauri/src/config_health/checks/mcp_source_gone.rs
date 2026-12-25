//! A managed MCP server copied from a config file (`mcp_servers.source_ref`,
//! migration 0035) whose file is gone: the copy no longer follows anything.
//! The same rule as Settings › MCP's mark (`mcp_discovery::gone`), so both
//! screens agree; claude.ai connectors have no file and are skipped there.

use async_trait::async_trait;

use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::mcp_discovery::{gone::gone_copies, state::managed_servers};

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

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let managed = managed_servers(db).await?;
    let gone = gone_copies(&managed, crate::home::home_dir().as_deref(), &|path| path.is_file());
    let out = gone
        .into_iter()
        .map(|copy| {
            let kind = managed.iter().find(|s| s.id == copy.server_id).and_then(|s| s.source_kind.clone());
            HealthIssue::new(NAME, &copy.server_id, Severity::Warn, MESSAGE, HealthEntity::new("mcp_server", &copy.server_id, copy.name))
                .param("source", copy.origin_label)
                .param("kind", kind.unwrap_or_default())
                .open("/settings/mcp")
        })
        .collect();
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
        managed(&db, "m1", "S3", &format!("{}#local", gone.to_string_lossy())).await;
        let issues = run(&McpSourceGone, &db).await;
        assert_eq!(ids(&issues), ["mcp_source_gone:m1"]);
        // HOME shown as `~` (the temp dir is under HOME on Windows).
        assert!(issues[0].params["source"].ends_with("gone.json"), "{:?}", issues[0].params);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        let dir = temp_dir("mcp-src");
        let file = dir.join("mcp.json");
        std::fs::write(&file, "{}").unwrap();
        managed(&db, "m1", "S7", &file.to_string_lossy()).await;
        managed(&db, "m2", crate::mcp_discovery::state::CLAUDEAI_KIND, "/nowhere/claude.ai").await;
        managed(&db, "m3", "S2", "").await;
        assert!(run(&McpSourceGone, &db).await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
