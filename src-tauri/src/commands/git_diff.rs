//! Git sources of the Changed files tab: what is not committed yet, what the
//! current branch brings in over a base branch, and what one commit changed.
//!
//! The commands take only the run: its git folder is resolved here from the
//! database (worker worktree, then the session's own folder, then the project
//! folder), so the window cannot point git at another folder. Read-only, see
//! [`crate::gitx`]. Not exposed to the remote controller: a desktop view, and
//! the patches are large and hold source code.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::Db;
use crate::gitx::{self, Commit, DiffOpts};

/// A git call slower than this (a huge repository, a network file system) is
/// reported instead of leaving the tab loading forever.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Slack for the kill at [`GIT_TIMEOUT`] to land before the outer timeout gives up.
const BACKSTOP: Duration = Duration::from_secs(5);
const LOG_DEFAULT: u32 = 50;
const LOG_MAX: u32 = 200;

/// The worker's worktree when it still exists, else the session's own folder
/// when it exists, else the project folder.
fn pick_dir(
    project: &str,
    worktree: Option<&str>,
    session_cwd: Option<&str>,
    is_dir: impl Fn(&Path) -> bool,
) -> PathBuf {
    [worktree, session_cwd]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .find(|p| is_dir(p.as_path()))
        .unwrap_or_else(|| PathBuf::from(project))
}

pub(crate) async fn git_dir(db: &Db, run_id: &str) -> Result<PathBuf, String> {
    let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT p.path, r.worktree_path, r.session_cwd FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let (project, worktree, session_cwd) = row.ok_or_else(|| "Session not found".to_string())?;
    Ok(pick_dir(&project, worktree.as_deref(), session_cwd.as_deref(), Path::is_dir))
}

/// Run blocking git off the async runtime. Every git call in `f` is killed
/// once [`GIT_TIMEOUT`] passes, so "Try again" never stacks a second job on a
/// stuck one; the outer timeout only backs that up.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    blocking_for(GIT_TIMEOUT, f).await
}

/// [`blocking`] with its own `timeout` (a commit with hooks, a push).
pub(crate) async fn blocking_for<T, F>(timeout: Duration, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let timed_out = || format!("git did not answer within {} s", timeout.as_secs());
    let deadline = Instant::now() + timeout;
    let job = tokio::task::spawn_blocking(move || gitx::with_deadline(deadline, f));
    match tokio::time::timeout(timeout + BACKSTOP, job).await {
        Ok(Ok(Err(e))) if e == gitx::TIMED_OUT => Err(timed_out()),
        Ok(joined) => joined.map_err(|e| e.to_string())?,
        Err(_) => Err(timed_out()),
    }
}

#[derive(Serialize, Debug)]
pub struct GitInfo {
    top: String,
    /// `false` in a repository with no commit yet: only Uncommitted applies.
    has_head: bool,
    current_branch: Option<String>,
    default_base: Option<String>,
    branches: Vec<String>,
}

fn info(dir: &Path) -> Result<Option<GitInfo>, String> {
    let Some(top) = gitx::repo_top(dir)? else { return Ok(None) };
    Ok(Some(GitInfo {
        top: top.to_string_lossy().into_owned(),
        has_head: gitx::head(dir)?.is_some(),
        current_branch: gitx::current_branch(dir)?,
        default_base: gitx::default_base(dir)?,
        branches: gitx::branches(dir)?,
    }))
}

/// The run's repository, or `None` when its folder is not in a git work tree
/// (or git is not installed): the tab then offers no git source.
#[tauri::command]
pub async fn project_git_info(db: State<'_, Db>, run_id: String) -> Result<Option<GitInfo>, String> {
    let dir = git_dir(db.inner(), &run_id).await?;
    blocking(move || info(&dir)).await
}

/// The most recent commits of the run's `HEAD` (default 50, at most 200).
#[tauri::command]
pub async fn project_git_log(db: State<'_, Db>, run_id: String, limit: Option<u32>) -> Result<Vec<Commit>, String> {
    let dir = git_dir(db.inner(), &run_id).await?;
    let limit = limit.unwrap_or(LOG_DEFAULT).clamp(1, LOG_MAX) as usize;
    blocking(move || gitx::log(&dir, limit)).await
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GitDiffSource {
    /// Work tree and index (untracked files included) against `HEAD`.
    Uncommitted,
    /// The current state (commits and uncommitted) against the merge-base
    /// with `base`; `None` = the default base.
    Branch { base: Option<String> },
    /// One commit against its first parent.
    Commit { sha: String },
}

#[derive(Serialize, Debug)]
pub struct GitDiff {
    #[serde(flatten)]
    diff: gitx::Diff,
    /// The commit (or empty tree) the diff starts from.
    base: Option<String>,
}

const RENAMES: DiffOpts = DiffOpts { renames: true };

/// Uncommitted changes staged into a scratch index, against `base`.
fn work_tree_diff(dir: &Path, base: String) -> Result<GitDiff, String> {
    let index = gitx::ScratchIndex::new(dir)?;
    index.stage_all(dir)?;
    let diff = gitx::diff(dir, Some(index.path()), &["--cached", base.as_str()], RENAMES)?;
    Ok(GitDiff { diff, base: Some(base) })
}

fn diff_source(dir: &Path, source: GitDiffSource) -> Result<GitDiff, String> {
    match source {
        GitDiffSource::Uncommitted => {
            let base = match gitx::head(dir)? {
                Some(head) => head,
                None => gitx::empty_tree(dir)?,
            };
            work_tree_diff(dir, base)
        }
        GitDiffSource::Branch { base } => {
            let name = match base.filter(|b| !b.is_empty()) {
                Some(name) => name,
                None => gitx::default_base(dir)?.ok_or_else(|| "No base branch: choose one".to_string())?,
            };
            let base_sha = gitx::resolve_commit(dir, &name)?;
            let head = gitx::head(dir)?.ok_or_else(|| "This repository has no commit yet".to_string())?;
            let merge_base = gitx::run(dir, None, ["merge-base", base_sha.as_str(), head.as_str()])
                .map_err(|e| format!("No commit in common with {name}: {e}"))?;
            work_tree_diff(dir, merge_base.trim().to_string())
        }
        GitDiffSource::Commit { sha } => {
            let sha = gitx::resolve_commit(dir, &sha)?;
            let parent = match gitx::resolve_commit(dir, &format!("{sha}^1")) {
                Ok(parent) => parent,
                Err(e) if e == gitx::TIMED_OUT => return Err(e),
                // No first parent: a root commit.
                Err(_) => gitx::empty_tree(dir)?,
            };
            let diff = gitx::diff(dir, None, &[parent.as_str(), sha.as_str()], RENAMES)?;
            Ok(GitDiff { diff, base: Some(parent) })
        }
    }
}

/// The file list and capped patch of one git source of the run's folder.
#[tauri::command]
pub async fn project_git_diff(db: State<'_, Db>, run_id: String, source: GitDiffSource) -> Result<GitDiff, String> {
    let dir = git_dir(db.inner(), &run_id).await?;
    blocking(move || diff_source(&dir, source)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_dir_prefers_an_existing_worktree_then_the_session_folder() {
        let exists = |only: &'static str| move |p: &Path| p == Path::new(only);
        assert_eq!(pick_dir("/p", Some("/wt"), Some("/cwd"), exists("/wt")), PathBuf::from("/wt"));
        assert_eq!(pick_dir("/p", Some("/wt"), Some("/cwd"), exists("/cwd")), PathBuf::from("/cwd"));
        assert_eq!(pick_dir("/p", Some("/wt"), Some("/cwd"), exists("/none")), PathBuf::from("/p"));
        assert_eq!(pick_dir("/p", None, None, |_: &Path| true), PathBuf::from("/p"));
        assert_eq!(pick_dir("/p", Some(""), None, |_: &Path| true), PathBuf::from("/p"));
    }

    #[test]
    fn source_reads_the_window_payload() {
        let parse = |s: &str| serde_json::from_str::<GitDiffSource>(s).unwrap();
        assert_eq!(parse(r#"{"kind":"uncommitted"}"#), GitDiffSource::Uncommitted);
        assert_eq!(parse(r#"{"kind":"branch","base":null}"#), GitDiffSource::Branch { base: None });
        assert_eq!(parse(r#"{"kind":"branch","base":"main"}"#), GitDiffSource::Branch { base: Some("main".into()) });
        assert_eq!(parse(r#"{"kind":"commit","sha":"abc"}"#), GitDiffSource::Commit { sha: "abc".into() });
    }

    #[test]
    fn a_bad_base_or_commit_is_an_error() {
        let dir = std::env::temp_dir();
        let bad_base = diff_source(&dir, GitDiffSource::Branch { base: Some("--upload-pack=x".into()) });
        assert!(bad_base.is_err());
        let bad_commit = diff_source(&dir, GitDiffSource::Commit { sha: "-p".into() });
        assert!(bad_commit.is_err());
    }
}
