//! Run data (logs, run folders) and what a run's processes need to reach it.

use super::run_env::RunCtx;
use super::DataRoot;
use std::ffi::OsString;
use std::path::PathBuf;

impl DataRoot {
    /// The sidecar's env for run data. Filled by the run-data task.
    pub(crate) fn runs_sidecar_env(&self, _ctx: &RunCtx) -> Vec<(&'static str, OsString)> {
        Vec::new()
    }

    /// Run-data folders the SDK may read outside the cwd. Filled by the run-data task.
    pub(crate) fn runs_sdk_dirs(&self, _ctx: &RunCtx) -> Vec<PathBuf> {
        Vec::new()
    }

    /// The built-in MCP server's env for run data. Filled by the run-data task.
    pub(crate) fn runs_mcp_env(&self, _project_path: &str) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}
