//! Setup and cleanup commands for Conductor workers' worktrees, per project.
//!
//! The user saves the commands in the project's "Worktree scripts" section;
//! they live in the app DB (`project_worktree_scripts`) and nowhere else. No
//! file of the repository or the worktree is ever read to decide what runs, so
//! a cloned repo cannot make the app start anything.
//!
//! * Setup runs after a worker's worktree is created (`session_spawn`) or
//!   added back ([`super::worktree::run_dir`]), before the worker starts. A
//!   failure (not ignored) stops the rest and the worker does not start.
//! * Cleanup runs before every removal ([`remove_with_cleanup`],
//!   [`remove_orphans`]). It never blocks the removal: failures are logged.
//!
//! Without a shell, a command is argv (program + args). Shell mode is opted
//! into per command and the UI shows the exact line. Saving validates on this
//! side ([`validate`]): the UI only pre-checks. Running is in
//! `worktree_script_run`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::worktree_script_run::{self as script_run, PhaseCtx, RunState};
use crate::db::Db;
use crate::procs::HideConsole;

/// Commands per phase a project may keep.
pub const MAX_PER_PHASE: usize = 20;
/// Longest timeout: the conductor's MCP tool call, which waits for setup, gives up at 900 s
/// (`runs::sidecar` `MCP_TOOL_TIMEOUT`).
pub const MAX_TIMEOUT_S: u32 = 900;
const MAX_PROGRAM: usize = 260;
const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 1024;
const MAX_LINE: usize = 4096;
/// Characters that only mean something to a shell. Without one they would be
/// passed literally, which is never what the user meant.
const SHELL_CHARS: [char; 9] = ['|', '&', ';', '<', '>', '`', '$', '\'', '"'];
/// Script logs older than this are deleted at startup.
const LOG_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Setup,
    Cleanup,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Setup => "setup",
            Phase::Cleanup => "cleanup",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "setup" => Some(Phase::Setup),
            "cleanup" => Some(Phase::Cleanup),
            _ => None,
        }
    }

    /// A new command's timeout: setup installs dependencies, cleanup only deletes.
    pub fn default_timeout_s(self) -> u32 {
        match self {
            Phase::Setup => 600,
            Phase::Cleanup => 120,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Phase::Setup => "Setup",
            Phase::Cleanup => "Cleanup",
        }
    }
}

/// One saved command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Script {
    pub id: String,
    pub position: i64,
    /// One argv token, or with `use_shell` the whole command line.
    pub program: String,
    pub args: Vec<String>,
    pub use_shell: bool,
    pub timeout_s: u32,
    pub ignore_error: bool,
}

/// A command as the UI (or a backup) sends it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScriptInput {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub use_shell: bool,
    /// `None`: the phase's default ([`Phase::default_timeout_s`]).
    #[serde(default)]
    pub timeout_s: Option<u32>,
    #[serde(default)]
    pub ignore_error: bool,
}

fn err(e: sqlx::Error) -> String {
    e.to_string()
}

/// How a character the shell would read is named in an error.
fn describe(c: char) -> String {
    match c {
        '\n' | '\r' => "A line break".to_string(),
        c if c.is_control() => "A control character".to_string(),
        c => format!("“{c}”"),
    }
}

fn shell_char(s: &str) -> Option<char> {
    s.chars().find(|c| SHELL_CHARS.contains(c) || c.is_control())
}

/// Check one command and fill in its defaults. `n` is its 1-based place, for the message.
pub(crate) fn check_one(phase: Phase, n: usize, s: &ScriptInput) -> Result<Script, String> {
    let at = |msg: String| format!("{} command {n}: {msg}", phase.label());
    let program = s.program.trim().to_string();
    if program.is_empty() {
        return Err(at("it is empty.".into()));
    }
    if s.use_shell {
        if program.chars().count() > MAX_LINE {
            return Err(at(format!("the command line is longer than {MAX_LINE} characters.")));
        }
        if program.chars().any(|c| c.is_control() && c != '\t') {
            return Err(at("the command line has a line break or a control character. Put one command per entry.".into()));
        }
        if !s.args.is_empty() {
            return Err(at("in shell mode the whole line goes in the command line; it takes no arguments.".into()));
        }
    } else {
        if program.chars().count() > MAX_PROGRAM {
            return Err(at(format!("the program is longer than {MAX_PROGRAM} characters.")));
        }
        if program.starts_with('-') {
            return Err(at("the program cannot start with “-”.".into()));
        }
        if let Some(c) = shell_char(&program) {
            return Err(at(format!("{} only works through a shell. Turn on “Run through shell”.", describe(c))));
        }
        let has_separator = program.contains('/') || program.contains('\\');
        // A path may hold spaces (`C:\Program Files\…`), but not a word that looks like an option.
        let looks_like_args = program.split_whitespace().skip(1).any(|w| w.starts_with('-'));
        if program.chars().any(char::is_whitespace) && (!has_separator || looks_like_args) {
            return Err(at(format!(
                "“{program}” is a whole command line. Put the program alone and each argument on its own line, or turn on “Run through shell”."
            )));
        }
        if s.args.len() > MAX_ARGS {
            return Err(at(format!("it has more than {MAX_ARGS} arguments.")));
        }
        for arg in &s.args {
            if arg.chars().count() > MAX_ARG {
                return Err(at(format!("an argument is longer than {MAX_ARG} characters.")));
            }
            if let Some(c) = shell_char(arg) {
                return Err(at(format!("{} only works through a shell. Turn on “Run through shell”.", describe(c))));
            }
        }
    }
    let timeout_s = s.timeout_s.unwrap_or_else(|| phase.default_timeout_s());
    if !(1..=MAX_TIMEOUT_S).contains(&timeout_s) {
        return Err(at(format!("the timeout must be between 1 and {MAX_TIMEOUT_S} seconds.")));
    }
    Ok(Script {
        id: String::new(),
        position: n as i64 - 1,
        program,
        args: if s.use_shell { Vec::new() } else { s.args.clone() },
        use_shell: s.use_shell,
        timeout_s,
        ignore_error: s.ignore_error,
    })
}

/// The gate for saving (the UI only pre-checks): every command of a phase list,
/// with its defaults filled in. The first problem is the error, naming the command.
pub(crate) fn validate(phase: Phase, scripts: &[ScriptInput]) -> Result<Vec<Script>, String> {
    if scripts.len() > MAX_PER_PHASE {
        return Err(format!("{} keeps at most {MAX_PER_PHASE} commands.", phase.label()));
    }
    scripts.iter().enumerate().map(|(i, s)| check_one(phase, i + 1, s)).collect()
}

/// A project's commands of one phase, in order.
pub(crate) async fn load(db: &Db, project_id: &str, phase: Phase) -> Result<Vec<Script>, String> {
    let rows: Vec<(String, i64, String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT id, position, program, args_json, use_shell, timeout_s, ignore_error \
         FROM project_worktree_scripts WHERE project_id = ? AND phase = ? ORDER BY position",
    )
    .bind(project_id)
    .bind(phase.as_str())
    .fetch_all(db)
    .await
    .map_err(err)?;
    rows.into_iter()
        .map(|(id, position, program, args, use_shell, timeout_s, ignore_error)| -> Result<Script, String> {
            // A row that cannot be read is an error, never a command run without its arguments.
            let args: Vec<String> =
                serde_json::from_str(&args).map_err(|e| format!("Stored command {id} cannot be read: {e}"))?;
            Ok(Script {
                id,
                position,
                program,
                args,
                use_shell: use_shell != 0,
                timeout_s: u32::try_from(timeout_s).unwrap_or_else(|_| phase.default_timeout_s()),
                ignore_error: ignore_error != 0,
            })
        })
        .collect()
}

/// Replace a project's whole list of one phase. Validates everything first and
/// writes nothing on an error. Runs nothing.
pub(crate) async fn save(db: &Db, project_id: &str, phase: Phase, scripts: &[ScriptInput]) -> Result<Vec<Script>, String> {
    let checked = validate(phase, scripts)?;
    let live: Option<i64> = sqlx::query_scalar("SELECT 1 FROM projects WHERE id = ? AND deleted_at IS NULL")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(err)?;
    if live.is_none() {
        return Err("This project no longer exists.".into());
    }
    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = db.begin().await.map_err(err)?;
    sqlx::query("DELETE FROM project_worktree_scripts WHERE project_id = ? AND phase = ?")
        .bind(project_id)
        .bind(phase.as_str())
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    let mut saved = Vec::with_capacity(checked.len());
    for script in checked {
        let id = uuid::Uuid::new_v4().to_string();
        let args = serde_json::to_string(&script.args).map_err(|e| e.to_string())?;
        sqlx::query(
            "INSERT INTO project_worktree_scripts \
             (id, project_id, phase, position, program, args_json, use_shell, timeout_s, ignore_error, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(phase.as_str())
        .bind(script.position)
        .bind(&script.program)
        .bind(&args)
        .bind(script.use_shell)
        .bind(i64::from(script.timeout_s))
        .bind(script.ignore_error)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
        saved.push(Script { id, ..script });
    }
    tx.commit().await.map_err(err)?;
    Ok(saved)
}

/// Whether any project has a cleanup command: when none does, a removal needs
/// no project lookup (which may run git).
async fn any_cleanup(db: &Db) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT EXISTS (SELECT 1 FROM project_worktree_scripts WHERE phase = 'cleanup')")
        .fetch_one(db)
        .await
        .map(|n| n != 0)
        .unwrap_or_else(|e| {
            tracing::warn!(event = "worktree_cleanup_lookup_failed", error = %e);
            false
        })
}

pub(crate) async fn has_cleanup(db: &Db, project_id: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS (SELECT 1 FROM project_worktree_scripts WHERE project_id = ? AND phase = 'cleanup')",
    )
    .bind(project_id)
    .fetch_one(db)
    .await
    .map(|n| n != 0)
    .unwrap_or_else(|e| {
        tracing::warn!(event = "worktree_cleanup_lookup_failed", project_id = %project_id, error = %e);
        false
    })
}

/// `path` with links resolved, so a temp folder seen through `/var` and
/// `/private/var` (macOS) compares equal; as given when it does not exist.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The repository top level a worktree belongs to, from git (the worktree's
/// common git dir without its `.git`).
fn repo_top_of(worktree: &Path) -> Option<PathBuf> {
    let out = std::process::Command::new("git")
        .hide_console()
        .arg("-C")
        .arg(worktree)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if common.file_name().is_some_and(|n| n == ".git") {
        common.parent().map(Path::to_path_buf)
    } else {
        // A bare repository: the common dir is the repository itself.
        Some(common)
    }
}

/// The project (id, path) a worktree belongs to: its worker's run row by
/// `worktree_path`, else by the folder name (the worker id), else the one
/// project inside the worktree's repository. `None` when unknown or ambiguous.
pub(crate) async fn project_of_worktree(db: &Db, worktree: &Path) -> Option<(String, String)> {
    let by = |column: &str| {
        format!("SELECT p.id, p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.{column} = ? LIMIT 1")
    };
    let found: Option<(String, String)> = sqlx::query_as(&by("worktree_path"))
        .bind(worktree.to_string_lossy().to_string())
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    if found.is_some() {
        return found;
    }
    if let Some(name) = worktree.file_name() {
        let found: Option<(String, String)> = sqlx::query_as(&by("id"))
            .bind(name.to_string_lossy().to_string())
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
        if found.is_some() {
            return found;
        }
    }
    let wt = worktree.to_path_buf();
    let top = tokio::task::spawn_blocking(move || repo_top_of(&wt)).await.ok().flatten()?;
    let top = canonical(&top);
    let projects: Vec<(String, String)> = sqlx::query_as("SELECT id, path FROM projects WHERE deleted_at IS NULL")
        .fetch_all(db)
        .await
        .ok()?;
    let mut inside = projects.into_iter().filter(|(_, path)| canonical(Path::new(path)).starts_with(&top));
    match (inside.next(), inside.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

// ---- Globals -----------------------------------------------------------------

/// The app's database, for [`after_rebuild`] (its caller `run_dir` has none).
/// Set once at startup.
#[cfg(not(test))]
static DB: OnceLock<Db> = OnceLock::new();

// Tests: per test thread, so a pool from another test is never used; unset → the hook does nothing.
#[cfg(test)]
thread_local! {
    static DB: std::cell::RefCell<Option<Db>> = const { std::cell::RefCell::new(None) };
}

/// Startup, before anything can start a worker: the database for the rebuild
/// hook and the app for the run events.
pub fn init(app: AppHandle, db: Db) {
    script_run::attach_app(app);
    attach_db(&db);
}

fn attach_db(db: &Db) {
    #[cfg(not(test))]
    let _ = DB.set(db.clone());
    #[cfg(test)]
    DB.with(|d| *d.borrow_mut() = Some(db.clone()));
}

fn attached() -> Option<Db> {
    #[cfg(not(test))]
    {
        DB.get().cloned()
    }
    #[cfg(test)]
    {
        DB.with(|d| d.borrow().clone())
    }
}

// ---- Hooks (also used by later worktree features) ------------------------------

/// How long setup may take inside a Conductor's `session_spawn`: the
/// conductor's MCP tool call gives up at 900 s (both engines), and the start
/// after setup needs a margin. Time spent queued behind other spawns counts.
pub(crate) const SPAWN_SETUP_BUDGET: Duration = Duration::from_secs(840);
// The 900 s is `runs::sidecar::apply_mcp_tool_timeout`; the UI hint says 14 minutes.
const _: () = assert!(SPAWN_SETUP_BUDGET.as_secs() + 60 <= 900);

/// Worktrees whose cleanup and removal are under way. A start or resume of
/// their worker waits ([`wait_until_removed`]) instead of running in a folder
/// that is being cleaned and is about to go.
static REMOVING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn removing() -> MutexGuard<'static, HashSet<PathBuf>> {
    REMOVING.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn is_removing(worktree: &Path) -> bool {
    removing().contains(worktree)
}

/// Marks a worktree as being removed until dropped.
struct RemovalMark(PathBuf);

impl Drop for RemovalMark {
    fn drop(&mut self) {
        removing().remove(&self.0);
    }
}

/// Wait while the worktree's cleanup and removal run (each command has a
/// timeout, so this ends). `run_dir` calls it before looking at the folder.
pub(crate) async fn wait_until_removed(worktree: &Path) {
    while is_removing(worktree) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Run the worker's project's Setup commands in its worktree. `Ok(())` at once
/// when the project has none, or the worktree feature is off: nothing changes
/// for it. `deadline`: when the whole setup must be over (a Conductor spawn).
pub(crate) async fn run_setup(db: &Db, worker_id: &str, worktree: &Path, deadline: Option<Instant>) -> Result<(), String> {
    let project: Option<(String, String)> =
        sqlx::query_as("SELECT p.id, p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?")
            .bind(worker_id)
            .fetch_optional(db)
            .await
            .map_err(err)?;
    let Some((project_id, project_path)) = project else {
        return Ok(());
    };
    let scripts = load(db, &project_id, Phase::Setup).await?;
    if scripts.is_empty() || !crate::features::is_on(db, super::worktree::FEATURE).await {
        return Ok(());
    }
    let outcome = script_run::run_phase(PhaseCtx {
        phase: Phase::Setup,
        worker_id: worker_id.to_string(),
        project_id,
        project_path: PathBuf::from(project_path),
        worktree: worktree.to_path_buf(),
        scripts,
        deadline,
    })
    .await;
    match outcome.state {
        RunState::Done => Ok(()),
        _ => Err(format!(
            "Worktree setup failed: {}. The worker was not started; its setup log is on the worker card.",
            outcome.summary.unwrap_or_else(|| "a setup command failed".into())
        )),
    }
}

/// `run_dir` added a removed worktree back: set it up again. On a failure the
/// half-set-up worktree is removed (with cleanup), so the next start reruns
/// setup. Nothing happens before [`init`] (unit tests).
pub(crate) async fn after_rebuild(worker_id: &str, worktree: &Path) -> Result<(), String> {
    let Some(db) = attached() else {
        return Ok(());
    };
    if let Err(e) = run_setup(&db, worker_id, worktree, None).await {
        remove_with_cleanup(&db, &super::worktree::root(), worktree, Recheck::Owner).await;
        return Err(e);
    }
    Ok(())
}

/// Run the cleanup commands of the worktree's project, if any. Never fails:
/// a problem is logged and the removal goes on. Nothing runs while the
/// worktree feature is off.
async fn run_cleanup(db: &Db, worktree: &Path) {
    if !worktree.is_dir() || !any_cleanup(db).await || !crate::features::is_on(db, super::worktree::FEATURE).await {
        return;
    }
    let Some((project_id, project_path)) = project_of_worktree(db, worktree).await else {
        tracing::warn!(event = "worktree_cleanup_skipped", reason = "project_unknown", path = %worktree.display());
        return;
    };
    let scripts = match load(db, &project_id, Phase::Cleanup).await {
        Ok(scripts) => scripts,
        Err(e) => {
            tracing::warn!(event = "worktree_cleanup_skipped", reason = "load_failed", project_id = %project_id, error = %e);
            return;
        }
    };
    if scripts.is_empty() {
        return;
    }
    let worker_id = worktree.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    script_run::run_phase(PhaseCtx {
        phase: Phase::Cleanup,
        worker_id,
        project_id,
        project_path: PathBuf::from(project_path),
        worktree: worktree.to_path_buf(),
        scripts,
        deadline: None,
    })
    .await;
}

/// Who may still own a worktree once its cleanup ran (cleanup can take
/// minutes, so the caller's check before it is stale by then).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recheck {
    /// The caller owns the worktree (its worker failed to start): remove.
    Owner,
    /// Startup sweep: keep it if a live worker owns it again.
    Orphan,
    /// Idle-worktree cleanup: keep it if its worker runs again.
    Idle,
}

/// Whether the removal may still go ahead after cleanup.
async fn still_removable(db: &Db, worktree: &Path, recheck: Recheck) -> bool {
    let owned_sql = match recheck {
        Recheck::Owner => return true,
        // The sweep's own keep rule (`worktree::KEEPS_WORKTREE`).
        Recheck::Orphan => format!(
            "SELECT COUNT(*) FROM runs WHERE worktree_path = ? AND {}",
            super::worktree::KEEPS_WORKTREE
        ),
        Recheck::Idle => {
            "SELECT COUNT(*) FROM runs WHERE worktree_path = ? AND (status = 'running' OR interrupted_pending = 1)"
                .to_string()
        }
    };
    let owners = sqlx::query_scalar::<_, i64>(&owned_sql)
        .bind(worktree.to_string_lossy().to_string())
        .fetch_one(db)
        .await;
    match owners {
        Ok(n) => n == 0,
        Err(e) => {
            // Without the answer the worktree may be someone's: keep it.
            tracing::warn!(event = "worktree_remove_skipped", reason = "owner_unknown", error = %e);
            false
        }
    }
}

/// Remove a worktree under `root` after its project's cleanup commands ran,
/// unless `recheck` finds it owned again by then. Anything outside `root` is
/// left alone, as [`super::worktree::remove`] does. A start or resume of the
/// worker waits meanwhile (see [`wait_until_removed`]). Returns whether the
/// removal went ahead (`false`: outside `root`, already being removed, or kept).
pub(crate) async fn remove_with_cleanup(db: &Db, root: &Path, worktree: &Path, recheck: Recheck) -> bool {
    if worktree.parent() != Some(root) {
        return false;
    }
    if !removing().insert(worktree.to_path_buf()) {
        // Another removal of this worktree is under way.
        return false;
    }
    let _mark = RemovalMark(worktree.to_path_buf());
    run_cleanup(db, worktree).await;
    if !still_removable(db, worktree, recheck).await {
        tracing::info!(event = "worktree_remove_skipped", reason = "owned_again", path = %worktree.display());
        return false;
    }
    let (root, worktree) = (root.to_path_buf(), worktree.to_path_buf());
    if let Err(e) = tokio::task::spawn_blocking(move || super::worktree::remove(&root, &worktree)).await {
        tracing::warn!(event = "worktree_remove_failed", error = %e);
    }
    true
}

/// Whether removing this orphan has to wait for cleanup commands.
async fn needs_cleanup(db: &Db, worktree: &Path) -> bool {
    match project_of_worktree(db, worktree).await {
        Some((project_id, _)) => has_cleanup(db, &project_id).await,
        None => false,
    }
}

/// Startup sweep's removal of `orphans` (folders under `root` no live worker
/// owns). Those without cleanup commands go now, as before; the others go in a
/// background task, so cleanups never hold up the app start. Ownership is
/// checked again before and after each cleanup. Also deletes old script logs.
/// Returns how many orphans were handed in.
pub(crate) async fn remove_orphans(db: &Db, root: &Path, orphans: Vec<PathBuf>) -> usize {
    let count = orphans.len();
    let logs = script_run::logs_root();
    let _ = tokio::task::spawn_blocking(move || prune_logs(&logs)).await;
    let with_cleanup = any_cleanup(db).await && crate::features::is_on(db, super::worktree::FEATURE).await;
    let mut later = Vec::new();
    for path in orphans {
        if with_cleanup && needs_cleanup(db, &path).await {
            later.push(path);
        } else {
            super::worktree::remove(root, &path);
        }
    }
    if !later.is_empty() {
        let (db, root) = (db.clone(), root.to_path_buf());
        tokio::spawn(async move {
            for path in later {
                if path.is_dir() && still_removable(&db, &path, Recheck::Orphan).await {
                    remove_with_cleanup(&db, &root, &path, Recheck::Orphan).await;
                }
            }
        });
    }
    count
}

/// Delete script logs not written for [`LOG_MAX_AGE`] (by each file's own
/// time), then the worker folders left empty. Best effort: what cannot be read
/// or removed is tried again next start.
fn prune_logs(logs: &Path) {
    let Ok(workers) = std::fs::read_dir(logs) else {
        return;
    };
    for worker in workers.flatten() {
        let Ok(files) = std::fs::read_dir(worker.path()) else {
            continue;
        };
        for file in files.flatten() {
            let old = file
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > LOG_MAX_AGE);
            if old {
                let _ = std::fs::remove_file(file.path());
            }
        }
        // Fails (and is left) while it still holds a log.
        let _ = std::fs::remove_dir(worker.path());
    }
}

#[cfg(test)]
#[path = "worktree_scripts_tests.rs"]
mod tests;
