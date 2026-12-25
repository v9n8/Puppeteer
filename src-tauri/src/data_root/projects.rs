//! Per-project data (fetched issues, exports, dev-server logs) and what a run's processes need
//! to reach it.
//!
//! - **Legacy**: in the project itself, `<project>/.puppeteer/{tasks,exports,dev-servers}`;
//! - **Home**: `<root>/projects/<slug>/{tasks,exports,dev-servers}`, `<slug>` being the
//!   project path with every character but an ASCII letter or digit as `-` ([`project_slug`]).
//!
//! The project's `.puppeteer/dev-servers.json` stays in the repo in both layouts: the user
//! writes it there.

use super::run_env::RunCtx;
use super::{get, DataRoot, Layout, PROJECTS_DIR};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// The built-in MCP server's dev-server log folder (`sidecar-mcp/lib/dev-servers.mjs`). Set in
/// Home only: without it the server keeps the project's own `.puppeteer/dev-servers`.
pub const DEV_SERVER_LOG_DIR_ENV: &str = "PUPPETEER_DEV_SERVER_LOG_DIR";

/// The project's own data folder in Legacy.
const LEGACY_DIR: &str = ".puppeteer";
const TASKS_DIR: &str = "tasks";
const EXPORTS_DIR: &str = "exports";
const DEV_SERVERS_DIR: &str = "dev-servers";

/// The folder name of `project` under `<root>/projects`: every character that is not an ASCII
/// letter or digit becomes `-`. Two paths that differ only there share a folder. This is the
/// app's own name and stays as it is for every path: Claude's folder counts UTF-16 units and cuts
/// long names (`commands::claude_project_dir`), and following it would rename existing Home data.
pub fn project_slug(project: &str) -> String {
    project.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// [`DataRoot::dev_server_log_base`] of the current root.
pub fn dev_server_log_base(project: &Path) -> PathBuf {
    get().dev_server_log_base(project)
}

impl DataRoot {
    /// Where `project`'s data lives: Legacy `project/.puppeteer`, Home `<root>/projects/<slug>`.
    /// Home slugs the path with a trailing separator and `.` parts folded away, so `/a/b/` and
    /// `/a/b` (a path stored as typed, or normalized by the dev-server screen) share a folder.
    pub fn project_data_dir(&self, project: impl AsRef<Path>) -> PathBuf {
        let project = project.as_ref();
        match self.layout {
            Layout::Legacy => project.join(LEGACY_DIR),
            Layout::Home => {
                let folded: PathBuf = project.components().collect();
                self.root.join(PROJECTS_DIR).join(project_slug(&folded.to_string_lossy()))
            }
        }
    }

    /// Fetched issue / PR / MR markdown of `project`.
    pub fn tasks_dir(&self, project: impl AsRef<Path>) -> PathBuf {
        self.project_data_dir(project).join(TASKS_DIR)
    }

    /// The issue file of an analyze run whose input path was never stored (the layout before
    /// task files were grouped per repo).
    pub fn issue_fallback_file(&self, project: impl AsRef<Path>, number: i64) -> PathBuf {
        self.tasks_dir(project).join(format!("issue-{number}")).join("issue.md")
    }

    /// Exported transcripts of `project`'s runs.
    pub fn exports_dir(&self, project: impl AsRef<Path>) -> PathBuf {
        self.project_data_dir(project).join(EXPORTS_DIR)
    }

    /// The logs of `project`'s dev servers, `<name>.log` each.
    pub fn dev_server_log_dir(&self, project: impl AsRef<Path>) -> PathBuf {
        self.project_data_dir(project).join(DEV_SERVERS_DIR)
    }

    /// Where the dev-server symlink guard starts: no link may sit between it and a log. Legacy:
    /// the project (so a linked `.puppeteer` counts); Home: the project's data folder.
    pub fn dev_server_log_base(&self, project: impl AsRef<Path>) -> PathBuf {
        match self.layout {
            Layout::Legacy => project.as_ref().to_path_buf(),
            Layout::Home => self.project_data_dir(project),
        }
    }

    /// The task folders the orphan scan walks. Legacy: each project's. Home: every project
    /// folder's under the root, also those of projects removed since.
    pub fn tasks_dirs_to_scan(&self, project_paths: &[String]) -> Vec<PathBuf> {
        if self.layout == Layout::Legacy {
            return project_paths.iter().map(|p| self.tasks_dir(p)).collect();
        }
        let projects = self.root.join(PROJECTS_DIR);
        let entries = match std::fs::read_dir(&projects) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                tracing::warn!(event = "project_dirs_unreadable", path = %projects.display(), %error);
                return Vec::new();
            }
        };
        // A linked folder is not the app's: the scan never follows links, neither a linked
        // project folder nor a linked `tasks` in it (the walk would follow a linked root).
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path().join(TASKS_DIR))
            .filter(|tasks| std::fs::symlink_metadata(tasks).is_ok_and(|m| m.is_dir()))
            .collect();
        dirs.sort();
        dirs
    }

    /// The sidecar's env for per-project data: none is needed.
    pub(crate) fn projects_sidecar_env(&self, _ctx: &RunCtx) -> Vec<(&'static str, OsString)> {
        Vec::new()
    }

    /// Per-project folders the SDK may read outside the cwd. Home: the folder of the run's
    /// input file (an analyze / review run's issue or PR markdown) when it is a task folder
    /// under the root, so the run reads its input without a prompt. Never wider: not the
    /// project's folder, not the root.
    pub(crate) fn projects_sdk_dirs(&self, ctx: &RunCtx) -> Vec<PathBuf> {
        if self.layout != Layout::Home {
            return Vec::new();
        }
        let Some(input) = ctx.input_path.map(Path::new) else { return Vec::new() };
        let Ok(rel) = input.strip_prefix(self.root.join(PROJECTS_DIR)) else { return Vec::new() };
        let parts: Vec<Component> = rel.components().collect();
        // `<slug>/tasks/<folder…>/<file>`, plain names only (no `..` back out).
        let in_task_folder = parts.len() >= 4
            && parts.iter().all(|c| matches!(c, Component::Normal(_)))
            && parts[1].as_os_str() == TASKS_DIR;
        match input.parent() {
            Some(folder) if in_task_folder => vec![folder.to_path_buf()],
            _ => Vec::new(),
        }
    }

    /// The built-in MCP server's env for per-project data: Home names the dev-server log folder
    /// of `project_path`; Legacy sets nothing.
    pub(crate) fn projects_mcp_env(&self, project_path: &str) -> Vec<(&'static str, String)> {
        match self.layout {
            Layout::Legacy => Vec::new(),
            Layout::Home => {
                vec![(DEV_SERVER_LOG_DIR_ENV, self.dev_server_log_dir(project_path).to_string_lossy().into_owned())]
            }
        }
    }
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
