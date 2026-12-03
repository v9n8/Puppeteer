//! Per-project data (fetched issues, exports, dev-server logs) and what a run's processes need
//! to reach it.

use super::run_env::RunCtx;
use super::DataRoot;
use std::ffi::OsString;
use std::path::PathBuf;

impl DataRoot {
    /// The sidecar's env for per-project data. Filled by the per-project-data task.
    pub(crate) fn projects_sidecar_env(&self, _ctx: &RunCtx) -> Vec<(&'static str, OsString)> {
        Vec::new()
    }

    /// Per-project folders the SDK may read outside the cwd. Filled by the per-project-data task.
    pub(crate) fn projects_sdk_dirs(&self, _ctx: &RunCtx) -> Vec<PathBuf> {
        Vec::new()
    }

    /// The built-in MCP server's env for per-project data. Filled by the per-project-data task.
    pub(crate) fn projects_mcp_env(&self, _project_path: &str) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}
