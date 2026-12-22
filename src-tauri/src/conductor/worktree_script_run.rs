//! Running a phase of worktree scripts (`worktree_scripts`): argv or the shell
//! line, its environment, the log file, and the list of recent runs.
//!
//! The choices per OS are pure ([`shell_argv`], [`argv_for`], [`script_env`]),
//! so every branch is tested on any host. A command runs in the worktree, in
//! its own process group, with the dev servers' filtered environment (no
//! broker, no token) plus `PUPPETEER_WORKTREE_ROOT` / `PUPPETEER_PROJECT_ROOT`.
//! A timeout kills its whole tree the way dev-server Stop does
//! (`procs::terminate`). Never `cmd` with a joined command line: a `.cmd` shim
//! goes through the dev-server resolver.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::worktree_scripts::{Phase, Script};
use crate::procs::dev_server_launch::resolve_launch;
use crate::procs::{HideConsole, ProcKind, ProcSpec};
use crate::runs::bin_locations::{current_os, path_exts_here, Os};

/// Sent with a [`ScriptRunView`] whenever a run starts or ends.
pub const CHANGED_EVENT: &str = "worktree-scripts:changed";
/// Runs the list keeps (in memory; their logs stay on disk until pruned).
const MAX_RUNS: usize = 50;
/// Bytes of a log the UI reads (its end).
const LOG_TAIL_BYTES: u64 = 64 * 1024;
/// How long a timed-out tree gets to go after the kill.
const KILL_WAIT: Duration = Duration::from_secs(2);
/// Longest command text in a summary line.
const SUMMARY_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Done,
    Failed,
    TimedOut,
}

/// One phase run of one worker, as the worker card and the Processes screen show it.
#[derive(Debug, Clone, Serialize)]
pub struct ScriptRunView {
    pub id: String,
    pub worker_id: String,
    pub project_id: String,
    pub phase: Phase,
    pub state: RunState,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// What went wrong first, e.g. "`pnpm install` exited with code 1".
    pub summary: Option<String>,
    /// The log file (shown only; it is read by run id).
    pub log: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScriptLog {
    pub text: String,
    /// Only the end of a longer log was read.
    pub truncated: bool,
}

/// The shell for shell mode and the flags before the line. Windows: PowerShell
/// 7 when installed, else Windows PowerShell; never `cmd`.
pub(crate) fn shell_argv(os: Os, has_pwsh: bool) -> (&'static str, &'static [&'static str]) {
    match os {
        Os::Windows if has_pwsh => ("pwsh", &["-NoProfile", "-Command"]),
        Os::Windows => ("powershell", &["-NoProfile", "-Command"]),
        Os::Mac | Os::Linux => ("sh", &["-c"]),
    }
}

/// How the UI quotes the line in its preview.
pub(crate) fn shell_quote(os: Os) -> &'static str {
    match os {
        Os::Windows => "windows",
        Os::Mac | Os::Linux => "posix",
    }
}

fn has_separator(os: Os, program: &str) -> bool {
    program.contains('/') || (os == Os::Windows && program.contains('\\'))
}

fn is_absolute_on(os: Os, program: &str) -> bool {
    match os {
        Os::Windows => {
            let b = program.as_bytes();
            program.starts_with('\\')
                || program.starts_with('/')
                || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        }
        Os::Mac | Os::Linux => program.starts_with('/'),
    }
}

/// The program to spawn and its arguments. Shell mode: the shell found on
/// `path_var` (`/bin/sh` when PATH has no `sh`), its flags, then the line.
/// Otherwise the dev-server resolver (PATHEXT, a `.cmd` shim run as its node
/// script); a relative program with a separator is taken from the worktree.
pub(crate) fn argv_for(
    s: &Script,
    os: Os,
    path_var: Option<&OsStr>,
    exts: &[String],
    has_pwsh: bool,
    worktree: &Path,
) -> Result<(PathBuf, Vec<OsString>), String> {
    if s.use_shell {
        let (shell, flags) = shell_argv(os, has_pwsh);
        let (program, pre) = match resolve_launch(shell, path_var, exts) {
            Ok(l) => (l.program, l.pre_args),
            Err(_) if os != Os::Windows => (PathBuf::from("/bin/sh"), Vec::new()),
            Err(_) => return Err(format!("`{shell}` was not found on PATH.")),
        };
        let mut args: Vec<OsString> = pre.into_iter().map(PathBuf::into_os_string).collect();
        args.extend(flags.iter().map(OsString::from));
        args.push(OsString::from(&s.program));
        return Ok((program, args));
    }
    let program = if has_separator(os, &s.program) && !is_absolute_on(os, &s.program) {
        worktree.join(&s.program).to_string_lossy().into_owned()
    } else {
        s.program.clone()
    };
    let launch =
        resolve_launch(&program, path_var, exts).map_err(|_| format!("`{}` was not found on PATH.", s.program))?;
    let mut args: Vec<OsString> = launch.pre_args.into_iter().map(PathBuf::into_os_string).collect();
    args.extend(s.args.iter().map(OsString::from));
    Ok((launch.program, args))
}

/// A script's environment: the dev servers' allow-list of `parent`, PATH
/// replaced by `path` when given, and where the worktree and the project are.
pub(crate) fn script_env(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
    path: Option<OsString>,
    project: &Path,
    worktree: &Path,
) -> Vec<(OsString, OsString)> {
    let mut env = crate::procs::dev_servers::clean_env(parent);
    if let Some(path) = path {
        env.retain(|(k, _)| !k.to_str().is_some_and(|k| k.eq_ignore_ascii_case("PATH")));
        env.push(("PATH".into(), path));
    }
    env.push(("PUPPETEER_WORKTREE_ROOT".into(), worktree.as_os_str().to_os_string()));
    env.push(("PUPPETEER_PROJECT_ROOT".into(), project.as_os_str().to_os_string()));
    env
}

/// The argv as one line for the log: tokens with spaces or quotes in double quotes.
pub(crate) fn render_argv(program: &Path, args: &[OsString]) -> String {
    std::iter::once(program.as_os_str())
        .chain(args.iter().map(OsString::as_os_str))
        .map(|t| {
            let t = t.to_string_lossy();
            if t.is_empty() || t.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
                format!("\"{}\"", t.replace('"', "\\\""))
            } else {
                t.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The command as the user saved it, short, for a summary line.
fn script_label(s: &Script) -> String {
    let full = if s.use_shell || s.args.is_empty() { s.program.clone() } else { format!("{} {}", s.program, s.args.join(" ")) };
    if full.chars().count() <= SUMMARY_CHARS {
        return full;
    }
    let cut: String = full.chars().take(SUMMARY_CHARS).collect();
    format!("{cut}…")
}

// ---- Registry ----------------------------------------------------------------

static RUNS: LazyLock<Mutex<VecDeque<ScriptRunView>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));
/// The app, for [`CHANGED_EVENT`]. Unset in tests, where nothing is emitted.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub(super) fn attach_app(app: AppHandle) {
    let _ = APP.set(app);
}

/// Insert or replace `view` (newest first, at most [`MAX_RUNS`]) and tell the UI.
fn publish(view: &ScriptRunView) {
    {
        let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
        runs.retain(|r| r.id != view.id);
        runs.push_front(view.clone());
        runs.truncate(MAX_RUNS);
    }
    if let Some(app) = APP.get() {
        if let Err(e) = app.emit(CHANGED_EVENT, view) {
            tracing::warn!(event = "worktree_script_event_failed", error = %e);
        }
    }
}

/// Recent runs, newest first.
pub(crate) fn runs() -> Vec<ScriptRunView> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
}

/// The end of a run's log. The path comes from the list, never from the caller.
pub(crate) fn read_log(id: &str) -> Result<ScriptLog, String> {
    use std::io::{Read, Seek, SeekFrom};
    let log = runs()
        .into_iter()
        .find(|r| r.id == id)
        .map(|r| PathBuf::from(r.log))
        .ok_or_else(|| "This script run is no longer listed.".to_string())?;
    let mut f = match std::fs::File::open(&log) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("This run's log was deleted.".into()),
        Err(e) => return Err(format!("Cannot read {}: {e}", log.display())),
    };
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let start = size.saturating_sub(LOG_TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(LOG_TAIL_BYTES).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let mut text = crate::procs::dev_servers::strip_ansi(&String::from_utf8_lossy(&buf));
    if start > 0 {
        // The first line was cut mid-way.
        text = text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default();
    }
    Ok(ScriptLog { text: text.trim_end().to_string(), truncated: start > 0 })
}

// ---- Logs --------------------------------------------------------------------

/// `<app data>/worktree-scripts`: beside the worktrees, never inside them (the
/// sweep empties that folder).
pub(crate) fn logs_root() -> PathBuf {
    super::worktree::root().with_file_name("worktree-scripts")
}

/// One file per run, so an older run in the list still shows its own output.
pub(crate) fn log_path(worker_id: &str, phase: Phase, run_id: &str) -> PathBuf {
    logs_root().join(worker_id).join(format!("{}-{run_id}.log", phase.as_str()))
}

/// The PATH scripts get (the login shell's, so `pnpm` is found when the app
/// was opened from the desktop) and whether PowerShell 7 is on it. The UI's
/// preview asks the same, so it names the shell that will really run.
pub(crate) fn script_path() -> (Option<OsString>, bool) {
    let path = crate::runs::sidecar::augmented_path().or_else(|| std::env::var_os("PATH"));
    let has_pwsh = current_os() == Os::Windows
        && path
            .as_deref()
            .and_then(|p| crate::runs::codex_bin::find_on_path_with("pwsh", p, &path_exts_here()))
            .is_some();
    (path, has_pwsh)
}

fn open_log(log: &Path) -> Result<std::fs::File, String> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(log).map_err(|e| format!("Cannot open {}: {e}", log.display()))
}

/// A log line; a write that fails loses the line, never the run.
fn note(file: &mut std::fs::File, line: &str) {
    if let Err(e) = writeln!(file, "{line}") {
        tracing::warn!(event = "worktree_script_log_failed", error = %e);
    }
}

// ---- Running -----------------------------------------------------------------

pub(crate) struct PhaseCtx {
    pub phase: Phase,
    pub worker_id: String,
    pub project_id: String,
    pub project_path: PathBuf,
    pub worktree: PathBuf,
    pub scripts: Vec<Script>,
    /// When the whole phase must be over (a Conductor spawn's budget); `None`: per-command timeouts only.
    pub deadline: Option<Instant>,
}

pub(crate) struct PhaseOutcome {
    pub state: RunState,
    pub summary: Option<String>,
}

/// Where and how every command of a phase is started.
struct Launcher {
    os: Os,
    path: Option<OsString>,
    exts: Vec<String>,
    has_pwsh: bool,
    env: Vec<(OsString, OsString)>,
}

enum Ended {
    Exited(Option<i32>),
    TimedOut,
    NotStarted(String),
    /// The phase's deadline came before or during the command.
    OutOfTime,
}

/// Kill a timed-out command with its whole tree (process group on macOS /
/// Linux, tree kill on Windows), then make sure the child itself is gone.
async fn kill_tree(pid: Option<u32>, child: &mut tokio::process::Child) {
    if let Some(pid) = pid {
        crate::procs::terminate(vec![(pid, String::new())], vec![pid], true, KILL_WAIT).await;
    }
    // Already gone after the tree kill unless `ps` failed there: this is the fallback.
    let _ = child.start_kill();
    let _ = child.wait().await;
}

async fn run_one(ctx: &PhaseCtx, s: &Script, how: &Launcher, file: &mut std::fs::File, limit: Duration) -> Ended {
    let (program, args) = match argv_for(s, how.os, how.path.as_deref(), &how.exts, how.has_pwsh, &ctx.worktree) {
        Ok(argv) => argv,
        Err(e) => {
            note(file, &format!("$ {}", script_label(s)));
            return Ended::NotStarted(e);
        }
    };
    note(file, &format!("$ {}", render_argv(&program, &args)));
    let (out, err) = match (file.try_clone(), file.try_clone()) {
        (Ok(out), Ok(err)) => (out, err),
        (Err(e), _) | (_, Err(e)) => return Ended::NotStarted(format!("the log cannot be shared: {e}")),
    };
    let mut child = {
        let mut cmd = tokio::process::Command::new(&program);
        cmd.hide_console();
        cmd.args(&args)
            .current_dir(&ctx.worktree)
            .env_clear()
            .envs(how.env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(out)
            .stderr(err)
            .kill_on_drop(true);
        crate::runs::sidecar::detach_process_group(&mut cmd);
        match cmd.spawn() {
            Ok(child) => child,
            Err(e) => return Ended::NotStarted(format!("could not start: {e}")),
        }
    };
    let pid = child.id();
    let label = format!("{}: {}", ctx.phase.as_str(), script_label(s));
    let _proc = crate::procs::track(ProcSpec::new(ProcKind::WorktreeScript, label).run(&ctx.worker_id, &ctx.project_id), pid);
    match tokio::time::timeout(limit, child.wait()).await {
        Ok(Ok(status)) => Ended::Exited(status.code()),
        Ok(Err(e)) => Ended::NotStarted(format!("lost track of it: {e}")),
        Err(_) => {
            kill_tree(pid, &mut child).await;
            Ended::TimedOut
        }
    }
}

/// [`run_one`] within `limit`: its own timeout `own`, or less when the
/// phase's deadline is nearer (then running out is [`Ended::OutOfTime`]).
async fn run_one_within(
    ctx: &PhaseCtx,
    s: &Script,
    how: &Launcher,
    file: &mut std::fs::File,
    own: Duration,
    limit: Duration,
) -> Ended {
    if limit.is_zero() {
        return Ended::OutOfTime;
    }
    match run_one(ctx, s, how, file, limit).await {
        Ended::TimedOut if limit < own => Ended::OutOfTime,
        ended => ended,
    }
}

/// Run a phase's commands in order, in the worktree, logging to the run's own
/// file. Setup stops at the first failure not ignored; cleanup always runs
/// every command; nothing runs past `ctx.deadline`. The run is listed (and
/// announced) when it starts and ends.
pub(crate) async fn run_phase(ctx: PhaseCtx) -> PhaseOutcome {
    let id = uuid::Uuid::new_v4().to_string();
    let log = log_path(&ctx.worker_id, ctx.phase, &id);
    let mut view = ScriptRunView {
        id,
        worker_id: ctx.worker_id.clone(),
        project_id: ctx.project_id.clone(),
        phase: ctx.phase,
        state: RunState::Running,
        started_at: chrono::Utc::now().to_rfc3339(),
        finished_at: None,
        summary: None,
        log: log.to_string_lossy().into_owned(),
    };
    publish(&view);

    let (path, has_pwsh) = tokio::task::spawn_blocking(script_path).await.unwrap_or_else(|e| {
        tracing::warn!(event = "worktree_script_path_failed", error = %e);
        (std::env::var_os("PATH"), false)
    });
    let (os, exts) = (current_os(), path_exts_here());
    let env = script_env(std::env::vars_os(), path.clone(), &ctx.project_path, &ctx.worktree);
    let how = Launcher { os, path, exts, has_pwsh, env };

    let (state, summary) = match open_log(&log) {
        Err(e) => (RunState::Failed, Some(e)),
        Ok(mut file) => run_all(&ctx, &how, &mut file).await,
    };
    view.state = state;
    view.summary = summary.clone();
    view.finished_at = Some(chrono::Utc::now().to_rfc3339());
    publish(&view);
    PhaseOutcome { state, summary }
}

async fn run_all(ctx: &PhaseCtx, how: &Launcher, file: &mut std::fs::File) -> (RunState, Option<String>) {
    const OUT_OF_TIME: &str = "setup ran out of the time a Conductor spawn may take";
    let mut state = RunState::Done;
    let mut summary = None;
    for s in &ctx.scripts {
        let label = script_label(s);
        let own = Duration::from_secs(u64::from(s.timeout_s));
        let left = ctx.deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let limit = left.map_or(own, |l| l.min(own));
        let ended = run_one_within(ctx, s, how, file, own, limit).await;
        let out_of_time = matches!(ended, Ended::OutOfTime);
        let (line, failed_as, what) = match ended {
            Ended::Exited(Some(0)) => {
                note(file, "exit 0");
                continue;
            }
            Ended::Exited(Some(code)) => (format!("exit {code}"), RunState::Failed, format!("`{label}` exited with code {code}")),
            Ended::Exited(None) => ("ended by a signal".to_string(), RunState::Failed, format!("`{label}` was ended by a signal")),
            Ended::TimedOut => (
                format!("timed out after {} s", s.timeout_s),
                RunState::TimedOut,
                format!("`{label}` timed out after {} s", s.timeout_s),
            ),
            Ended::NotStarted(e) => (format!("not started: {e}"), RunState::Failed, format!("`{label}` did not start: {e}")),
            Ended::OutOfTime => (format!("stopped: {OUT_OF_TIME}"), RunState::TimedOut, format!("`{label}` was stopped: {OUT_OF_TIME}")),
        };
        note(file, &line);
        // Past the deadline nothing else may run, ignored error or not.
        if s.ignore_error && !out_of_time {
            note(file, "(error ignored)");
            continue;
        }
        if summary.is_none() {
            state = failed_as;
            summary = Some(what);
        }
        if ctx.phase == Phase::Setup || out_of_time {
            break;
        }
    }
    (state, summary)
}
