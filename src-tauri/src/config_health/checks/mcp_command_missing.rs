//! An enabled stdio MCP server whose command cannot be found: every session
//! that loads it gets a server that fails to start. The lookup is the run
//! preflight's (`mcp_preflight`), so the issue matches what a run skips.

use async_trait::async_trait;

use super::db_error;
use crate::commands::mcp_preflight::command_present_here;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "mcp_command_missing";
const MESSAGE: &str = "configHealth.issue.mcp_command_missing";

pub(crate) struct McpCommandMissing;

#[async_trait]
impl Check for McpCommandMissing {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, command FROM mcp_servers \
         WHERE transport = 'stdio' AND enabled = 1 AND proposed = 0 AND deleted_at IS NULL ORDER BY name",
    )
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    // The first lookup may run the login shell for its PATH: off the async runtime.
    let rows = tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|(id, name, command)| {
                let command = command.unwrap_or_default().trim().to_string();
                let found = command_present_here(&command);
                (id, name, command, found)
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (id, name, command, found) in rows {
        if found {
            continue;
        }
        out.push(
            HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE, HealthEntity::new("mcp_server", &id, name))
                .param("command", command)
                .open("/settings/mcp"),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, run, temp_dir};

    async fn server(db: &Db, id: &str, command: &str, enabled: i64) {
        exec(
            db,
            &format!(
                "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) \
                 VALUES ('{id}', '{id}', 'stdio', '{command}', {enabled}, 'c')"
            ),
        )
        .await;
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        let gone = temp_dir("mcp").join("no-such-tool");
        server(&db, "m1", &gone.to_string_lossy(), 1).await;
        server(&db, "m2", "", 1).await;
        let issues = run(&McpCommandMissing, &db).await;
        assert_eq!(ids(&issues), ["mcp_command_missing:m1", "mcp_command_missing:m2"]);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        let dir = temp_dir("mcp");
        let tool = dir.join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        // The run preflight only counts a file it may execute.
        let mut perms = std::fs::metadata(&tool).unwrap().permissions();
        set_executable(&mut perms);
        std::fs::set_permissions(&tool, perms).unwrap();
        server(&db, "m1", &tool.to_string_lossy(), 1).await;
        // Disabled: never started.
        server(&db, "m2", &dir.join("gone").to_string_lossy(), 0).await;
        assert!(run(&McpCommandMissing, &db).await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    fn set_executable(perms: &mut std::fs::Permissions) {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
    }

    #[cfg(not(unix))]
    fn set_executable(_perms: &mut std::fs::Permissions) {}
}
