//! Read-only git for views that show a repository's changes (the Changed
//! files tab's git sources, and later diff comments and stage / commit).
//!
//! Every call runs with no optional locks (a status or diff never takes
//! `.git/index.lock`, so a git process the user runs at the same time is not
//! blocked and the real index is not rewritten), no prompt, no pager, stdin
//! closed and the console hidden on Windows. Changes not yet committed are
//! staged into a throwaway copy of the index ([`ScratchIndex`]), never into
//! the real one. Calls are blocking: async callers wrap them in
//! `spawn_blocking`.
//!
//! These calls run unasked, outside any permission prompt or sandbox, so a
//! repository's own config must not run a program here
//! ([`safe_config_args`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::procs::HideConsole;

/// A remote URL read into host / owner / repo, and a repository's remotes.
#[path = "gitx_remote.rs"]
pub mod remote;

/// Largest patch [`diff`] returns; its file list is always complete.
pub const MAX_PATCH_BYTES: usize = 1 << 20;

/// `git` with the read-only environment.
fn base() -> Command {
    let mut cmd = Command::new("git");
    cmd.hide_console();
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .stdin(Stdio::null());
    cmd
}

/// `git` in `dir` with the read-only environment, the repository's own
/// commands turned off ([`safe_config_args`]), and `GIT_INDEX_FILE` set to
/// `index` when given. `core.hooksPath` names no folder: writing the scratch
/// index would run the repository's `post-index-change` hook.
/// `core.quotepath=false` keeps non-ASCII paths as text.
pub fn command(dir: &Path, index: Option<&Path>) -> Result<Command, String> {
    let safe = safe_config_args(dir)?;
    let mut cmd = base();
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.arg("--no-pager")
        .args(safe)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.quotepath=false", "-C"])
        .arg(dir);
    Ok(cmd)
}

/// Lists every key of every config scope as `scope NUL key NUL` pairs, for
/// [`config_overrides`]. Not `--get-regexp`: in a UTF-8 locale its regexp
/// skips a key that is not valid UTF-8, so that filter would stay on.
pub const FILTER_QUERY: [&str; 5] = ["config", "--show-scope", "--null", "--name-only", "--list"];

/// The start of the error for a repository whose filter cannot be turned off.
pub const FILTER_REFUSED: &str = "The repository configures a git filter named";

/// The `-c` arguments that keep the repository's config from running a
/// program in `dir` (same rule as `sidecar-mcp/lib/project.mjs`).
/// `core.fsmonitor` is a command, and so is a filter driver's clean / smudge /
/// process (picked by `.gitattributes`, run by `add` and at times by
/// `status`), so each driver the repository's config defines is blanked. Only
/// the user's own (system, global, `-c`) ones stay, e.g. git-lfs. Reading the
/// config runs nothing, but can hang (an `include.path` on a FIFO), so it is
/// killed at the deadline too.
pub fn safe_config_args(dir: &Path) -> Result<Vec<String>, String> {
    let mut cmd = base();
    cmd.arg("--no-pager").arg("-C").arg(dir).args(FILTER_QUERY);
    let out = wait_capped(cmd, u64::MAX - 1)?;
    match out.status.and_then(|s| s.code()) {
        Some(0) => config_overrides(&out.stdout),
        _ => Err(out.stderr),
    }
}

/// [`safe_config_args`] from what [`FILTER_QUERY`] listed. A driver name is
/// the repository's data, and a `-c` argument is text that splits at the
/// first `=`, so a name holding one, or bytes that are not valid UTF-8 (read
/// lossily, the blanked name would not be the one that runs), could not be
/// blanked: the call is refused.
pub fn config_overrides(listed: &[u8]) -> Result<Vec<String>, String> {
    let mut names: Vec<&str> = Vec::new();
    let mut parts = listed.split(|&b| b == 0);
    while let (Some(scope), Some(key)) = (parts.next(), parts.next()) {
        if matches!(scope, b"system" | b"global" | b"command") {
            continue;
        }
        let Some(name) = filter_driver(key) else {
            continue;
        };
        match std::str::from_utf8(name) {
            Ok(name) if !name.contains('=') => {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            _ => return Err(format!("{FILTER_REFUSED} \"{}\", which cannot be turned off", name.escape_ascii())),
        }
    }
    let mut args = vec!["-c".to_string(), "core.fsmonitor=false".to_string()];
    for name in names {
        // A required filter that did not run would fail the command.
        for kv in ["clean=", "process=", "smudge=", "required=false"] {
            args.extend(["-c".to_string(), format!("filter.{name}.{kv}")]);
        }
    }
    Ok(args)
}

/// The driver name of a `filter.<driver>.clean|smudge|process` key.
fn filter_driver(key: &[u8]) -> Option<&[u8]> {
    let rest = key.strip_prefix(b"filter.")?;
    let dot = rest.iter().rposition(|&b| b == b'.')?;
    matches!(&rest[dot + 1..], b"clean" | b"smudge" | b"process").then_some(&rest[..dot])
}

thread_local! {
    /// When the git calls of the current job must stop ([`with_deadline`]).
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The error of a git call stopped by [`with_deadline`].
pub const TIMED_OUT: &str = "git did not answer in time";

/// How often a running git is checked for exit, the deadline and the cap.
const POLL: Duration = Duration::from_millis(10);

/// Run `f` with every git call it makes on this thread killed once
/// `deadline` passes (they then fail with [`TIMED_OUT`]), so a job the caller
/// gave up on does not keep hashing files in the background.
pub fn with_deadline<T>(deadline: Instant, f: impl FnOnce() -> T) -> T {
    let _restore = RestoreDeadline(DEADLINE.with(|d| d.replace(Some(deadline))));
    f()
}

/// Puts the previous deadline back even when `f` panics: the blocking pool
/// reuses the thread, and a stale deadline would kill an unrelated job.
struct RestoreDeadline(Option<Instant>);

impl Drop for RestoreDeadline {
    fn drop(&mut self) {
        let prev = self.0;
        DEADLINE.with(|d| d.set(prev));
    }
}

fn past_deadline() -> bool {
    DEADLINE.with(Cell::get).is_some_and(|d| Instant::now() >= d)
}

/// Read a child's pipe to the end (at most `cap` bytes plus one) on its own
/// thread: a child blocked on a full pipe would never exit. `over` turns true
/// once more than `cap` bytes came.
fn drain<R: Read + Send + 'static>(pipe: Option<R>, cap: u64, over: Arc<AtomicBool>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(cap.saturating_add(1)).read_to_end(&mut buf);
        }
        if buf.len() as u64 > cap {
            over.store(true, Ordering::Relaxed);
        }
        buf
    })
}

/// A git that ran to its end, or was killed at the stdout cap.
struct Finished {
    /// `None`: killed at the cap.
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    /// More than the cap came on stdout.
    capped: bool,
    stderr: String,
}

/// [`wait_capped`] for git in `dir` ([`command`]).
fn spawn_and_wait<I, S>(dir: &Path, index: Option<&Path>, args: I, cap: u64) -> Result<Finished, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = command(dir, index)?;
    cmd.args(args);
    wait_capped(cmd, cap)
}

/// Spawn `cmd` with piped output and wait for it. Killed (std `Child::kill`,
/// every OS) past the deadline, or once stdout passed `cap`.
fn wait_capped(mut cmd: Command, cap: u64) -> Result<Finished, String> {
    if past_deadline() {
        return Err(TIMED_OUT.to_string());
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git: {e}"))?;
    let over = Arc::new(AtomicBool::new(false));
    let stdout = drain(child.stdout.take(), cap, over.clone());
    let stderr = drain(child.stderr.take(), u64::MAX - 1, Arc::new(AtomicBool::new(false)));
    let waited = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(Some(status)),
            Ok(None) => {}
            Err(e) => break Err(format!("git: {e}")),
        }
        let timed_out = past_deadline();
        if timed_out || over.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break if timed_out { Err(TIMED_OUT.to_string()) } else { Ok(None) };
        }
        std::thread::sleep(POLL);
    };
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    Ok(Finished {
        status: waited?,
        stdout: out,
        capped: over.load(Ordering::Relaxed),
        stderr: String::from_utf8_lossy(&err).trim().to_string(),
    })
}

/// Run git; stdout as is (not trimmed: `-z` output ends with a NUL). The
/// error is git's trimmed stderr.
pub fn run<I, S>(dir: &Path, index: Option<&Path>, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_bytes(dir, index, args).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// [`run`] with stdout as git wrote it, for paths a lossy decoding would change.
fn run_bytes<I, S>(dir: &Path, index: Option<&Path>, args: I) -> Result<Vec<u8>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let done = spawn_and_wait(dir, index, args, u64::MAX - 1)?;
    match done.status {
        Some(status) if status.success() => Ok(done.stdout),
        _ => Err(done.stderr),
    }
}

/// [`run`] reading at most `cap` bytes of stdout: past it the child is killed,
/// so a huge diff is never held in memory. Returns the text cut back to its
/// last whole line, and whether it was cut.
pub fn run_capped<I, S>(dir: &Path, index: Option<&Path>, args: I, cap: usize) -> Result<(String, bool), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let done = spawn_and_wait(dir, index, args, cap as u64)?;
    let (mut buf, truncated) = (done.stdout, done.capped);
    if truncated {
        let cut = buf[..cap].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        buf.truncate(cut);
    } else if !done.status.is_some_and(|s| s.success()) {
        return Err(done.stderr);
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

fn first_line(out: &str) -> &str {
    out.lines().next().unwrap_or("").trim_end_matches('\r')
}

/// The work tree's top folder; `None` when `dir` is not in a git work tree
/// (or git is not installed).
pub fn repo_top(dir: &Path) -> Result<Option<PathBuf>, String> {
    Ok(run_optional(dir, ["rev-parse", "--show-toplevel"])?.map(PathBuf::from))
}

/// The full sha of `HEAD`; `None` in a repository with no commit yet.
pub fn head(dir: &Path) -> Result<Option<String>, String> {
    run_optional(dir, ["rev-parse", "--verify", "--quiet", "HEAD"])
}

/// The first line of a git whose failure only means "there is none" (not a
/// repository, no commit, no such ref, git missing): `Ok(None)`. A timeout or
/// a refused repository stays an error, so the caller reports it instead of
/// showing "none".
fn run_optional<const N: usize>(dir: &Path, args: [&str; N]) -> Result<Option<String>, String> {
    match run(dir, None, args) {
        Ok(out) => {
            let line = first_line(&out);
            Ok((!line.is_empty()).then(|| line.to_string()))
        }
        Err(e) if e == TIMED_OUT || e.starts_with(FILTER_REFUSED) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The empty tree of this repository's hash (sha1 or sha256): the base of an
/// unborn `HEAD` and of a root commit.
pub fn empty_tree(dir: &Path) -> Result<String, String> {
    let out = run(dir, None, ["hash-object", "-t", "tree", "--stdin"])?;
    Ok(first_line(&out).to_string())
}

/// The full commit sha of `rev`, a branch, tag or sha the user chose. A `rev`
/// starting with `-` is refused so it can never be read as a git option.
pub fn resolve_commit(dir: &Path, rev: &str) -> Result<String, String> {
    if rev.is_empty() || rev.starts_with('-') {
        return Err(format!("Not a commit or branch: {rev}"));
    }
    let spec = format!("{rev}^{{commit}}");
    let out = run(dir, None, ["rev-parse", "--verify", "--quiet", spec.as_str()])
        .map_err(|e| if e == TIMED_OUT { e } else { format!("Unknown commit or branch: {rev}") })?;
    let sha = first_line(&out);
    if sha.is_empty() {
        return Err(format!("Unknown commit or branch: {rev}"));
    }
    Ok(sha.to_string())
}

/// A copy of the repository's index in the temp folder, removed on drop.
/// Staging into it shows untracked files in a diff without touching the real
/// index; the copy keeps the stat cache, so `add` only hashes changed files.
pub struct ScratchIndex {
    path: PathBuf,
}

impl ScratchIndex {
    /// A repository with no index yet (nothing staged ever) starts empty.
    pub fn new(dir: &Path) -> Result<Self, String> {
        // Relative to `dir` unless git prints it absolute; `join` keeps an absolute one.
        let out = run(dir, None, ["rev-parse", "--git-path", "index"])?;
        let real = dir.join(first_line(&out));
        let scratch =
            Self { path: std::env::temp_dir().join(format!("puppeteer-gitx-{}.index", uuid::Uuid::new_v4())) };
        if real.is_file() {
            std::fs::copy(&real, &scratch.path).map_err(|e| format!("Could not copy the git index: {e}"))?;
        }
        Ok(scratch)
    }

    /// Stage every change of the work tree (new files included, ignored ones
    /// not) into the copy. `add` runs `git status` in each checked-out
    /// submodule, under the submodule's own config and filters, which
    /// [`safe_config_args`] does not reach, and no option turns that off; so
    /// submodules are left out of it and `update-index` stages their new
    /// commit without looking inside.
    pub fn stage_all(&self, dir: &Path) -> Result<(), String> {
        let index = Some(self.path.as_path());
        let listed = run_bytes(dir, index, ["ls-files", "-z", "--stage", "--", ":(top)"])?;
        let submodules = gitlinks(&listed)?;
        if submodules.is_empty() {
            return run(dir, index, ["add", "-A"]).map(|_| ());
        }
        let skip = submodules.iter().map(|p| format!(":(exclude,literal){p}"));
        run(dir, index, ["add", "-A", "--", ":(top)"].into_iter().map(String::from).chain(skip))?;
        let update = ["update-index", "--add", "--remove", "--"].into_iter().map(String::from);
        run(dir, index, update.chain(submodules)).map(|_| ())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The submodule paths (mode `160000`) of `ls-files -z --stage`, once each.
/// A path that is not valid UTF-8 is refused: read lossily, it would leave out
/// no submodule, and `add` would look inside that one again.
fn gitlinks(listed: &[u8]) -> Result<Vec<String>, String> {
    let mut paths: Vec<String> = Vec::new();
    for entry in listed.split(|&b| b == 0) {
        let Some(rest) = entry.strip_prefix(b"160000 ") else {
            continue;
        };
        let Some(tab) = rest.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let path = &rest[tab + 1..];
        let Ok(path) = std::str::from_utf8(path) else {
            return Err(format!("The submodule path \"{}\" is not valid UTF-8, so its changes cannot be read safely", path.escape_ascii()));
        };
        if !paths.iter().any(|p| p == path) {
            paths.push(path.to_string());
        }
    }
    Ok(paths)
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // Left behind when `add` was killed at the deadline.
        let mut lock = OsString::from(self.path.as_os_str());
        lock.push(".lock");
        let _ = std::fs::remove_file(PathBuf::from(lock));
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// The path before a rename or copy.
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// `None` for a binary file.
    pub added: Option<u64>,
    pub deleted: Option<u64>,
}

#[derive(Serialize, Debug)]
pub struct Diff {
    pub files: Vec<ChangedFile>,
    pub patch: String,
    /// `patch` was cut at [`MAX_PATCH_BYTES`].
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DiffOpts {
    /// Detect renames (`-M`); off, a rename is a deletion plus an addition.
    pub renames: bool,
}

/// What `range` changes: its revision arguments, e.g. `["--cached", base]`
/// with a [`ScratchIndex`], or `[parent, sha]`. The flags make the output
/// independent of the user's diff config (prefixes, external tools, text
/// conversion, colour), so the parsers can rely on it, and keep a work tree
/// diff out of a submodule's work tree (as [`ScratchIndex::stage_all`]).
pub fn diff(dir: &Path, index: Option<&Path>, range: &[&str], opts: DiffOpts) -> Result<Diff, String> {
    let renames = if opts.renames { "-M" } else { "--no-renames" };
    let args = |extra: &[&str]| -> Vec<String> {
        let base = [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            renames,
        ];
        let mut all: Vec<String> = base.iter().map(|s| s.to_string()).collect();
        all.extend(extra.iter().map(|s| s.to_string()));
        all.extend(range.iter().map(|s| s.to_string()));
        all
    };
    let names = run(dir, index, args(&["--name-status", "-z"]))?;
    let stats = run(dir, index, args(&["--numstat", "-z"]))?;
    let (patch, truncated) = run_capped(dir, index, args(&["--patch"]), MAX_PATCH_BYTES)?;
    Ok(Diff { files: merge_stats(parse_name_status_z(&names), parse_numstat_z(&stats)), patch, truncated })
}

/// `diff --name-status -z`: `status\0path\0`, or `R100\0old\0new\0` for a
/// rename / copy. An unmerged or unknown status counts as modified.
pub fn parse_name_status_z(out: &str) -> Vec<(FileStatus, Option<String>, String)> {
    let mut fields = out.split('\0').filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(code) = fields.next() {
        let status = match code.chars().next() {
            Some('A') => FileStatus::Added,
            Some('D') => FileStatus::Deleted,
            Some('R') => FileStatus::Renamed,
            Some('C') => FileStatus::Copied,
            Some('T') => FileStatus::TypeChanged,
            _ => FileStatus::Modified,
        };
        let old = if matches!(status, FileStatus::Renamed | FileStatus::Copied) {
            let Some(old) = fields.next() else { break };
            Some(old.to_string())
        } else {
            None
        };
        let Some(path) = fields.next() else { break };
        files.push((status, old, path.to_string()));
    }
    files
}

/// `diff --numstat -z`: `added\tdeleted\tpath\0`, or `added\tdeleted\t\0old\0new\0`
/// for a rename. A binary file counts `-`, read as `None`.
pub fn parse_numstat_z(out: &str) -> Vec<(Option<u64>, Option<u64>, String)> {
    let mut fields = out.split('\0');
    let mut stats = Vec::new();
    while let Some(record) = fields.next() {
        let mut cols = record.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (cols.next(), cols.next(), cols.next()) else { continue };
        let path = if path.is_empty() {
            let (Some(_old), Some(new)) = (fields.next(), fields.next()) else { break };
            new.to_string()
        } else {
            path.to_string()
        };
        stats.push((added.parse().ok(), deleted.parse().ok(), path));
    }
    stats
}

/// The name-status list (its order) with the counts of the numstat list,
/// joined by the new path.
pub fn merge_stats(
    names: Vec<(FileStatus, Option<String>, String)>,
    stats: Vec<(Option<u64>, Option<u64>, String)>,
) -> Vec<ChangedFile> {
    let mut counts: HashMap<String, (Option<u64>, Option<u64>)> =
        stats.into_iter().map(|(added, deleted, path)| (path, (added, deleted))).collect();
    names
        .into_iter()
        .map(|(status, old_path, path)| {
            let (added, deleted) = counts.remove(&path).unwrap_or((None, None));
            ChangedFile { path, old_path, status, added, deleted }
        })
        .collect()
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub author: String,
    /// Author time, Unix seconds.
    pub time: i64,
    pub subject: String,
}

/// Unit separator between the fields of one commit in [`log`]'s format.
const FIELD: char = '\u{1f}';

/// The `limit` most recent commits of `HEAD`; none in a repository with no
/// commit yet.
pub fn log(dir: &Path, limit: usize) -> Result<Vec<Commit>, String> {
    if head(dir)?.is_none() {
        return Ok(Vec::new());
    }
    let limit = limit.to_string();
    let out = run(
        dir,
        None,
        [
            "log",
            "-n",
            limit.as_str(),
            "-z",
            "--no-color",
            "--no-show-signature",
            "--format=%H%x1f%h%x1f%an%x1f%at%x1f%s",
            "HEAD",
            "--",
        ],
    )?;
    Ok(parse_log(&out))
}

/// [`log`]'s output: one commit per NUL-separated record, fields split by
/// [`FIELD`]. A subject may hold tabs; it is the last field, kept whole.
pub fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\0')
        .filter_map(|record| {
            let mut f = record.trim_start_matches('\n').splitn(5, FIELD);
            let (sha, short, author, time, subject) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            if sha.is_empty() {
                return None;
            }
            Some(Commit {
                sha: sha.to_string(),
                short: short.to_string(),
                author: author.to_string(),
                time: time.parse().unwrap_or(0),
                subject: subject.trim_end_matches(['\r', '\n']).to_string(),
            })
        })
        .collect()
}

/// Local and remote-tracking branch names (`main`, `origin/main`), without
/// the remotes' `HEAD` pointers.
pub fn branches(dir: &Path) -> Result<Vec<String>, String> {
    let out = run(dir, None, ["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"])?;
    Ok(parse_refs(&out))
}

fn parse_refs(out: &str) -> Vec<String> {
    out.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter_map(|r| r.strip_prefix("refs/heads/").or_else(|| r.strip_prefix("refs/remotes/")))
        .filter(|name| !name.is_empty() && !name.ends_with("/HEAD"))
        .map(str::to_string)
        .collect()
}

/// The checked-out branch; `None` on a detached `HEAD`.
pub fn current_branch(dir: &Path) -> Result<Option<String>, String> {
    run_optional(dir, ["branch", "--show-current"])
}

/// The branch a feature branch is usually compared with: the remote's
/// default (`origin/HEAD`), else a local `main`, else `master`.
pub fn default_base(dir: &Path) -> Result<Option<String>, String> {
    if let Some(name) = run_optional(dir, ["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"])? {
        return Ok(Some(name));
    }
    for b in ["main", "master"] {
        let full = format!("refs/heads/{b}");
        if run_optional(dir, ["rev-parse", "--verify", "--quiet", full.as_str()])?.is_some() {
            return Ok(Some(b.to_string()));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "gitx_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "gitx_spawn_tests.rs"]
pub(crate) mod spawn_tests;
