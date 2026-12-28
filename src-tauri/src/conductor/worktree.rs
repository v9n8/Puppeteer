//! One git worktree per Conductor worker (`orchestration.conductor_worktree`).
//!
//! A worker spawned in a git project gets its own worktree on its own branch
//! and runs there, so parallel workers never edit the same files. Worktrees
//! live under `<app data>/worktrees/<worker id>`, outside the project, so the
//! project's own build, watch and search tools never see the copies. The path
//! is stored on the worker's run row (`runs.worktree_path`); start and resume
//! run the worker in it.
//!
//! Cleanup happens at the next startup ([`sweep`]): a deleted worker loses its
//! worktree, and so does a cancelled one (dismissed included) unless the
//! worktree still holds unsaved work ([`has_unsaved_work`]); that one stays for
//! a resume or for storage cleanup. A worker cut off by the app quitting (see
//! `db::reconcile_interrupted_runs`) keeps it until the user resumes or
//! dismisses it; once dismissed it goes like any cancelled worker.
//! Its branch is deleted only when merged, so committed work is never lost.
//! A cancelled worker that is resumed later gets its worktree back
//! ([`launch_dir`]). The project's setup and cleanup commands run around
//! creation and removal (`worktree_scripts`).
//!
//! The human reviews a worker's changes ([`diff`]) and merges its branch into
//! the project's current branch ([`merge`]). A merge that conflicts is aborted
//! and reported: nothing is resolved for the user.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::Serialize;

use crate::db::Db;
use crate::procs::HideConsole;

pub const FEATURE: &str = "orchestration.conductor_worktree";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Set once at startup to `<app data>/worktrees`.
pub fn set_root(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

pub fn root() -> PathBuf {
    ROOT.get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("puppeteer-worktrees"))
}

/// Runs whose worktree the startup sweep keeps: not cancelled (or cut off by the
/// app and not dismissed yet). The sweep also keeps any run's worktree that
/// holds unsaved work ([`has_unsaved_work`]). The orphan re-check after cleanup
/// (`worktree_scripts`) uses it too: change both.
pub(crate) const KEEPS_WORKTREE: &str = "(status != 'cancelled' OR interrupted_pending = 1)";

pub fn branch_for(worker_id: &str) -> String {
    format!("puppeteer/worker-{worker_id}")
}

/// `git -C dir` with the safe config ([`crate::gitx::command`]): the sweep runs it unasked.
fn git<I, S>(dir: &Path, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git_with_index(dir, None, args)
}

/// [`git`] with `GIT_INDEX_FILE` set to `index` when given.
fn git_with_index<I, S>(dir: &Path, index: Option<&Path>, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    crate::gitx::command(dir, index)?.args(args).output().map_err(|e| format!("git: {e}")).and_then(answer)
}

/// The user's own config (hooks, filters): the merge and its rescue commit write what the user keeps.
fn git_as_user(dir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git").hide_console().arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))
}

/// A git command's trimmed stdout, or its trimmed stderr when it failed.
fn answer(out: std::process::Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The repository top level and the project's folder inside it (`""` at the
/// top), or `None` when the project is not in a git work tree.
fn repo_of(project: &Path) -> Option<(PathBuf, PathBuf)> {
    let out = git(project, ["rev-parse", "--show-toplevel", "--show-prefix"]).ok()?;
    let mut lines = out.lines();
    let top = PathBuf::from(lines.next()?);
    Some((top, PathBuf::from(lines.next().unwrap_or(""))))
}

/// Give `worker_id` a new worktree of the project's repository on a new branch
/// from the current `HEAD`. `Ok(None)` when the project is not a git project,
/// or its repository has no commit yet (no `HEAD` to branch from): the worker
/// then runs in the project folder.
pub fn create(project: &Path, root: &Path, worker_id: &str) -> Result<Option<PathBuf>, String> {
    let Some((top, _)) = repo_of(project) else {
        return Ok(None);
    };
    if git(&top, ["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
        return Ok(None);
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let path = root.join(worker_id);
    let branch = branch_for(worker_id);
    let args: [&OsStr; 6] =
        ["worktree".as_ref(), "add".as_ref(), "-b".as_ref(), branch.as_ref(), path.as_ref(), "HEAD".as_ref()];
    git(&top, args).map_err(|e| format!("Could not create the worker's worktree: {e}"))?;
    Ok(Some(path))
}

/// The folder a worker with worktree `worktree` runs in: the project's folder
/// inside it. A worktree the sweep removed is added back first, on its branch
/// when that still exists.
pub fn launch_dir(project: &Path, worktree: &Path, worker_id: &str) -> Result<PathBuf, String> {
    let (top, prefix) =
        repo_of(project).ok_or_else(|| "The project is no longer a git repository".to_string())?;
    if !worktree.is_dir() {
        // A folder deleted by hand is still registered and would block `add`.
        let _ = git(&top, ["worktree", "prune"]);
        let branch = branch_for(worker_id);
        let has_branch = git(&top, ["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
        let added = if has_branch {
            let args: [&OsStr; 4] = ["worktree".as_ref(), "add".as_ref(), worktree.as_ref(), branch.as_ref()];
            git(&top, args)
        } else {
            let args: [&OsStr; 6] =
                ["worktree".as_ref(), "add".as_ref(), "-b".as_ref(), branch.as_ref(), worktree.as_ref(), "HEAD".as_ref()];
            git(&top, args)
        };
        added.map_err(|e| format!("Could not restore the worker's worktree: {e}"))?;
    }
    // `join("")` would add a trailing separator.
    Ok(if prefix.as_os_str().is_empty() { worktree.to_path_buf() } else { worktree.join(prefix) })
}

/// Give a new worker its own worktree when [`FEATURE`] is on, and record it on
/// the worker's run row. `Ok(None)`: the worker runs in the project folder.
pub async fn assign(db: &Db, root: &Path, worker_id: &str) -> Result<Option<PathBuf>, String> {
    if !crate::features::is_on(db, FEATURE).await {
        return Ok(None);
    }
    let project: String = sqlx::query_scalar(
        "SELECT p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(worker_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    let (root, id) = (root.to_path_buf(), worker_id.to_string());
    let path = tokio::task::spawn_blocking(move || create(Path::new(&project), &root, &id))
        .await
        .map_err(|e| e.to_string())??;
    if let Some(path) = &path {
        sqlx::query("UPDATE runs SET worktree_path = ? WHERE id = ?")
            .bind(path.to_string_lossy().to_string())
            .bind(worker_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// The folder a run works in: the project folder, or for a worker with a
/// worktree its [`launch_dir`].
pub async fn run_dir(project: &str, worktree: Option<String>, run_id: &str) -> Result<String, String> {
    let Some(worktree) = worktree else {
        return Ok(project.to_string());
    };
    // Not while its cleanup and removal run; re-added below, it gets setup again.
    super::worktree_scripts::wait_until_removed(Path::new(&worktree)).await;
    let rebuilt = !Path::new(&worktree).is_dir();
    let (project, id, wt) = (PathBuf::from(project), run_id.to_string(), worktree.clone());
    let dir = tokio::task::spawn_blocking(move || launch_dir(&project, Path::new(&wt), &id))
        .await
        .map_err(|e| e.to_string())??;
    if rebuilt {
        super::worktree_scripts::after_rebuild(run_id, Path::new(&worktree)).await?;
    }
    Ok(dir.to_string_lossy().into_owned())
}

/// Remove a worktree folder under `root` and delete its branch when merged.
/// Anything outside `root` is left alone.
pub(crate) fn remove(root: &Path, worktree: &Path) {
    if worktree.parent() != Some(root) {
        return;
    }
    let common = git(worktree, ["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok();
    let args: [&OsStr; 4] = ["worktree".as_ref(), "remove".as_ref(), "--force".as_ref(), worktree.as_ref()];
    if git(worktree, args).is_err() {
        // Not a worktree any more (repository moved or deleted): git cannot
        // tell us anything, the folder is still ours.
        let _ = std::fs::remove_dir_all(worktree);
    }
    if let (Some(common), Some(name)) = (common, worktree.file_name()) {
        // `-d`: a branch with commits not merged into HEAD is kept.
        let branch = branch_for(&name.to_string_lossy());
        let args: [&OsStr; 5] = ["--git-dir".as_ref(), common.as_ref(), "branch".as_ref(), "-d".as_ref(), branch.as_ref()];
        let _ = git(Path::new(&common), args);
    }
}

/// Folders a project usually git-ignores that hold the user's or an agent's
/// own files (reports, exports). `worktree remove --force` deletes ignored
/// files too, so anything there is unfinished work. Not the whole tree:
/// ignored build output (`node_modules`, `target`) would keep every worktree.
/// At any depth: a project in a subfolder of its repository runs its worker
/// in `<worktree>/<subfolder>`.
pub(crate) const KEPT_IGNORED: [&str; 2] = [":(glob)**/.puppeteer/scratch/**", ":(glob)**/.puppeteer/exports/**"];

/// Uncommitted changes in `worktree`, files in [`KEPT_IGNORED`], or a `HEAD`
/// no ref holds. A git failure answers yes: unknown work is kept.
pub(crate) fn has_unsaved_work(worktree: &Path) -> bool {
    let empty = |args: &[&str]| git(worktree, args).is_ok_and(|out| out.is_empty());
    let ignored = ["status", "--porcelain", "--ignored", "--", KEPT_IGNORED[0], KEPT_IGNORED[1]];
    !(empty(&["status", "--porcelain"]) && empty(&ignored)) || head_in_no_ref(worktree)
}

/// A detached `HEAD` with commits of its own: lost once the worktree goes (for
/// good at the next `git gc`). A git failure answers yes.
fn head_in_no_ref(worktree: &Path) -> bool {
    let refs = git(worktree, ["for-each-ref", "--count=1", "--format=%(refname)", "--contains", "HEAD"]);
    refs.map_or(true, |refs| refs.is_empty())
}

/// Startup cleanup: remove every worktree under `root` that no live worker
/// owns. Runs after `db::reconcile_interrupted_runs`, so a worker cut off by
/// the app quitting is already `cancelled`, but still `interrupted_pending`:
/// its worktree is kept until the user resumes or dismisses it. A cancelled
/// worker's worktree that holds unsaved work ([`has_unsaved_work`]) is kept
/// too; one no run points to any more goes anyway. Returns how many were
/// found; those with cleanup commands go just after, in the background.
pub async fn sweep(db: &Db, root: &Path) -> usize {
    // The connection goes back to the pool before the (slow) git work.
    let listed = match crate::db_slow::acquire_logged(db, "worktree_sweep").await {
        Ok(mut conn) => sweep_lists(&mut conn).await,
        Err(e) => Err(e),
    };
    let (kept, owned) = match listed {
        Ok(lists) => lists,
        // Without the lists every worktree would look orphaned.
        Err(_) => return 0,
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let candidates: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !kept.contains(p)).collect();
    // Off the async runtime: startup runs the sweep inside `block_on`.
    let checked = tokio::task::spawn_blocking(move || {
        candidates.into_iter().filter(|p| !(owned.contains(p) && kept_dirty(p))).collect::<Vec<_>>()
    })
    .await;
    let Ok(orphans) = checked else {
        // Keep everything rather than remove folders nobody checked.
        tracing::warn!(event = "worktree_sweep_skipped", reason = "check_failed");
        return 0;
    };
    super::worktree_scripts::remove_orphans(db, root, orphans).await
}

/// The worktree paths [`sweep`] keeps ([`KEEPS_WORKTREE`]), and those any run
/// points to.
async fn sweep_lists(conn: &mut sqlx::SqliteConnection) -> Result<(HashSet<PathBuf>, HashSet<PathBuf>), sqlx::Error> {
    const OWNED: &str = "SELECT worktree_path FROM runs WHERE worktree_path IS NOT NULL";
    let kept: Vec<String> =
        sqlx::query_scalar(&format!("{OWNED} AND {KEEPS_WORKTREE}")).fetch_all(&mut *conn).await?;
    let owned: Vec<String> = sqlx::query_scalar(OWNED).fetch_all(&mut *conn).await?;
    let set = |paths: Vec<String>| paths.into_iter().map(PathBuf::from).collect::<HashSet<_>>();
    Ok((set(kept), set(owned)))
}

/// A stopped or dismissed worker keeps the edits it never committed.
fn kept_dirty(worktree: &Path) -> bool {
    let dirty = has_unsaved_work(worktree);
    if dirty {
        tracing::info!(event = "worker_worktree_kept_dirty", path = %worktree.display());
    }
    dirty
}

/// Largest patch [`diff`] returns; its file list is always complete.
const MAX_PATCH_BYTES: usize = 1 << 20;

/// `git diff` options shared by [`diff`]: plain paths, and an output the
/// user's diff config (external tools, text conversion) cannot change.
const DIFF: [&str; 7] =
    ["-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--no-renames", "--no-textconv"];

#[derive(Debug, Serialize)]
pub struct DiffFile {
    pub path: String,
    /// `None` for a binary file.
    pub added: Option<u64>,
    pub deleted: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct WorkerDiff {
    pub branch: String,
    /// The commit the worker's branch left the project's current branch at.
    pub base: String,
    pub files: Vec<DiffFile>,
    pub patch: String,
    /// `patch` was cut at [`MAX_PATCH_BYTES`].
    pub truncated: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MergeOutcome {
    /// `commit`: the project's `HEAD` after the merge. `rescued`: what the
    /// worker had not committed was first committed on its branch.
    Merged { commit: String, rescued: bool },
    /// Nothing merged: the merge was aborted, the project is as it was and
    /// the branch keeps the work. `files`: those in conflict.
    Conflict { files: Vec<String> },
}

fn not_git() -> String {
    "The project is no longer a git repository".to_string()
}

/// A worktree the worker switched to another branch would show, and commit,
/// changes that are not on the branch being merged.
fn check_on_branch(worktree: &Path, branch: &str) -> Result<(), String> {
    match git(worktree, ["branch", "--show-current"]) {
        Ok(current) if current == branch => Ok(()),
        Ok(_) => Err(format!("The worker's worktree is no longer on its branch {branch}")),
        Err(e) => Err(format!("Could not read the worker's worktree: {e}")),
    }
}

fn numstat(out: &str) -> Vec<DiffFile> {
    out.lines()
        .filter_map(|line| {
            let mut cols = line.splitn(3, '\t');
            let (added, deleted, path) = (cols.next()?, cols.next()?, cols.next()?);
            Some(DiffFile { path: path.to_string(), added: added.parse().ok(), deleted: deleted.parse().ok() })
        })
        .collect()
}

/// What merging `worker_id` would bring into the project: the commits on its
/// branch plus what it has not committed yet (new files included, ignored
/// ones not), against the commit its branch left the project's `HEAD` at.
/// Neither the worktree nor its index changes: uncommitted files are staged
/// into a throwaway copy of the index.
pub fn diff(project: &Path, worktree: &Path, worker_id: &str) -> Result<WorkerDiff, String> {
    let (top, _) = repo_of(project).ok_or_else(not_git)?;
    let branch = branch_for(worker_id);
    let base = git(&top, ["merge-base", "HEAD", &branch])
        .map_err(|e| format!("Could not compare the worker's branch with the project: {e}"))?;
    let (stat, mut patch) = if worktree.is_dir() {
        check_on_branch(worktree, &branch)?;
        let index = std::env::temp_dir().join(format!("puppeteer-diff-{}.index", uuid::Uuid::new_v4()));
        let staged = (|| {
            // A copy keeps the stat cache, so `add` only hashes changed files.
            let real = git(worktree, ["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
            std::fs::copy(real, &index).map_err(|e| e.to_string())?;
            git_with_index(worktree, Some(&index), ["add", "-A"])?;
            let cached = |extra: &str| {
                git_with_index(worktree, Some(&index), DIFF.iter().copied().chain(["--cached", extra, base.as_str()]))
            };
            Ok::<_, String>((cached("--numstat")?, cached("--patch")?))
        })();
        let _ = std::fs::remove_file(&index);
        staged.map_err(|e| format!("Could not read the worker's changes: {e}"))?
    } else {
        // The sweep removed a cancelled worker's worktree; its commits are
        // still on the branch.
        let committed = |extra: &str| git(&top, DIFF.iter().copied().chain([extra, base.as_str(), branch.as_str()]));
        (committed("--numstat")?, committed("--patch")?)
    };
    let truncated = patch.len() > MAX_PATCH_BYTES;
    if truncated {
        let cut = patch.as_bytes()[..MAX_PATCH_BYTES].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        patch.truncate(cut);
    }
    Ok(WorkerDiff { branch, base, files: numstat(&stat), patch, truncated })
}

/// Commit what the worker left uncommitted in its worktree onto its branch,
/// so the merge brings in what [`diff`] showed. `Ok(false)`: nothing to commit.
fn commit_pending(worktree: &Path, worker_id: &str) -> Result<bool, String> {
    if git(worktree, ["status", "--porcelain"])?.is_empty() {
        return Ok(false);
    }
    // The user's config, so its clean filters (git-crypt, LFS) store the files.
    git_as_user(worktree, &["add", "-A"]).and_then(answer)?;
    // The worker's branch, not the user's own commit: a hook or a signing
    // prompt must not block it.
    let message = format!("Uncommitted work of worker {worker_id}");
    git_as_user(worktree, &["commit", "--no-verify", "--no-gpg-sign", "-q", "-m", &message]).and_then(answer)?;
    Ok(true)
}

/// Merge `worker_id`'s branch into the project's current branch, after
/// committing what the worker left uncommitted. A conflict is aborted and
/// reported ([`MergeOutcome::Conflict`]), one a hook stops is aborted with the
/// hook's output as the error; the branch and worktree stay for another try.
/// Refused while the project is not on a branch, is in the middle
/// of a merge, or has uncommitted changes to tracked files (an aborted merge
/// cannot always give those back).
pub fn merge(project: &Path, worktree: &Path, worker_id: &str) -> Result<MergeOutcome, String> {
    let (top, _) = repo_of(project).ok_or_else(not_git)?;
    let branch = branch_for(worker_id);
    if git(&top, ["symbolic-ref", "--quiet", "HEAD"]).is_err() {
        return Err("The project is not on a branch (detached HEAD): check out the branch to merge into".into());
    }
    let merging = |top: &Path| git(top, ["rev-parse", "--quiet", "--verify", "MERGE_HEAD"]).is_ok();
    if merging(&top) {
        return Err("The project is in the middle of a merge: finish or abort it first".into());
    }
    if !git(&top, ["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return Err("The project has uncommitted changes: commit or stash them first".into());
    }
    let rescued = if worktree.is_dir() {
        check_on_branch(worktree, &branch)?;
        commit_pending(worktree, worker_id)
            .map_err(|e| format!("Could not commit the worker's uncommitted changes: {e}"))?
    } else {
        false
    };

    let message = format!("Merge worker branch {branch}");
    let out = git_as_user(&top, &["merge", "--no-edit", "-m", &message, &branch])?;
    if out.status.success() {
        let commit = git(&top, ["rev-parse", "HEAD"])?;
        return Ok(MergeOutcome::Merged { commit, rescued });
    }
    if !merging(&top) {
        // Refused before it started (it would overwrite untracked files, the
        // branch is gone, …): nothing to undo.
        let said = [&out.stderr[..], &out.stdout[..]].map(String::from_utf8_lossy).join("\n");
        return Err(format!("Could not merge the worker's branch: {}", said.trim()));
    }
    let files: Vec<String> = git(&top, ["-c", "core.quotepath=false", "diff", "--name-only", "--diff-filter=U"])
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    git_as_user(&top, &["merge", "--abort"])
        .and_then(answer)
        .map_err(|e| format!("The merge conflicted and could not be aborted, finish it by hand: {e}"))?;
    if files.is_empty() {
        // Nothing in conflict: a hook (`pre-merge-commit`, `commit-msg`)
        // stopped the merge commit, and only git's output says why.
        let said = [&out.stderr[..], &out.stdout[..]].map(String::from_utf8_lossy).join("\n");
        return Err(format!("Could not merge the worker's branch: {}", said.trim()));
    }
    Ok(MergeOutcome::Conflict { files })
}

/// A worker's project folder, its worktree, and whether a turn is running.
async fn locate(db: &Db, worker_id: &str) -> Result<(PathBuf, PathBuf, bool), String> {
    crate::features::require(db, FEATURE).await?;
    let row: Option<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT p.path, r.worktree_path, r.status FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ? AND r.role = 'worker'",
    )
    .bind(worker_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let (project, worktree, status) = row.ok_or_else(|| "worker not found".to_string())?;
    let worktree =
        worktree.ok_or_else(|| "This worker has no worktree: it worked in the project folder".to_string())?;
    Ok((PathBuf::from(project), PathBuf::from(worktree), status == "running"))
}

/// [`diff`] of a worker, gated by [`FEATURE`].
pub async fn worker_diff(db: &Db, worker_id: &str) -> Result<WorkerDiff, String> {
    let (project, worktree, _) = locate(db, worker_id).await?;
    let id = worker_id.to_string();
    tokio::task::spawn_blocking(move || diff(&project, &worktree, &id)).await.map_err(|e| e.to_string())?
}

/// [`merge`] of a worker, gated by [`FEATURE`]. Refused mid-turn: the worker
/// could still be writing the files being committed.
pub async fn worker_merge(db: &Db, worker_id: &str) -> Result<MergeOutcome, String> {
    let (project, worktree, running) = locate(db, worker_id).await?;
    if running {
        return Err("The worker is still running: merge once its turn has ended".into());
    }
    let id = worker_id.to_string();
    tokio::task::spawn_blocking(move || merge(&project, &worktree, &id)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
#[path = "worktree_safety_tests.rs"]
mod safety_tests;

#[cfg(test)]
#[path = "worktree_tests.rs"]
mod tests;
