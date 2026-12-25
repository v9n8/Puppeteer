//! An enabled stdio MCP server whose command cannot be found: every session
//! that loads it gets a server that fails to start.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use async_trait::async_trait;

use super::db_error;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::runs::{bin_locations, codex_bin, sidecar};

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

// TODO(CG-09): use the shared stdio command lookup.
/// Whether `command` can be started: an absolute path to a file, or a bare
/// name on `path_var` (with Windows' PATHEXT extensions via `exts`). A relative
/// path with a folder in it, or `~`, depends on how it is spawned: not judged.
pub(crate) fn command_found(command: &str, path_var: &OsStr, exts: &[String]) -> bool {
    if Path::new(command).is_absolute() {
        return exts.iter().any(|ext| Path::new(&format!("{command}{ext}")).is_file());
    }
    !is_bare(command) || codex_bin::find_on_path_with(command, path_var, exts).is_some()
}

fn is_bare(command: &str) -> bool {
    !Path::new(command).is_absolute() && !command.contains(['/', '\\']) && !command.starts_with('~')
}

/// The PATH a server is spawned with (login shell's, then the app's).
async fn spawn_path() -> OsString {
    tokio::task::spawn_blocking(|| sidecar::augmented_path().or_else(|| std::env::var_os("PATH")).unwrap_or_default())
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(event = "config_health_path_probe_failed", %error);
            std::env::var_os("PATH").unwrap_or_default()
        })
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, command FROM mcp_servers \
         WHERE transport = 'stdio' AND enabled = 1 AND proposed = 0 AND deleted_at IS NULL ORDER BY name",
    )
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let exts = bin_locations::path_exts_here();
    // Probed only when a bare name needs it (the first probe runs the login shell).
    let mut path_var: Option<OsString> = None;
    let mut out = Vec::new();
    for (id, name, command) in rows {
        let command = command.unwrap_or_default().trim().to_string();
        if !command.is_empty() && is_bare(&command) && path_var.is_none() {
            path_var = Some(spawn_path().await);
        }
        let found = !command.is_empty() && command_found(&command, path_var.as_deref().unwrap_or_default(), &exts);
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
        server(&db, "m1", &tool.to_string_lossy(), 1).await;
        // Disabled: never started.
        server(&db, "m2", &dir.join("gone").to_string_lossy(), 0).await;
        assert!(run(&McpCommandMissing, &db).await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bare_names_are_looked_up_on_the_given_path() {
        let dir = temp_dir("mcp-path");
        let exts = bin_locations::path_exts_here();
        // A name with the first extension this OS tries ("" off Windows).
        let file = dir.join(format!("my-mcp{}", exts[0]));
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        set_executable(&mut perms);
        std::fs::set_permissions(&file, perms).unwrap();
        let path_var = std::env::join_paths([&dir]).unwrap();
        assert!(command_found("my-mcp", &path_var, &exts));
        assert!(!command_found("other-mcp", &path_var, &exts));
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
