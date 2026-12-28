//! What a run's processes learn about the data root: the sidecar's env (with the extra
//! folders the SDK may read, `additionalDirectories`) and the built-in MCP server's env.
//!
//! Each list is the run hooks' part (`runs.rs`) followed by the project hooks' part
//! (`projects.rs`); the run hooks add no sidecar variable of their own, only extra folders.
//! The extra-folders variable is set only when there is a folder to add, which
//! Legacy never has: its SDK options stay byte-identical.

use super::{get, DataRoot, Layout};
use crate::db::Db;
use std::ffi::OsString;
use std::path::PathBuf;

/// What the hooks know about the run being started.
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
        let mut env = self.projects_sidecar_env(ctx);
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
    let ctx = RunCtx { cwd, run_id, input_path: input_path.as_deref() };
    root.prepare_run_dirs(&ctx);
    root.sidecar_env(&ctx)
}

/// The extra folders a run's env gives the SDK (the JSON array of [`ADDITIONAL_DIRS_ENV`]).
pub fn additional_dirs(env: &[(&'static str, OsString)]) -> Vec<PathBuf> {
    let Some((_, v)) = env.iter().find(|(k, _)| *k == ADDITIONAL_DIRS_ENV) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&v.to_string_lossy()).unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

/// Add the current root's [`DataRoot::mcp_env`] to an MCP server config's `env` object.
pub fn add_mcp_env(cfg: &mut serde_json::Value, project_path: &str) {
    let env = get().mcp_env(project_path);
    if let Some(map) = cfg.get_mut("env").and_then(|e| e.as_object_mut()) {
        map.extend(env.into_iter().map(|(k, v)| (k.to_string(), v.into())));
    }
}

#[cfg(test)]
mod tests {
    use super::{additional_dirs, ADDITIONAL_DIRS_ENV};
    use std::path::PathBuf;

    #[test]
    fn additional_dirs_reads_the_json_array() {
        let env = [("OTHER", "x".into()), (ADDITIONAL_DIRS_ENV, r#"["/a/b","/c"]"#.into())];
        assert_eq!(additional_dirs(&env), vec![PathBuf::from("/a/b"), PathBuf::from("/c")]);
        assert!(additional_dirs(&[("OTHER", "x".into())]).is_empty());
        assert!(additional_dirs(&[(ADDITIONAL_DIRS_ENV, "not json".into())]).is_empty());
    }

    /// The sidecar spawn needs an AppHandle, so the source is checked: `wire_broker` removes
    /// the extra-folders variable before it adds this run's, so a value inherited from the
    /// app's own environment (Legacy sets none) never reaches a sidecar. The Codex sidecar
    /// turns these folders into writable roots.
    #[test]
    fn wire_broker_drops_an_inherited_value_first() {
        let src = include_str!("../commands/runs/start_wiring.rs").replace("\r\n", "\n");
        let body = &src[src.find("async fn wire_broker(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let removed = body.find("cmd.env_remove(crate::data_root::run_env::ADDITIONAL_DIRS_ENV);").expect("removed");
        let added = body.find("crate::data_root::run_env::run_env(db, run_id, project_path)").expect("added");
        assert!(removed < added);
        assert_eq!(ADDITIONAL_DIRS_ENV, "PUPPETEER_ADDITIONAL_DIRS");
    }
}
