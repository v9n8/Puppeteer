//! What a run's processes learn about the data root: the sidecar's env (with the extra
//! folders the SDK may read, `additionalDirectories`) and the built-in MCP server's env.
//!
//! Each list is the run hooks' part (`runs.rs`) followed by the project hooks' part
//! (`projects.rs`). The extra-folders variable is set only when there is a folder to add, which
//! Legacy never has: its SDK options stay byte-identical.

use super::{get, DataRoot, Layout};
use crate::db::Db;
use std::ffi::OsString;
use std::path::PathBuf;

/// What the hooks know about the run being started.
// Read by the hooks in `runs.rs` / `projects.rs`, which start out empty.
#[allow(dead_code)]
pub struct RunCtx<'a> {
    /// The run's working directory (a worker's worktree, else the project).
    pub cwd: &'a str,
    pub run_id: &'a str,
    /// The run's stored input file (an analyze / review run's issue or PR markdown).
    pub input_path: Option<&'a str>,
}

/// JSON array of absolute folders the sidecar passes to the SDK as `additionalDirectories`
/// (`sidecar/run-dirs.mjs`).
pub const ADDITIONAL_DIRS_ENV: &str = "PUPPETEER_ADDITIONAL_DIRS";

impl DataRoot {
    /// The sidecar's env for this run.
    pub fn sidecar_env(&self, ctx: &RunCtx) -> Vec<(&'static str, OsString)> {
        let mut env = self.runs_sidecar_env(ctx);
        env.extend(self.projects_sidecar_env(ctx));
        let dirs: Vec<PathBuf> = self.runs_sdk_dirs(ctx).into_iter().chain(self.projects_sdk_dirs(ctx)).collect();
        if !dirs.is_empty() {
            let dirs: Vec<String> = dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
            env.push((ADDITIONAL_DIRS_ENV, serde_json::Value::from(dirs).to_string().into()));
        }
        env
    }

    /// The built-in `puppeteer` MCP server's env for a run in `project_path`.
    pub fn mcp_env(&self, project_path: &str) -> Vec<(&'static str, String)> {
        let mut env = self.runs_mcp_env(project_path);
        env.extend(self.projects_mcp_env(project_path));
        env
    }
}

/// [`DataRoot::sidecar_env`] of the current root for run `run_id` in `cwd`. Its input file is
/// read from the DB in Home only (Legacy never needs it).
pub async fn run_env(db: &Db, run_id: &str, cwd: &str) -> Vec<(&'static str, OsString)> {
    let root = get();
    let input_path = match root.layout() {
        Layout::Legacy => None,
        Layout::Home => sqlx::query_scalar::<_, Option<String>>("SELECT input_path FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(event = "run_env_input_path_failed", run_id, %error);
                None
            })
            .flatten(),
    };
    root.sidecar_env(&RunCtx { cwd, run_id, input_path: input_path.as_deref() })
}

/// Add the current root's [`DataRoot::mcp_env`] to an MCP server config's `env` object.
pub fn add_mcp_env(cfg: &mut serde_json::Value, project_path: &str) {
    let env = get().mcp_env(project_path);
    if let Some(map) = cfg.get_mut("env").and_then(|e| e.as_object_mut()) {
        map.extend(env.into_iter().map(|(k, v)| (k.to_string(), v.into())));
    }
}
