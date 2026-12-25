//! Stdio MCP servers that cannot run on this machine, left out of a run before
//! it starts. The session still starts; each one goes on `run:mcp_skipped` with
//! its reason, so a missing tool is not silent. A server is left out when its
//! command is empty, its command is not found, or its `npx` package failed to
//! install (`mcp_packages::failed_spec`, reason `install_failed`). Only the
//! command is checked: an `npx` / `uvx` server counts when `npx` / `uvx` is found.
//!
//! The lookup is pure (OS, folders, extensions and the file probe come in), so
//! the Windows (PATHEXT, `.cmd`) and Linux rules are pinned by tests on any
//! host. [`command_present_here`] reads this process — the run's augmented PATH,
//! then the Node install folders (`bin_locations`) — and keeps each answer for
//! [`LOOKUP_TTL`] so a start does not stat every folder again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::commands::mcp::{row_to_server, McpServer, SELECT_COLS};
use crate::commands::mcp_packages;
use crate::db::Db;
use crate::runs::bin_locations::{self, Os, Tool};
use crate::runs::mcp_blocked::{McpSkip, SKIP_COMMAND_MISSING, SKIP_INSTALL_FAILED};

/// How long a lookup answer is kept.
const LOOKUP_TTL: Duration = Duration::from_secs(60);

/// Command → (when looked up, found).
static LOOKUPS: LazyLock<Mutex<HashMap<String, (Instant, bool)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether `command` can be started. A bare name is looked up as `dir/name+ext`
/// over `dirs`; an absolute path as `path+ext`. A relative path with a folder in
/// it is never judged (the engine resolves it against the run folder): `true`.
pub(crate) fn command_present(command: &str, os: Os, dirs: &[PathBuf], exts: &[String], is_exec: &dyn Fn(&Path) -> bool) -> bool {
    let command = command.trim();
    if command.is_empty() {
        return false;
    }
    let has_folder = command.contains('/') || (os == Os::Windows && command.contains('\\'));
    if has_folder {
        if !bin_locations::is_absolute_text(os, command) {
            return true;
        }
        return exts.iter().any(|ext| is_exec(Path::new(&format!("{command}{ext}"))));
    }
    dirs.iter().any(|dir| exts.iter().any(|ext| is_exec(&dir.join(format!("{command}{ext}")))))
}

/// The answer kept for `key` when younger than `ttl`, else `compute()`'s, kept.
fn cached(map: &mut HashMap<String, (Instant, bool)>, key: &str, now: Instant, ttl: Duration, compute: impl FnOnce() -> bool) -> bool {
    if let Some((at, found)) = map.get(key) {
        if now.saturating_duration_since(*at) < ttl {
            return *found;
        }
    }
    let found = compute();
    map.insert(key.to_string(), (now, found));
    found
}

/// [`command_present`] on this machine, cached for [`LOOKUP_TTL`].
pub(crate) fn command_present_here(command: &str) -> bool {
    let mut lookups = LOOKUPS.lock().unwrap_or_else(|e| e.into_inner());
    cached(&mut lookups, command.trim(), Instant::now(), LOOKUP_TTL, || {
        let mut dirs: Vec<PathBuf> = crate::runs::sidecar::augmented_path()
            .map(|path| std::env::split_paths(&path).filter(|dir| dir.is_absolute()).collect())
            .unwrap_or_default();
        dirs.extend(bin_locations::install_dirs_here(Tool::Node));
        let exts = bin_locations::path_exts_here();
        command_present(command, bin_locations::current_os(), &dirs, &exts, &crate::runs::codex_bin::is_executable)
    })
}

/// The stdio servers of `servers` that cannot run, each with its id and why.
fn preflight(
    servers: &[McpServer],
    present: &dyn Fn(&str) -> bool,
    failed: &dyn Fn(&str, &[String]) -> Option<String>,
) -> Vec<(String, McpSkip)> {
    let mut out = Vec::new();
    for server in servers.iter().filter(|s| s.transport == "stdio") {
        let command = server.command.as_deref().unwrap_or("").trim();
        let skip = if command.is_empty() {
            McpSkip::new(server.name.clone(), SKIP_COMMAND_MISSING)
        } else if !present(command) {
            McpSkip::new(server.name.clone(), SKIP_COMMAND_MISSING).detail(command)
        } else if let Some(spec) = failed(command, &server.args) {
            McpSkip::new(server.name.clone(), SKIP_INSTALL_FAILED).detail(spec)
        } else {
            continue;
        };
        out.push((server.id.clone(), skip));
    }
    out
}

/// `ids` (the run's servers) without the stdio ones that cannot run here, and
/// those left out. Never fails a start: an unreadable list keeps every id.
pub async fn runnable(db: &Db, ids: &HashSet<String>) -> (HashSet<String>, Vec<McpSkip>) {
    runnable_with(db, ids, &command_present_here, &mcp_packages::failed_spec).await
}

async fn runnable_with(
    db: &Db,
    ids: &HashSet<String>,
    present: &(dyn Fn(&str) -> bool + Sync),
    failed: &(dyn Fn(&str, &[String]) -> Option<String> + Sync),
) -> (HashSet<String>, Vec<McpSkip>) {
    let rows = sqlx::query(&format!(
        "SELECT {SELECT_COLS} FROM mcp_servers WHERE enabled = 1 AND deleted_at IS NULL AND transport = 'stdio' ORDER BY name"
    ))
    .fetch_all(db)
    .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(event = "mcp_preflight_failed", error = %e);
            return (ids.clone(), Vec::new());
        }
    };
    let servers: Vec<McpServer> = rows.iter().map(row_to_server).filter(|s| ids.contains(&s.id)).collect();
    let mut dropped = HashSet::new();
    let mut skips = Vec::new();
    for (id, skip) in preflight(&servers, present, failed) {
        // Name and reason only: the command line may carry tokens in its args.
        tracing::warn!(event = "mcp_server_skipped", server = %skip.server, reason = skip.reason);
        if skip.reason == SKIP_INSTALL_FAILED {
            if let Some(spec) = skip.detail.as_deref() {
                mcp_packages::retry_failed(spec);
            }
        }
        dropped.insert(id);
        skips.push(skip);
    }
    (ids.difference(&dropped).cloned().collect(), skips)
}

#[cfg(test)]
#[path = "mcp_preflight_tests.rs"]
mod tests;
