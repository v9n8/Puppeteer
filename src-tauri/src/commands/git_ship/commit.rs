//! The dialog's commit: stage exactly the checked files, then a plain
//! `git commit -F <file>`. No `--no-verify`, no `--no-gpg-sign`, no `-c`
//! override: the user's hooks and signing apply. A refused commit (a hook,
//! signing, nothing to commit) returns git's output and leaves the index as
//! staged, so the dialog can retry.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::ai_trace::TraceHit;
use crate::gitx::write::{literal_pathspecs, run_write, PATHS_PER_CALL};
use crate::gitx::{self, ChangedFile};

/// Inherited prompt programs a write git must not use (AC: no prompt can hang).
pub const ASKPASS_VARS: [&str; 2] = ["GIT_ASKPASS", "SSH_ASKPASS"];

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommitResult {
    Committed { sha: String, short: String },
    /// git refused (a hook, signing, nothing to commit): its output.
    HookFailed { output: String },
    /// The message carries AI-trace lines: nothing was staged or committed.
    AiTrace { hits: Vec<TraceHit> },
}

/// `git add -A -- <specs>`: stages changes, new files and deletions.
pub fn stage_args(specs: &[String]) -> Vec<String> {
    let mut v: Vec<String> = ["add", "-A", "--"].iter().map(|s| s.to_string()).collect();
    v.extend(specs.iter().cloned());
    v
}

/// Unstage `specs`: back to `HEAD`, or out of the index before the first commit.
pub fn unstage_args(specs: &[String], has_head: bool) -> Vec<String> {
    let base: &[&str] = if has_head { &["reset", "-q", "HEAD", "--"] } else { &["rm", "--cached", "-q", "--ignore-unmatch", "--"] };
    let mut v: Vec<String> = base.iter().map(|s| s.to_string()).collect();
    v.extend(specs.iter().cloned());
    v
}

/// `git commit -F <file>`: the index as staged, the message from the file.
pub fn commit_args(msg_file: &Path) -> Vec<OsString> {
    vec!["commit".into(), "-F".into(), msg_file.as_os_str().to_os_string()]
}

/// The paths a commit of `checked` stages: a checked rename brings its old
/// path along. A path not in `files` (gone since the list was shown, or never
/// listed) is dropped, so the window cannot name any other path.
pub fn checked_paths(files: &[ChangedFile], checked: &[String]) -> BTreeSet<String> {
    let want: BTreeSet<&str> = checked.iter().map(String::as_str).collect();
    let mut paths = BTreeSet::new();
    for f in files.iter().filter(|f| want.contains(f.path.as_str())) {
        paths.insert(f.path.clone());
        paths.extend(f.old_path.clone());
    }
    paths
}

/// The pathspecs of a draft's diff: none when every listed file is checked
/// (decided on the listed paths, not on a rename's old path), else the
/// checked ones (at most one git call's worth: enough for a draft). `None`
/// when no listed file is checked.
pub fn draft_specs(files: &[ChangedFile], checked: &[String]) -> Option<Vec<String>> {
    let paths: Vec<String> = checked_paths(files, checked).into_iter().collect();
    if paths.is_empty() {
        return None;
    }
    if files.iter().all(|f| checked.contains(&f.path)) {
        return Some(Vec::new());
    }
    Some(literal_pathspecs(&paths[..paths.len().min(PATHS_PER_CALL)]))
}

/// The commit message in a temp file, removed on drop. No `:` in the name.
pub struct ScratchFile(PathBuf);

impl ScratchFile {
    pub fn write(text: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("puppeteer-ship-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&path, text).map_err(|e| format!("Could not write the commit message file: {e}"))?;
        Ok(ScratchFile(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

/// Run a staging git; its failure is the error.
fn stage_step(top: &Path, args: Vec<String>, deadline: Instant) -> Result<(), String> {
    let out = run_write(top, args, &[], &ASKPASS_VARS, left(deadline))?;
    if out.success {
        Ok(())
    } else {
        Err(crate::runs::transcript::redact(&out.combined()))
    }
}

/// Paths in the index now (relative to `top`); `-z` keeps odd names whole.
fn index_paths(top: &Path, paths: &[String]) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    for chunk in paths.chunks(PATHS_PER_CALL) {
        let mut args = vec!["ls-files".to_string(), "-z".into(), "--cached".into(), "--".into()];
        args.extend(literal_pathspecs(chunk));
        let out = gitx::run(top, None, args)?;
        found.extend(out.split('\0').filter(|s| !s.is_empty()).map(str::to_string));
    }
    Ok(found)
}

/// Paths staged now: differing from `HEAD`, or (no commit yet) in the index.
fn staged_paths(top: &Path, has_head: bool) -> Result<BTreeSet<String>, String> {
    let args: &[&str] =
        if has_head { &["diff", "--cached", "--name-only", "-z", "--no-renames", "HEAD", "--"] } else { &["ls-files", "-z", "--cached"] };
    let out = gitx::run(top, None, args)?;
    Ok(out.split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect())
}

/// Stage exactly the checked files (and unstage every other staged path),
/// then commit with `message`. `files`: the changed files as listed now.
pub fn commit(top: &Path, files: &[ChangedFile], checked: &[String], message: &str, deadline: Instant) -> Result<CommitResult, String> {
    let include = checked_paths(files, checked);
    if include.is_empty() {
        return Err("Nothing to commit: the selected files have no changes any more.".into());
    }
    let has_head = gitx::head(top)?.is_some();
    let staged = staged_paths(top, has_head)?;
    let unstage: Vec<String> = staged.iter().filter(|p| !include.contains(*p)).cloned().collect();
    for chunk in unstage.chunks(PATHS_PER_CALL) {
        stage_step(top, unstage_args(&literal_pathspecs(chunk), has_head), deadline)?;
    }
    // A path neither on disk nor in the index is a deletion already staged.
    let include: Vec<String> = include.into_iter().collect();
    let in_index = index_paths(top, &include)?;
    let addable: Vec<String> =
        include.into_iter().filter(|p| in_index.contains(p) || std::fs::symlink_metadata(top.join(p)).is_ok()).collect();
    for chunk in addable.chunks(PATHS_PER_CALL) {
        stage_step(top, stage_args(&literal_pathspecs(chunk)), deadline)?;
    }
    let file = ScratchFile::write(message)?;
    let out = run_write(top, commit_args(file.path()), &[], &ASKPASS_VARS, left(deadline))?;
    if !out.success {
        return Ok(CommitResult::HookFailed { output: crate::runs::transcript::redact(&out.combined()) });
    }
    let sha = gitx::head(top)?.ok_or("The commit was not found after git reported success")?;
    let short = gitx::run(top, None, ["rev-parse", "--short", "HEAD"])?.trim().to_string();
    Ok(CommitResult::Committed { sha, short })
}
