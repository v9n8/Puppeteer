//! Run data (logs, run folders) and what a run's processes need to reach it.
//!
//! - **Legacy**: each project keeps its runs in `<project>/.puppeteer/runs/`: `<id>.log`, the
//!   run folder `<id>/` (`images/`, `mcp-results/`) and a handoff's `<new id>.context.md`.
//! - **Home**: every run is in `<root>/runs/`: `<id>.log` and `<id>/`, with a handoff's file
//!   inside the new run's folder (`<id>/context.md`), so that folder is all its agent needs.
//!
//! Callers always pass the project (or the run's cwd); Home ignores it. Neither layout looks in
//! the other's place.

use super::run_env::RunCtx;
use super::{DataRoot, Layout, RUNS_DIR};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Absolute folder the sidecar's large-MCP-result hook writes to (`sidecar/large-result-hook.mjs`).
pub const MCP_RESULTS_ENV: &str = "PUPPETEER_MCP_RESULTS_DIR";
/// Home's runs folder, for the built-in MCP server's transcript reader
/// (`sidecar-mcp/lib/transcript.mjs`).
pub const RUNS_DIR_ENV: &str = "PUPPETEER_RUNS_DIR";
/// Legacy: the folder in a project that holds its runs folder.
const PROJECT_DATA_DIR: &str = ".puppeteer";

impl DataRoot {
    /// The folder holding the logs and run folders of `project`'s runs.
    pub fn runs_dir(&self, project: impl AsRef<Path>) -> PathBuf {
        match self.layout() {
            Layout::Legacy => project.as_ref().join(PROJECT_DATA_DIR).join(RUNS_DIR),
            Layout::Home => self.root().join(RUNS_DIR),
        }
    }

    /// A run's stream log.
    pub fn run_log(&self, project: impl AsRef<Path>, run_id: &str) -> PathBuf {
        self.runs_dir(project).join(format!("{run_id}.log"))
    }

    /// A run's own folder (`images/`, `mcp-results/`, Home's handoff file).
    pub fn run_dir(&self, project: impl AsRef<Path>, run_id: &str) -> PathBuf {
        self.runs_dir(project).join(run_id)
    }

    /// [`Self::run_dir`] as it must really be on disk: the project (Legacy) or the root (Home)
    /// canonical, the folders below it as named. `None` when that base cannot be resolved.
    pub fn real_run_dir(&self, project: impl AsRef<Path>, run_id: &str) -> Option<PathBuf> {
        Some(match self.layout() {
            Layout::Legacy => self.run_dir(project.as_ref().canonicalize().ok()?, run_id),
            Layout::Home => self.root().canonicalize().ok()?.join(RUNS_DIR).join(run_id),
        })
    }

    /// Where the large MCP results of run `run_id` in `cwd` are saved. Legacy: under the cwd (a
    /// worker's worktree), where the hook put them on its own before.
    pub fn run_mcp_results_dir(&self, cwd: impl AsRef<Path>, run_id: &str) -> PathBuf {
        self.run_dir(cwd, run_id).join("mcp-results")
    }

    /// The transcript a handoff writes for its new run `new_run_id`.
    pub fn handoff_context_file(&self, project: impl AsRef<Path>, new_run_id: &str) -> PathBuf {
        match self.layout() {
            Layout::Legacy => self.runs_dir(project).join(format!("{new_run_id}.context.md")),
            Layout::Home => self.run_dir(project, new_run_id).join("context.md"),
        }
    }

    /// The runs folders storage stats and cleanup look in: each project's (Legacy), or the
    /// root's one (Home), which also holds the runs of removed projects.
    pub fn runs_dirs_to_scan(&self, project_paths: &[String]) -> Vec<PathBuf> {
        match self.layout() {
            Layout::Legacy => project_paths.iter().map(|p| self.runs_dir(p)).collect(),
            Layout::Home => vec![self.root().join(RUNS_DIR)],
        }
    }

    /// Home's one runs folder; `None` in Legacy.
    pub fn home_runs_dir(&self) -> Option<PathBuf> {
        (self.layout() == Layout::Home).then(|| self.root().join(RUNS_DIR))
    }

    /// The storage screen's description of the run-logs row. Legacy keeps the text of the
    /// builds before.
    pub fn run_logs_description(&self) -> String {
        let logs = match self.layout() {
            Layout::Legacy => "in every project (.puppeteer/runs/*.log)".to_string(),
            Layout::Home => format!("({}/*.log)", self.storage_locations().runs),
        };
        format!(
            "Log output of runs {logs}, with the images their tools returned (<id>/images). \
             Removed together with the session when it is deleted in History."
        )
    }

    /// The sidecar's env for run data: the absolute `mcp-results` folder, in both layouts.
    pub(crate) fn runs_sidecar_env(&self, ctx: &RunCtx) -> Vec<(&'static str, OsString)> {
        vec![(MCP_RESULTS_ENV, self.run_mcp_results_dir(ctx.cwd, ctx.run_id).into_os_string())]
    }

    /// Run-data folders the SDK may read outside the cwd: in Home this run's own folder (its
    /// `mcp-results`, its handoff file), never the runs folder or the root.
    pub(crate) fn runs_sdk_dirs(&self, ctx: &RunCtx) -> Vec<PathBuf> {
        match self.layout() {
            Layout::Legacy => Vec::new(),
            Layout::Home => vec![self.run_dir(ctx.cwd, ctx.run_id)],
        }
    }

    /// Home: create this run's [`Self::runs_sdk_dirs`] before its CLI starts, which drops an
    /// extra folder that does not exist yet (the run folder otherwise appears with its first
    /// image or large result). A failure is logged; the run still starts. Legacy: nothing.
    pub(crate) fn prepare_run_dirs(&self, ctx: &RunCtx) {
        for dir in self.runs_sdk_dirs(ctx) {
            if let Err(error) = std::fs::create_dir_all(&dir) {
                tracing::warn!(event = "run_dir_create_failed", run_id = ctx.run_id, path = %dir.display(), %error);
            }
        }
    }

    /// The built-in MCP server's env for run data: Home's runs folder.
    pub(crate) fn runs_mcp_env(&self, _project_path: &str) -> Vec<(&'static str, String)> {
        self.home_runs_dir().map(|dir| (RUNS_DIR_ENV, dir.to_string_lossy().into_owned())).into_iter().collect()
    }
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
