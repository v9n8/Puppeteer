//! Agent-SDK sidecar integration.
//!
//! Replaces the direct `claude` subprocess for the Claude engine. We spawn the
//! Node sidecar (`sidecar/index.mjs`), which hosts `@anthropic-ai/claude-agent-sdk`
//! and bridges to us over NDJSON on stdin/stdout:
//!
//! - Raw stream-json SDK messages are emitted verbatim → parsed exactly like the
//!   old CLI output and forwarded on `run:event:<run_id>`.
//! - Control messages are namespaced `_puppeteer_*`:
//!     `_puppeteer_permission_request` → emitted on `run:permission_request:<run_id>`;
//!         the frontend answers via `respond_permission`, which writes a
//!         `permission_response` line back to the sidecar's stdin.
//!     `_puppeteer_stderr` / `_puppeteer_error` → surfaced on `run:output:<run_id>`.
//!     `_puppeteer_ready` / `_puppeteer_done` / `_puppeteer_closed` → lifecycle, swallowed.
//!     `_puppeteer_turn_failed` (Codex) → a prompt never became a turn; like a
//!         `result`, it lets the next follow-up waiting in the `TurnGate` start.
//!     `_puppeteer_steered` → the engine took a steer; only now is it logged.
//!     `_puppeteer_context_usage` → what the context window holds after a turn;
//!         a `context_usage` line in the run log and tracing, not sent to the UI.
//!
//! Auth: the SDK uses its bundled CLI, which reads the same macOS Keychain login
//! as `claude` — so runs bill against the user's subscription, no API key.

use crate::runs::liveness::{
    Action as LivenessAction, Liveness, SIDECAR_EXIT_GRACE, WATCHDOG_TICK,
};
use crate::runs::permission::PermissionRequestEvent;
use crate::runs::turn_timing::{SpawnMarks, TurnTiming};
use crate::runs::RunRegistry;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdout};
use tokio::sync::Mutex as TokioMutex;

const CLAUDE_AUTH_OVERRIDE_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_PROFILE",
];

/// Apply a Puppeteer-managed Claude profile to a spawned sidecar/CLI.
///
/// We only clear auth override env vars when a managed profile is selected, so
/// legacy installs that intentionally launch Puppeteer with global env auth keep the
/// old behavior until they opt into Claude accounts.
pub fn apply_claude_config_dir(cmd: &mut tokio::process::Command, config_dir: Option<&str>) {
    let Some(config_dir) = config_dir.map(str::trim).filter(|v| !v.is_empty()) else {
        return;
    };
    for key in CLAUDE_AUTH_OVERRIDE_ENV {
        cmd.env_remove(key);
    }
    crate::commands::claude_accounts::ensure_shared_config(Path::new(config_dir));
    cmd.env("CLAUDE_CONFIG_DIR", config_dir);
}

/// Run a Codex sidecar under a Puppeteer-managed Codex account: the
/// `codex app-server` it spawns inherits `CODEX_HOME`, so the session uses that
/// account's login and writes its rollout there. `None` (the shared `~/.codex`
/// login) leaves the environment as it is.
pub fn apply_codex_home(cmd: &mut tokio::process::Command, home: Option<&str>) {
    if let Some(home) = home.map(str::trim).filter(|v| !v.is_empty()) {
        cmd.env("CODEX_HOME", home);
    }
}

/// Give MCP tool calls a generous ceiling so long-blocking loopback tools aren't
/// aborted by the client's default tool timeout with "The operation timed out."
/// The conductor's `session_wait` streams progress and can block up to its
/// ~10-minute cap; without a high ceiling the client kills the call early and the
/// model never sees the real `waited_ms` (it then misreports the `timeout_ms`
/// ceiling as the elapsed wait). Respects an explicit user-provided value.
pub fn apply_mcp_tool_timeout(cmd: &mut tokio::process::Command) {
    if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
        // 15 min — comfortably above session_wait's 10-min cap.
        cmd.env("MCP_TOOL_TIMEOUT", "900000");
    }
}

/// Map a Puppeteer permission mode onto a permission mode the Agent SDK accepts.
/// Unknown modes fall back to `default`.
pub fn sdk_permission_mode(mode: &str) -> &'static str {
    match mode {
        "acceptEdits" => "acceptEdits",
        "bypassPermissions" => "bypassPermissions",
        "plan" => "plan",
        "auto" => "auto",
        "dontAsk" => "dontAsk",
        _ => "default",
    }
}

/// Resolve the Node binary and the sidecar entry script.
///
/// Resolution order for the script: explicit `sidecar_override` setting →
/// `PUPPETEER_SIDECAR_PATH` env → bundled `<resource_dir>/sidecar/index.mjs` →
/// dev fallback `<crate>/../sidecar/index.mjs`.
pub fn resolve_sidecar(
    app: &AppHandle,
    node_path: &str,
    sidecar_override: &str,
) -> Result<(String, PathBuf), String> {
    resolve_sidecar_script(app, node_path, sidecar_override, "PUPPETEER_SIDECAR_PATH", "sidecar", "Claude")
}

/// Best-effort path to the built-in `puppeteer` MCP server script
/// (`sidecar-mcp/index.mjs`). Mirrors `resolve_sidecar_script` resolution
/// (`PUPPETEER_MCP_SIDECAR_PATH` env → bundled resource → dev fallback) but never
/// errors: the caller skips injecting the built-in server when the file is
/// absent, so a missing script degrades gracefully instead of failing a run.
pub fn resolve_mcp_sidecar_script(app: &AppHandle) -> PathBuf {
    if let Ok(p) = std::env::var("PUPPETEER_MCP_SIDECAR_PATH") {
        return PathBuf::from(p);
    }
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|r| r.join("sidecar-mcp").join("index.mjs"))
        .filter(|p| p.exists());
    bundled.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("sidecar-mcp")
            .join("index.mjs")
    })
}

/// Best-effort path to a sibling built-in MCP server script inside the bundled
/// `sidecar-mcp/` directory (e.g. `google.mjs`). Same resolution as
/// [`resolve_mcp_sidecar_script`] (`PUPPETEER_MCP_SIDECAR_DIR` env → bundled resource
/// → dev fallback); never errors — callers skip injection when the file is
/// absent.
pub fn resolve_mcp_script(app: &AppHandle, filename: &str) -> PathBuf {
    if let Ok(dir) = std::env::var("PUPPETEER_MCP_SIDECAR_DIR") {
        return PathBuf::from(dir).join(filename);
    }
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|r| r.join("sidecar-mcp").join(filename))
        .filter(|p| p.exists());
    bundled.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("sidecar-mcp")
            .join(filename)
    })
}

/// Path to Puppeteer's SQLite store (`<app_data_dir>/data.db`), passed to the
/// built-in MCP server so it can read notes/sessions. Falls back to a bare
/// `data.db` if the app data dir can't be resolved (the MCP tools then error
/// out cleanly rather than the run failing).
pub fn resolve_db_path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .map(|d| d.join("data.db"))
        .unwrap_or_else(|_| PathBuf::from("data.db"))
}

/// Resolve the Node binary and the Codex sidecar entry script
/// (`sidecar-codex/index.mjs`). Mirrors `resolve_sidecar`.
pub fn resolve_codex_sidecar(
    app: &AppHandle,
    node_path: &str,
    sidecar_override: &str,
) -> Result<(String, PathBuf), String> {
    resolve_sidecar_script(
        app,
        node_path,
        sidecar_override,
        "PUPPETEER_CODEX_SIDECAR_PATH",
        "sidecar-codex",
        "Codex",
    )
}

fn resolve_sidecar_script(
    app: &AppHandle,
    node_path: &str,
    sidecar_override: &str,
    env_var: &str,
    rel_dir: &str,
    label: &str,
) -> Result<(String, PathBuf), String> {
    let script = if !sidecar_override.trim().is_empty() {
        PathBuf::from(sidecar_override.trim())
    } else if let Ok(p) = std::env::var(env_var) {
        PathBuf::from(p)
    } else {
        let bundled = app
            .path()
            .resource_dir()
            .ok()
            .map(|r| r.join(rel_dir).join("index.mjs"))
            .filter(|p| p.exists());
        bundled.unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(rel_dir)
                .join("index.mjs")
        })
    };

    if !script.exists() {
        return Err(format!(
            "{label} sidecar not found at {}. Ensure the {rel_dir}/ directory is \
             present, or set the matching path setting / {env_var} env.",
            script.display()
        ));
    }

    let node = resolve_node_bin(node_path);
    Ok((node, script))
}

use std::sync::OnceLock;

/// `(node_execpath, shell_PATH)` recovered from the user's login shell, cached.
///
/// GUI-launched apps (and some IDE-spawned dev servers) inherit a minimal PATH
/// that lacks Homebrew/nvm/fnm/volta, so `node`/`claude`/`codex` can't be found.
/// We probe the login shell once. Crucially, `node` is often a *lazy shell
/// function* (nvm/fnm) rather than a binary on PATH, so we resolve it by
/// actually running `node` and asking for `process.execPath` — that works no
/// matter how the version manager exposes it.
static SHELL_ENV: OnceLock<(Option<String>, Option<String>)> = OnceLock::new();

fn probe_shell_env() -> &'static (Option<String>, Option<String>) {
    SHELL_ENV.get_or_init(|| {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
        // -l (login) + -i (interactive) so profile AND rc files (nvm/fnm shims)
        // are sourced. Markers bracket the values so rc-file noise is ignored.
        let script = "printf '__PUPPETEER_NODE__:'; \
             node -e 'process.stdout.write(process.execPath)' 2>/dev/null; \
             printf '\\n__PUPPETEER_PATH__:%s\\n' \"$PATH\"";
        let out = std::process::Command::new(&shell)
            .args(["-lic", script])
            .output()
            .ok()
            .filter(|o| o.status.success());
        let Some(out) = out else {
            return (None, None);
        };
        let s = String::from_utf8_lossy(&out.stdout);
        let extract = |marker: &str| -> Option<String> {
            let idx = s.find(marker)? + marker.len();
            let line = s[idx..].lines().next().unwrap_or("").trim();
            (!line.is_empty()).then(|| line.to_string())
        };
        (extract("__PUPPETEER_NODE__:"), extract("__PUPPETEER_PATH__:"))
    })
}

/// Resolve an absolute `node` binary. Honors an explicit configured path; else
/// asks the login shell to run node and report its own path; else falls back to
/// common install locations, then bare `node`.
pub fn resolve_node_bin(node_path: &str) -> String {
    let p = node_path.trim();
    if !p.is_empty() && p != "node" {
        return p.to_string();
    }

    if let Some(node) = probe_shell_env().0.as_deref() {
        if std::path::Path::new(node).is_file() {
            return node.to_string();
        }
    }

    for c in ["/opt/homebrew/bin/node", "/usr/local/bin/node"] {
        if std::path::Path::new(c).is_file() {
            return c.to_string();
        }
    }

    "node".to_string()
}

/// Merge the recovered login-shell PATH (plus the resolved node's own directory)
/// into a spawned command's environment, so the sidecar — and the `claude` /
/// `codex` CLIs it shells out to, which have `#!/usr/bin/env node` shebangs —
/// can all be found even from a GUI launch.
pub fn augment_command_path(cmd: &mut tokio::process::Command) {
    if let Some(path) = augmented_path() {
        cmd.env("PATH", path);
    }
}

/// The PATH `augment_command_path` sets: node's dir, the login shell's PATH,
/// then the app's own. None when there is nothing to set.
pub(crate) fn augmented_path() -> Option<std::ffi::OsString> {
    let (node, login) = probe_shell_env();
    let current = std::env::var("PATH").unwrap_or_default();

    let mut parts: Vec<&str> = Vec::new();
    // node's own dir first, so its shebang-based CLIs resolve `node`.
    let node_dir = node
        .as_deref()
        .and_then(|n| std::path::Path::new(n).parent())
        .map(|p| p.to_string_lossy().into_owned());
    if let Some(d) = node_dir.as_deref() {
        parts.push(d);
    }
    if let Some(l) = login.as_deref() {
        parts.push(l);
    }
    if !current.is_empty() {
        parts.push(&current);
    }
    if parts.is_empty() {
        return None;
    }
    join_path_lists(&[], &parts)
        .map_err(|e| tracing::warn!(event = "path_join_failed", error = %e))
        .ok()
}

/// `dirs`, then every entry of the PATH-style `lists` (an empty list adds
/// none), joined with the OS separator: `:` on Unix, `;` on Windows (where
/// `C:\…` makes `:` wrong). Fails when an entry cannot be put in a PATH (holds
/// `:` on Unix, `"` on Windows).
pub(crate) fn join_path_lists<S: AsRef<std::ffi::OsStr>>(
    dirs: &[&Path],
    lists: &[S],
) -> Result<std::ffi::OsString, std::env::JoinPathsError> {
    let entries = lists
        .iter()
        .filter(|l| !l.as_ref().is_empty())
        .flat_map(|l| std::env::split_paths(l.as_ref()));
    std::env::join_paths(dirs.iter().map(|d| d.to_path_buf()).chain(entries))
}

/// Put the spawned sidecar in its own process group (Unix) so the whole tree —
/// the `node` sidecar AND the `claude` / `codex` CLI it shells out to — can be
/// killed in one shot via the group. Without this, killing only the node
/// process orphans the CLI, which can keep running and burning API tokens.
pub fn detach_process_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        // 0 = put the child in a new group whose leader is the child itself,
        // so its pid doubles as the process-group id.
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

/// [`detach_process_group`] for a Puppeteer Node sidecar (`sidecar/index.mjs`,
/// `sidecar-codex/index.mjs`): also tells it that it leads its own group, so it
/// tears the group down if Puppeteer dies (see the orphan guard there). The sidecar
/// removes the variable from its env before spawning anything.
pub fn detach_sidecar_process_group(cmd: &mut tokio::process::Command) {
    detach_process_group(cmd);
    cmd.env("PUPPETEER_OWN_PROCESS_GROUP", "1");
}

/// Best-effort SIGKILL of the entire process group led by `pid` (Unix). Used on
/// run cancellation and app exit so no `claude` / `codex` process lingers after
/// its run is gone. Pair with [`detach_process_group`] at spawn time. Returns
/// whether the signal was delivered (false: no such group any more).
pub fn kill_process_group(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // Negative pgid targets every process in the group.
        unsafe { libc::killpg(pid as libc::pid_t, libc::SIGKILL) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Drain the sidecar's stdout/stderr until EOF, bridging events to the frontend
/// and persisting the stream-json log. On EOF, updates the run row and emits
/// `run:done:<run_id>`. Shared by both `start_run` and `resume_run`.
/// Writes a run's log buffer (append-only: lines are only ever pushed) to
/// disk: only the bytes it gained since the last flush are appended, nothing
/// is written while it is unchanged. A fresh log (not a resume) replaces
/// whatever file was there atomically (temp + rename) on the first flush; a
/// failed append is cut back and redone on the next one.
struct LogFlusher {
    path: PathBuf,
    /// Bytes of the file before the buffer (the log of a resumed run).
    base: u64,
    /// Bytes of the buffer on disk.
    written: usize,
    /// The file must be replaced first (fresh log).
    fresh: bool,
    /// An append may have left a partial write behind.
    torn: bool,
}

impl LogFlusher {
    fn new(path: PathBuf, merge_existing: bool) -> Self {
        let mut base = if merge_existing { std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) } else { 0 };
        // A log that ends mid-line (its writer was killed) would glue the
        // resumed turn's first line onto the fragment: end that line first
        // (review-3 L2).
        if base > 0 && !ends_with_newline(&path) && Self::append_newline(&path).is_ok() {
            base += 1;
        }
        LogFlusher { path, base, written: 0, fresh: !merge_existing, torn: false }
    }

    fn append_newline(path: &Path) -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().append(true).open(path)?;
        std::io::Write::write_all(&mut f, b"\n")
    }

    fn flush(&mut self, buf: &str) {
        let buf = buf.as_bytes();
        if self.fresh {
            if self.replace(buf).is_ok() {
                (self.fresh, self.written) = (false, buf.len());
            }
            return;
        }
        // Nothing new (the buffer only ever grows).
        if buf.len() <= self.written && !self.torn {
            return;
        }
        if self.torn {
            let cut = std::fs::OpenOptions::new()
                .write(true)
                .open(&self.path)
                .and_then(|f| f.set_len(self.base + self.written as u64));
            if cut.is_err() {
                return;
            }
            self.torn = false;
        }
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, buf.get(self.written..).unwrap_or_default()));
        match appended {
            Ok(()) => self.written = self.written.max(buf.len()),
            Err(_) => self.torn = true,
        }
    }

    fn replace(&self, bytes: &[u8]) -> std::io::Result<()> {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = self.path.with_file_name(format!(".{name}.flush-tmp"));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

/// Whether the file's last byte is a newline (false when unreadable).
fn ends_with_newline(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut last = [0u8; 1];
    std::fs::File::open(path)
        .and_then(|mut f| {
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)
        })
        .is_ok_and(|()| last[0] == b'\n')
}

#[allow(clippy::too_many_arguments)]
pub async fn drain_sidecar(
    app: AppHandle,
    run_id: String,
    project_path: String,
    stdout: ChildStdout,
    stderr: ChildStderr,
    db_pool: sqlx::SqlitePool,
    registry: RunRegistry,
    session_id_arc: Arc<TokioMutex<Option<String>>>,
    log_buf: Arc<TokioMutex<String>>,
    log_path: PathBuf,
    merge_existing_log: bool,
    spawn_marks: SpawnMarks,
    // Minutes an unattended turn may run (`runs::unattended`); None = no clock.
    time_limit: Option<u32>,
) {
    let mut stdout_reader = BufReader::new(stdout).lines();
    let mut stderr_reader = BufReader::new(stderr).lines();

    // Remote Control (C1) event tap: publish each run event onto the in-process
    // broadcast bus AS WE emit it locally (FR-004 "ưu tiên tap tại nguồn"). When
    // Remote Control is disabled / no forwarder is subscribed, publish is a
    // no-op, so there is zero cost on the local path. Cloned once here (cheap:
    // a broadcast::Sender handle). Absent state → None → never publishes.
    let remote_bus = app
        .try_state::<crate::remote::RemoteBus>()
        .map(|s| s.inner().clone());

    async fn append_log(buf: &Arc<TokioMutex<String>>, line: &str) {
        buf.lock().await.push_str(line);
    }

    // Snapshot the run's project + engine once so usage rows are self-contained
    // (they survive deletion of the run/project). `engine` is already updated to
    // the effective engine before this task spawns.
    let (project_id, project_name, engine, claude_account_id, codex_account_id) = {
        use sqlx::Row;
        match sqlx::query(
            "SELECT r.project_id, r.engine, r.claude_account_id, r.codex_account_id, p.name AS project_name
             FROM runs r JOIN projects p ON p.id = r.project_id
             WHERE r.id = ?",
        )
        .bind(&run_id)
        .fetch_one(&db_pool)
        .await
        {
            Ok(row) => (
                row.get::<String, _>("project_id"),
                row.get::<String, _>("project_name"),
                row.get::<String, _>("engine"),
                row.get::<Option<String>, _>("claude_account_id"),
                row.get::<Option<String>, _>("codex_account_id"),
            ),
            Err(_) => (String::new(), String::new(), String::new(), None, None),
        }
    };

    // Which per-account snapshot key this run's live /usage writes to, so
    // parallel runs on different accounts never overwrite each other's badge.
    // The sidecar runs under one login for its whole life: a switch of account
    // takes effect on the next resume, which spawns a new one.
    let plan_usage_key =
        crate::commands::stats::claude_plan_usage_key(claude_account_id.as_deref());
    let codex_plan_usage_key =
        crate::commands::stats::codex_plan_usage_key(codex_account_id.as_deref());
    // The account of this run's engine, as the budget guardrail and the quota
    // stop read it.
    let quota_account_id = if engine == "codex" { codex_account_id.clone() } else { claude_account_id.clone() };

    // Announce this run to the desktop webview so app-wide surfaces (the active-
    // runs dock, the permission notifier and its native OS notification) attach
    // their per-run listeners even when the user never opened this run's view —
    // e.g. a run started/resumed entirely from a remote Controller, or one still
    // live after an app restart. Without this, `startListening` only ever runs
    // from RunView, so a remotely-driven run's permission prompts reach the phone
    // but nothing on the desktop. Keyed globally (not by run id) because the
    // webview cannot subscribe to a run id it does not yet know. Idempotent on the
    // JS side, so this is a no-op for runs the desktop already started locally.
    if !project_id.is_empty() {
        let _ = app.emit(
            "run:activated",
            serde_json::json!({ "run_id": run_id, "project_id": project_id }),
        );
    }

    // Most-recent model id seen on a `system.init` event; attached to usage rows.
    let mut last_model: Option<String> = None;
    // CLI version + results seen in this process: decide whether `modelUsage`
    // continues the previous turn's running totals (see `model_usage`).
    let mut cli_version: Option<String> = None;
    let mut results_in_process: usize = 0;

    // How many background tasks (backgrounded Bash, Monitor watchers…) the CLI
    // currently has alive, taken from the authoritative `background_tasks_changed`
    // event (its `tasks` array is the full live set, resent on every change).
    // A `result` can arrive with tasks still running: the CLI keeps the session
    // alive and WAKES it in-process when a task finishes (a fresh `init` + turn,
    // no resume). If we close stdin on that result we tear down the permission
    // channel for the wake-up turn, and every tool needing approval then fails
    // with "AbortError: Stream closed". So we only close once this reaches 0.
    // `ambient` tasks (the auto-armed artifact watcher) are left out: they never
    // wake the session and never end — see `count_blocking_bg_tasks`.
    let mut live_bg_tasks: usize = 0;

    // Set once the user's own foreground turn has ended (an origin-less `result`)
    // in THIS sidecar. It distinguishes the two look-alike shapes of an
    // origin-tagged `task-notification` result, both of which carry
    // `live_bg_tasks == 0`:
    //   • BEFORE any user turn — a spurious leftover from a previous session that
    //     lands on resume; closing stdin here would strand the real turn's
    //     permission channel (flag false → keep open);
    //   • AFTER the user turn plus all the background tasks it spawned have
    //     drained — the genuine end of the session's work (flag true → close).
    // Without it, a turn that spawns background subagents and finishes via a
    // task-notification wake-up never closes stdin: the process never exits, so
    // `run:done`/`status='done'` never fire and the run is stuck "running".
    let mut user_turn_ended_once = false;

    // Deferred drain-close (fixes "AbortError: Stream closed" on in-process wake
    // turns). `Some(deadline)` means a background task drained to 0 after the
    // user's turn and we are inside the grace window before closing stdin — see
    // the `background_tasks_changed` branch. Disarmed the moment a wake turn shows
    // activity; fires (closes) only if the session stays idle through the window.
    let mut drain_close_deadline: Option<tokio::time::Instant> = None;

    // True while a MAIN-thread turn is streaming (main-thread content since the
    // last `result`). A drain landing mid-turn must not arm the close — see
    // `drain_should_close_stdin`. Background subagents keep streaming after the
    // parent's `result`; they must not count (see `is_main_turn_activity`).
    let mut turn_active = false;
    // The engine's own activity for the current turn has marked the run's
    // `TurnGate` busy (once per turn): a turn the engine began by itself (a
    // Claude wake-up) holds follow-ups back like one Puppeteer started.
    let mut gate_marked = false;
    // What the webview was last told of the background tasks and the turn
    // (`bg_tasks::publish`).
    let mut bg_last: Option<super::bg_tasks::BgSnapshot> = None;

    // Watchdog: nothing may wait forever silently, and nothing is stopped or
    // answered on suspicion. Policy lives in `runs::liveness` (notices only);
    // the drain itself only tears down on definitive evidence (process exited,
    // stdout EOF, `_puppeteer_closed`).
    let mut liveness = Liveness::new(tokio::time::Instant::now());
    let mut watchdog_tick = tokio::time::interval(WATCHDOG_TICK);
    watchdog_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Armed once the session is provably over (`_puppeteer_closed`, or the sidecar
    // process exited). If stdout hasn't reached EOF by then, a descendant holds
    // it: we stop waiting and finish the run (descendants are left running —
    // they may be legitimate — and reported), instead of waiting forever.
    let mut exit_deadline: Option<tokio::time::Instant> = None;
    // The exit code the sidecar reported with `_puppeteer_closed` (codex: the
    // app-server's code; claude: whether the session loop failed).
    let mut closed_code: Option<i64> = None;
    // …and the signal, when the engine was killed by one (codex: `code` is
    // then null). Any signal the sidecar reports is a crash: it never reports
    // the one it sends itself on a normal shutdown.
    let mut closed_signal: Option<String> = None;
    // We stopped reading because the session was over but its output pipes were
    // still held open by descendants.
    let mut detached = false;
    // The sidecar reported a fatal `_puppeteer_error` that no later successful turn
    // superseded → the run ends `failed`.
    let mut unresolved_error = false;
    // Where each user turn's time goes (AC-09): one `turn_timing` record per turn.
    let mut timing = TurnTiming::new(spawn_marks);
    // An unattended turn's clock (AC-23), from the spawn: when it runs out the
    // sidecar is killed. The reason a limit stopped the turn goes out with
    // `run:done` for the native notification; a later turn that succeeds
    // (a follow-up queued meanwhile) clears it, as it clears an error.
    let mut time_limit_at = time_limit
        .map(|minutes| tokio::time::Instant::now() + std::time::Duration::from_secs(u64::from(minutes) * 60));
    let mut stop_reason: Option<String> = None;

    // Surface a watchdog message as a log line in the run (live + log + remote).
    async fn watchdog_line(
        app: &AppHandle,
        buf: &Arc<TokioMutex<String>>,
        bus: &Option<crate::remote::RemoteBus>,
        run_id: &str,
        level: &str,
        msg: &str,
    ) {
        let is_err = level == "error";
        append_log(buf, &format!("[log:{}] {}\n", level, msg)).await;
        if let Some(bus) = bus {
            bus.publish(crate::remote::RemoteRunEvent::Output {
                run_id: run_id.to_string(),
                line: msg.to_string(),
                is_stderr: is_err,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": msg, "is_stderr": is_err, "level": level }),
        );
    }

    // UX-14: show a session stopped at the quota block tier its reason live
    // (`quota_stop` already wrote it into that session's log).
    fn quota_stop_notice(app: &AppHandle, bus: &Option<crate::remote::RemoteBus>, run_id: &str, msg: &str) {
        if let Some(bus) = bus {
            bus.publish(crate::remote::RemoteRunEvent::Output {
                run_id: run_id.to_string(),
                line: msg.to_string(),
                is_stderr: false,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": msg, "is_stderr": false, "level": "warn" }),
        );
    }

    // A turn just ended: start the next follow-up waiting for it, if any
    // (`TurnGate`). True when one started.
    async fn start_queued_turn(
        app: &AppHandle,
        db: &sqlx::SqlitePool,
        registry: &RunRegistry,
        buf: &Arc<TokioMutex<String>>,
        bus: &Option<crate::remote::RemoteBus>,
        run_id: &str,
    ) -> bool {
        let (started, lost) = crate::commands::runs::start_queued_prompt(db, registry, run_id).await;
        if lost > 0 {
            let notice = crate::commands::runs::queued_prompts_lost_notice(lost);
            watchdog_line(app, buf, bus, run_id, "warn", &notice).await;
        }
        started
    }

    // Carry out the liveness decisions: notices go to the UI as a banner with a
    // stop action (plus a log line) and to the remote bus (phone, push `stuck`);
    // reminders re-alert about an open prompt.
    async fn apply_liveness(
        actions: Vec<LivenessAction>,
        app: &AppHandle,
        buf: &Arc<TokioMutex<String>>,
        bus: &Option<crate::remote::RemoteBus>,
        run_id: &str,
    ) {
        for action in actions {
            match action {
                LivenessAction::Notice(notice) => {
                    let msg = notice.message();
                    watchdog_line(app, buf, bus, run_id, "warn", &format!("⚠ {}", msg)).await;
                    if let Some(bus) = bus {
                        bus.publish(crate::remote::RemoteRunEvent::Attention {
                            run_id: run_id.to_string(),
                            key: notice.key(),
                            kind: Some(notice.kind().to_string()),
                            active: true,
                        });
                    }
                    let _ = app.emit(
                        &format!("run:attention:{}", run_id),
                        serde_json::json!({
                            "run_id": run_id, "key": notice.key(), "kind": notice.kind(),
                            "message": msg, "params": notice.params(), "active": true,
                        }),
                    );
                }
                LivenessAction::Clear { key } => {
                    if let Some(bus) = bus {
                        bus.publish(crate::remote::RemoteRunEvent::Attention {
                            run_id: run_id.to_string(),
                            key: key.clone(),
                            kind: None,
                            active: false,
                        });
                    }
                    let _ = app.emit(
                        &format!("run:attention:{}", run_id),
                        serde_json::json!({ "run_id": run_id, "key": key, "active": false }),
                    );
                }
                LivenessAction::RemindPermission { request_id } => {
                    let _ = app.emit(
                        &format!("run:permission_reminder:{}", run_id),
                        serde_json::json!({ "run_id": run_id, "request_id": request_id }),
                    );
                }
            }
        }
    }

    // Persist the buffer as the run streams (it survives a restart mid-run);
    // emit records pushed from outside (live_records).
    let mut log_file = LogFlusher::new(log_path.clone(), merge_existing_log);
    let mut live = super::live_records::LiveRecords::default();
    let mut session_tools = super::session_tool_watch::SessionToolWatch::default();
    let mut flush_tick = tokio::time::interval(std::time::Duration::from_millis(500));
    flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut routing = crate::runs::routing::record::Recorder::new(&db_pool, &run_id, &engine);
    let images_dir = super::image_assets::images_dir(&log_path, &run_id);

    loop {
        tokio::select! {
            _ = flush_tick.tick() => {
                let buf = log_buf.lock().await;
                log_file.flush(&buf);
                live.emit_new(&app, &run_id, &buf);
            }
            // Watchdog: surface long waits (notices only), and detect the one
            // definitive hang the drain can see itself — the sidecar process has
            // exited but stdout never reached EOF (an orphan still holds the pipe).
            _ = watchdog_tick.tick() => {
                let pending: Vec<(String, String)> = crate::runs::permission::pending_for(&run_id)
                    .into_iter()
                    .map(|p| (p.event.request_id, p.event.tool_name))
                    .collect();
                // Quiet notices are Claude only: codex emits nothing while a long
                // command runs.
                let actions = liveness.tick(
                    tokio::time::Instant::now(),
                    turn_active,
                    &pending,
                    engine == "claude",
                );
                apply_liveness(actions, &app, &log_buf, &remote_bus, &run_id).await;

                if exit_deadline.is_none() {
                    let exited = {
                        let mut reg = registry.lock().await;
                        reg.get_mut(&run_id)
                            .map(|h| matches!(h.child.try_wait(), Ok(Some(_))))
                            .unwrap_or(false)
                    };
                    if exited {
                        exit_deadline = Some(tokio::time::Instant::now() + SIDECAR_EXIT_GRACE);
                    }
                }
            }
            // Deferred drain-close safety net: a background task drained to 0 and no
            // wake turn started within the grace window, so the session is genuinely
            // idle — close stdin now so the process exits and the run isn't stuck
            // "running". Pends forever while unarmed so this arm never wins then.
            _ = async {
                match drain_close_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                drain_close_deadline = None;
                if drain_should_close_stdin(live_bg_tasks, user_turn_ended_once, turn_active) {
                    let mut reg = registry.lock().await;
                    // A follow-up sent in the window has not streamed yet: its
                    // turn is coming, and its own `result` closes instead.
                    if let Some(handles) = reg.get_mut(&run_id).filter(|h| !h.turn_gate.busy) {
                        handles.stdin.take();
                    }
                    drop(reg);
                    super::bg_tasks::publish(&app, &registry, &run_id, &mut bg_last).await;
                }
            }
            // The session is provably over (`_puppeteer_closed`, or the sidecar process
            // exited) yet stdout is still open: something it started inherited
            // the pipe. Nothing more can come from the session, so stop waiting
            // and finish the run. The descendants are NOT killed (they may be
            // legitimate, e.g. a dev server); they are reported with their group.
            _ = async {
                match exit_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                let pgid = registry.lock().await.get(&run_id).and_then(|h| h.pgid);
                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &detach_notice(pgid)).await;
                detached = true;
                break;
            }
            // An unattended turn ran out of time: say why, then kill the
            // sidecar; the run ends `failed` once its process is gone.
            _ = async {
                match time_limit_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                time_limit_at = None;
                let reason = crate::runs::unattended::time_reason(time_limit.unwrap_or_default());
                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &reason).await;
                unresolved_error = true;
                stop_reason = Some(reason);
                crate::runs::unattended::stop_sidecar(&registry, &run_id).await;
            }
            line = stdout_reader.next_line() => {
                match line {
                    Ok(Some(l)) => {
                        let parsed = serde_json::from_str::<Value>(&l).ok();
                        routing.observe(parsed.as_ref()).await;
                        // Tool-result images go to the run folder before the line is logged or emitted (CA-24).
                        let (l, parsed) = super::image_assets::rewrite_line(&engine, l, parsed, &images_dir);
                        let kind = parsed
                            .as_ref()
                            .and_then(|v| v.get("type"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");

                        // Liveness bookkeeping: `_puppeteer_*` lines prove the sidecar
                        // alive; anything else is the engine making progress.
                        let now = tokio::time::Instant::now();
                        let actions = match (parsed.as_ref(), kind) {
                            (Some(_), "_puppeteer_heartbeat") => liveness.on_heartbeat(now),
                            (Some(v), "_puppeteer_ready") => {
                                let heartbeat = ready_declares_heartbeat(v);
                                if !heartbeat {
                                    watchdog_line(
                                        &app, &log_buf, &remote_bus, &run_id, "info",
                                        "This session bridge doesn't report liveness; only long silences during a turn will be flagged.",
                                    )
                                    .await;
                                }
                                liveness.on_ready(now, heartbeat)
                            }
                            (Some(_), k) if k.starts_with("_puppeteer_") => liveness.on_output(now),
                            (Some(v), _) => liveness.on_engine_event(now, v),
                            (None, _) => liveness.on_output(now),
                        };
                        apply_liveness(actions, &app, &log_buf, &remote_bus, &run_id).await;
                        match (parsed.as_ref(), kind) {
                            (Some(_), "_puppeteer_error") => unresolved_error = true,
                            (Some(v), "result") if v.get("subtype").and_then(|x| x.as_str()) == Some("success") => {
                                unresolved_error = false;
                                stop_reason = None;
                            }
                            _ => {}
                        }

                        match (parsed.as_ref(), kind) {
                            // ---- control: sidecar heartbeat (liveness only) -----
                            (Some(_), "_puppeteer_heartbeat") => {}
                            // ---- control: permission request withdrawn ----------
                            // The sidecar settled a request itself (the CLI cancelled
                            // the tool, or its input channel closed so no answer could
                            // ever arrive). Drop the prompt everywhere.
                            (Some(v), "_puppeteer_permission_cancelled") => {
                                let request_id = v.get("requestId").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                                let was_pending = crate::runs::permission::resolve_pending(&run_id, &request_id);
                                // A paired phone holds the prompt too (its Inbox
                                // lists every run's): withdraw it there as well.
                                if was_pending {
                                    if let Some(bus) = &remote_bus {
                                        bus.publish(crate::remote::RemoteRunEvent::PermissionResolved {
                                            run_id: run_id.clone(),
                                            request_id: request_id.clone(),
                                        });
                                    }
                                }
                                let _ = app.emit(
                                    &format!("run:permission_resolved:{}", run_id),
                                    serde_json::json!({ "request_id": request_id }),
                                );
                                if let Some(text) = v.get("text").and_then(|x| x.as_str()) {
                                    let level = v.get("level").and_then(|x| x.as_str()).unwrap_or("info");
                                    watchdog_line(&app, &log_buf, &remote_bus, &run_id, level, text).await;
                                }
                            }
                            // ---- control: permission request --------------------
                            (Some(v), "_puppeteer_permission_request") => {
                                let session_id = session_id_arc.lock().await.clone();
                                let evt = PermissionRequestEvent {
                                    run_id: run_id.clone(),
                                    request_id: v.get("requestId").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
                                    tool_name: v.get("tool_name").and_then(|x| x.as_str()).unwrap_or("tool").to_string(),
                                    tool_input: v.get("tool_input").cloned().unwrap_or(Value::Null),
                                    session_id,
                                    cwd: Some(project_path.clone()),
                                    title: v.get("title").and_then(|x| x.as_str()).map(str::to_string),
                                    description: v.get("description").and_then(|x| x.as_str()).map(str::to_string),
                                    display_name: v.get("display_name").and_then(|x| x.as_str()).map(str::to_string),
                                    engine: (!engine.is_empty()).then(|| engine.clone()),
                                    model: crate::runs::permission::model_of(last_model.as_deref()),
                                    agent: crate::runs::permission::agent_of(&engine, v),
                                    requested_at: Some(chrono::Utc::now()),
                                    ..Default::default()
                                };
                                // Remember it until answered — BEFORE anything can see
                                // it: the emit below is lost if no webview listener is
                                // attached now (a re-attached one recovers it from
                                // this store), and an answer that races in from a phone
                                // must find it pending or it is refused.
                                crate::runs::permission::track_pending(evt.clone());
                                // Remote tap: forward the permission_request with full
                                // context so a Controller can decide (FR-006/BR-007).
                                // Conductor workers use the SAME flow as any session:
                                // the request surfaces in the standard permission drawer
                                // (shown in the Conductor tab for worker runs), with the
                                // per-project "always allow/deny" list applying as usual.
                                if let Some(bus) = &remote_bus {
                                    bus.publish(crate::remote::RemoteRunEvent::PermissionRequest {
                                        run_id: run_id.clone(),
                                        request_id: evt.request_id.clone(),
                                        tool: evt.tool_name.clone(),
                                        input: evt.tool_input.clone(),
                                        cwd: evt.cwd.clone(),
                                        once_only: false,
                                    });
                                }
                                let _ = app.emit(&format!("run:permission_request:{}", run_id), evt);
                            }
                            // ---- control: diagnostic log (codex tracing / notes) -
                            // Carries a level so the UI renders it calmly, not as a
                            // system error. Only `error` level counts as stderr.
                            (Some(v), "_puppeteer_log") => {
                                let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let level = v.get("level").and_then(|x| x.as_str()).unwrap_or("info").to_string();
                                let is_err = level == "error";
                                append_log(&log_buf, &format!("[log:{}] {}\n", level, text)).await;
                                if let Some(bus) = &remote_bus {
                                    bus.publish(crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: text.clone(),
                                        is_stderr: is_err,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": text, "is_stderr": is_err, "level": level }),
                                );
                            }
                            // ---- control: sidecar stderr / errors ---------------
                            (Some(v), "_puppeteer_stderr") | (Some(v), "_puppeteer_error") => {
                                let text = v.get("text").or_else(|| v.get("error"))
                                    .and_then(|x| x.as_str()).unwrap_or("").to_string();
                                append_log(&log_buf, &format!("[stderr] {}\n", text)).await;
                                if let Some(bus) = &remote_bus {
                                    bus.publish(crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: text.clone(),
                                        is_stderr: true,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": text, "is_stderr": true, "level": "error" }),
                                );
                            }
                            // ---- control: structured /usage snapshot ------------
                            // Real claude.ai plan rate-limit utilization + reset
                            // windows from the live session. Persisted as the
                            // latest-known plan-usage state and broadcast so the
                            // budget badge / settings panel refresh.
                            (Some(v), "_puppeteer_usage") => {
                                if let Some(usage) = v.get("usage") {
                                    // Codex sidecar tags its snapshot `provider:"codex"`
                                    // and carries `rate_limits` directly; route it to
                                    // the separate Codex plan-usage state.
                                    let is_codex = usage.get("provider").and_then(|p| p.as_str()) == Some("codex");
                                    let persisted = if is_codex {
                                        if let Some(rl) = usage.get("rate_limits") {
                                            crate::commands::codex_sessions::persist_codex_plan_usage(&db_pool, &codex_plan_usage_key, rl).await
                                        } else {
                                            false
                                        }
                                    } else {
                                        let origin = crate::runs::plan_usage_order::Origin::now("run", Some(&run_id));
                                        persist_plan_usage(&db_pool, &plan_usage_key, usage, &origin).await
                                    };
                                    if persisted {
                                        // `provider` tells the usage rings which rows to re-read.
                                        let provider = is_codex.then_some("codex");
                                        let _ = app.emit("plan_usage_updated", serde_json::json!({ "run_id": run_id, "provider": provider }));
                                        // Fresh Claude plan utilization → re-balance the default account.
                                        if !is_codex {
                                            crate::commands::claude_accounts::request_balance_eval(&app);
                                        }
                                        let (quota_engine, quota_account) = if is_codex {
                                            ("codex", codex_account_id.as_deref())
                                        } else {
                                            (engine.as_str(), quota_account_id.as_deref())
                                        };
                                        crate::runs::quota_stop::on_plan_snapshot(
                                            &registry, &db_pool, quota_engine, quota_account,
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
                                }
                            }
                            // ---- control: Codex thread now carries its framing ----
                            // (thread/start developer instructions, or a one-time
                            // <session-framing> seed on a resumed turn). Persisted so
                            // later resumes don't seed it again.
                            (Some(_), "_puppeteer_framing_seeded") => {
                                crate::conductor::commands::mark_framing_seeded(&db_pool, &run_id).await;
                            }
                            // ---- control: context-window makeup (AC-08) --------
                            // A measurement for later analysis, not shown: one
                            // line in the run log and tracing, no UI or remote emit.
                            (Some(v), "_puppeteer_context_usage") => {
                                let record = context_usage_record(v, &engine);
                                tracing::info!(target: "puppeteer::context_usage", run_id = %run_id, usage = %record);
                                append_log(&log_buf, &format!("{}\n", record)).await;
                            }
                            // ---- control: the engine took a steer --------------
                            // Logged now, not when sent: a steer it refused (no
                            // turn to steer) must not read as delivered.
                            (Some(v), "_puppeteer_steered") => {
                                append_log(&log_buf, &crate::commands::runs::steered_log_line(v)).await;
                            }
                            // ---- control: an unattended turn hit its model-call limit
                            // (AC-23). The engine ended the turn itself; the run
                            // ends `failed` and is not resumed.
                            (Some(v), "_puppeteer_limit_reached") => {
                                let limit = v.get("limit").and_then(|x| x.as_u64()).unwrap_or_default();
                                let reason = crate::runs::unattended::turns_reason(limit);
                                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &reason).await;
                                unresolved_error = true;
                                stop_reason = Some(reason);
                            }
                            // ---- control: a prompt never became a turn ----------
                            // (Codex refused turn/start; the error came before it.)
                            // No `result` follows, so the next follow-up starts here.
                            (Some(_), "_puppeteer_turn_failed") => {
                                // A Stop waiting for this turn ends the session.
                                let stopping = registry.lock().await.get_mut(&run_id).is_some_and(|h| {
                                    let stopping = h.turn_gate.stop_turn_ended();
                                    if stopping {
                                        h.stdin.take();
                                    }
                                    stopping
                                });
                                if !stopping {
                                    start_queued_turn(&app, &db_pool, &registry, &log_buf, &remote_bus, &run_id).await;
                                }
                            }
                            // ---- control: lifecycle (swallow) -------------------
                            (Some(_), "_puppeteer_ready") => timing.on_ready(now.into_std()),
                            (Some(_), "_puppeteer_done") => {}
                            // The ceiling hook's report: for the routing recorder only.
                            (Some(_), "_puppeteer_routing_clamp") => {}
                            // An MCP server Puppeteer does not manage was blocked.
                            (Some(v), "_puppeteer_mcp_blocked") => crate::runs::mcp_blocked::on_blocked(&app, &run_id, v),
                            // The session is torn down for good (finished, or the
                            // engine died). Release stdin so the sidecar can exit,
                            // and make sure it does: a sidecar lingering here would
                            // keep the run "running" and silently swallow follow-ups.
                            (Some(v), "_puppeteer_closed") => {
                                closed_code = v.get("code").and_then(|c| c.as_i64());
                                closed_signal = v
                                    .get("signal")
                                    .and_then(|c| c.as_str())
                                    .map(str::to_string);
                                let mut reg = registry.lock().await;
                                if let Some(handles) = reg.get_mut(&run_id) {
                                    handles.stdin.take();
                                }
                                drop(reg);
                                exit_deadline.get_or_insert(tokio::time::Instant::now() + SIDECAR_EXIT_GRACE);
                            }
                            // ---- raw stream-json SDK message --------------------
                            (Some(v), _) => {
                                // Partial-message deltas are UI-only: the complete
                                // `assistant` message that follows carries the same
                                // text, so persisting (or forwarding) every delta would
                                // only bloat the log and the remote stream. So would
                                // the thinking-size estimates (`noise_events`).
                                let is_delta = is_partial_delta(v) || super::noise_events::is_thinking_tokens(v);
                                if !is_delta {
                                    append_log(&log_buf, &format!("{}\n", l)).await;
                                }
                                capture_session_id(&session_id_arc, &db_pool, &run_id, v).await;
                                timing.on_event(now.into_std(), v);
                                // Track the active model from the init event so it
                                // can be stamped onto the usage row at turn end.
                                if v.get("type").and_then(|x| x.as_str()) == Some("system")
                                    && v.get("subtype").and_then(|x| x.as_str()) == Some("init")
                                {
                                    if let Some(m) = v.get("model").and_then(|x| x.as_str()) {
                                        last_model = Some(m.to_string());
                                    }
                                    cli_version = v
                                        .get("claude_code_version")
                                        .and_then(|x| x.as_str())
                                        .map(str::to_string);
                                    results_in_process = 0;
                                    // A conductor's turn is live: a worker finishing now
                                    // defers its wake until this turn's `result`.
                                    if let Some(cst) = app.try_state::<crate::conductor::ConductorState>() {
                                        cst.turn_started(&run_id);
                                    }
                                    let origin = crate::runs::plan_usage_order::Origin::now("run_init", Some(&run_id));
                                    if persist_plan_init_rate_limits(&db_pool, &plan_usage_key, v, &origin).await {
                                        let _ = app.emit(
                                            "plan_usage_updated",
                                            serde_json::json!({ "run_id": run_id }),
                                        );
                                        crate::commands::claude_accounts::request_balance_eval(&app);
                                        crate::runs::quota_stop::on_plan_snapshot(
                                            &registry, &db_pool, &engine, quota_account_id.as_deref(),
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
                                }
                                if v.get("type").and_then(|x| x.as_str()) == Some("rate_limit_event")
                                    && persist_plan_rate_limit_event(
                                        &db_pool, &plan_usage_key, v,
                                        &crate::runs::plan_usage_order::Origin::now("run_event", Some(&run_id)),
                                    )
                                    .await
                                {
                                    let _ = app.emit(
                                        "plan_usage_updated",
                                        serde_json::json!({ "run_id": run_id }),
                                    );
                                    crate::commands::claude_accounts::request_balance_eval(&app);
                                    crate::runs::quota_stop::on_plan_snapshot(
                                        &registry, &db_pool, &engine, quota_account_id.as_deref(),
                                        |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                    )
                                    .await;
                                }
                                // Keep the live background-task count current: its
                                // `tasks` array is the full set the CLI still has
                                // running, so we gate the turn-end stdin close on it.
                                // Passive `ambient` watchers are skipped: they would
                                // hold stdin open for the whole process life.
                                if v.get("type").and_then(|x| x.as_str()) == Some("system")
                                    && v.get("subtype").and_then(|x| x.as_str())
                                        == Some("background_tasks_changed")
                                {
                                    if let Some(tasks) = v.get("tasks") {
                                        live_bg_tasks = count_blocking_bg_tasks(tasks);
                                        if let Some(handles) = registry.lock().await.get_mut(&run_id) {
                                            let next = super::bg_tasks::blocking_tasks(tasks);
                                            handles.turn_gate.bg_tasks = super::bg_tasks::merge_started(&handles.turn_gate.bg_tasks, next, &chrono::Utc::now().to_rfc3339());
                                        }
                                    }
                                    // A `background_tasks_changed` that drains the last
                                    // task must EVENTUALLY close stdin (otherwise the
                                    // process never exits and the run is stuck "running"),
                                    // but it must NOT close it immediately: the CLI reacts
                                    // to a task finishing by WAKING the session in-process
                                    // for a fresh turn, and that drain event usually
                                    // arrives just BEFORE the wake turn starts. Closing on
                                    // it tears down the permission channel for the wake
                                    // turn, so every tool needing approval there fails with
                                    // "AbortError: Stream closed".
                                    //
                                    // So we DEFER: arm a short grace deadline instead of
                                    // closing. If a wake turn starts (any assistant/init/
                                    // stream activity) we disarm it below and let the wake
                                    // turn's own `result` close stdin via
                                    // `result_should_close_stdin`. If nothing comes (the
                                    // session is genuinely idle — the drain arrived after
                                    // the wake turn's result), the timer fires and closes.
                                    if drain_should_close_stdin(live_bg_tasks, user_turn_ended_once, turn_active) {
                                        drain_close_deadline =
                                            Some(tokio::time::Instant::now() + DRAIN_CLOSE_GRACE);
                                    } else {
                                        // Count went back up (a new task spawned) — cancel
                                        // any pending deferred close; the new work will
                                        // re-arm when it drains.
                                        drain_close_deadline = None;
                                    }
                                    super::bg_tasks::publish(&app, &registry, &run_id, &mut bg_last).await;
                                }
                                // Any wake-turn activity cancels a pending deferred
                                // drain-close: the turn is live, so its own `result` will
                                // close stdin once its tasks drain. Closing mid-turn here
                                // is exactly what caused "AbortError: Stream closed".
                                if is_wake_activity(v) {
                                    drain_close_deadline = None;
                                }
                                if is_main_turn_activity(v) {
                                    turn_active = true;
                                    // Not `system/init`: Codex sends it at start-up,
                                    // before any turn.
                                    if !gate_marked && v.get("type").and_then(|x| x.as_str()) != Some("system") {
                                        gate_marked = true;
                                        if let Some(handles) = registry.lock().await.get_mut(&run_id) {
                                            handles.turn_gate.busy = true;
                                        }
                                        super::bg_tasks::publish(&app, &registry, &run_id, &mut bg_last).await;
                                        // A worker's idle report no longer covers it (BG-04).
                                        if app.try_state::<crate::conductor::ConductorState>().is_some_and(|c| c.is_tracked_worker(&run_id)) {
                                            crate::conductor::idle::turn_began(&run_id);
                                        }
                                    }
                                }
                                // End the turn: closing stdin makes the sidecar's
                                // input stream close, the query finish, and the
                                // process exit so `run:done` can fire. Follow-ups
                                // continue via resume_run.
                                if v.get("type").and_then(|x| x.as_str()) == Some("result") {
                                    let usage_recorded = capture_usage(
                                        &db_pool, &run_id, &project_id, &project_name,
                                        &engine, last_model.as_deref(), cli_version.as_deref(),
                                        results_in_process, v,
                                    )
                                    .await;
                                    results_in_process += 1;
                                    if usage_recorded {
                                        let _ = app.emit(
                                            "budget_status_updated",
                                            serde_json::json!({ "run_id": run_id }),
                                        );
                                    }
                                    crate::runs::auto_title::refresh_later(&app, &db_pool, &run_id);
                                    // …but ONLY when this result truly ends the
                                    // session's work. Two cases must NOT close it,
                                    // or the permission channel dies mid-turn and
                                    // tools fail with "AbortError: Stream closed":
                                    //   1. a `result` the user never asked for (a
                                    //      resumed session's leftover background
                                    //      task) — see `result_ends_user_turn`;
                                    //   2. a `result` emitted while background tasks
                                    //      are still running — the CLI keeps the
                                    //      session alive and wakes it in-process
                                    //      when a task finishes.
                                    // The run stays "running" until the last task
                                    // drains; follow-ups then go to this same live
                                    // sidecar rather than a resume.
                                    turn_active = false;
                                    gate_marked = false;
                                    if result_ends_user_turn(v) {
                                        user_turn_ended_once = true;
                                        // Taken before a queued follow-up goes out
                                        // below and marks its own prompt.
                                        let prompt_at = registry
                                            .lock()
                                            .await
                                            .get_mut(&run_id)
                                            .and_then(|h| h.turn_gate.prompt_at.take());
                                        let record = timing.finish(now.into_std(), prompt_at, &engine);
                                        tracing::info!(target: "puppeteer::turn_timing", run_id = %run_id, timing = %record);
                                        append_log(&log_buf, &format!("{}\n", record)).await;
                                    } else {
                                        timing.skip_turn();
                                    }
                                    // A Stop waited for this turn to end (AC-13):
                                    // close the session, start nothing queued.
                                    let stopping = registry
                                        .lock()
                                        .await
                                        .get_mut(&run_id)
                                        .is_some_and(|h| h.turn_gate.stop_turn_ended());
                                    // A follow-up sent during this turn starts now,
                                    // as a turn of its own: keep the session open.
                                    // Not on a leftover task's `result` landing
                                    // before the user's turn ended: that turn is
                                    // still running.
                                    if user_turn_ended_once {
                                        if let Some(handles) = registry.lock().await.get_mut(&run_id) {
                                            handles.turn_gate.turn_ended_at = Some(chrono::Utc::now().to_rfc3339());
                                        }
                                    }
                                    let next_turn = !stopping
                                        && user_turn_ended_once
                                        && start_queued_turn(&app, &db_pool, &registry, &log_buf, &remote_bus, &run_id).await;
                                    let closing = stopping
                                        || (!next_turn && result_should_close_stdin(v, live_bg_tasks, user_turn_ended_once));
                                    if closing {
                                        let mut reg = registry.lock().await;
                                        if let Some(handles) = reg.get_mut(&run_id) {
                                            handles.stdin.take();
                                        }
                                    } else if !next_turn
                                        && crate::runs::account_switch::stop_if_switched(&db_pool, &registry, &run_id).await
                                            == crate::runs::account_switch::SwitchOutcome::Restarted
                                    {
                                        // Switched to another account during the turn (RT-04):
                                        // the sidecar is stopped; the next message resumes.
                                    } else if let Some(cst) = app.try_state::<crate::conductor::ConductorState>() {
                                        // A conductor's turn ended but its sidecar stays
                                        // alive (e.g. a backgrounded Bash), so `run:done`
                                        // won't fire. Signal the turn end on the wake
                                        // channel so a wake a worker deferred meanwhile is
                                        // delivered to the live sidecar instead of lost.
                                        // (When stdin closes, `run:done` covers it.)
                                        // A worker's turn ended the same way (BG-04): its
                                        // conductor is woken now, not at the exit. Not when a
                                        // queued follow-up already began its next turn, nor on
                                        // a leftover result before its own turn ended.
                                        let worker_idle = !next_turn && user_turn_ended_once && cst.is_tracked_worker(&run_id);
                                        if worker_idle {
                                            // The nudge reads the worker's reply from its log file.
                                            log_file.flush(&log_buf.lock().await);
                                            cst.notify_worker_turn_ended(run_id.clone());
                                        } else if cst.session(&run_id).is_some() {
                                            cst.notify_run_finished(run_id.clone());
                                        }
                                    }
                                    super::bg_tasks::publish(&app, &registry, &run_id, &mut bg_last).await;
                                    // This turn's usage is now recorded. Re-check
                                    // the global budget; if it tipped over, tell
                                    // the UI to lock the composer so the next turn
                                    // (resume / follow-up) can't be started.
                                    if let Ok(status) =
                                        crate::commands::stats::guard_status(&db_pool, &engine, quota_account_id.as_deref()).await
                                    {
                                        if status.is_over {
                                            let _ = app.emit(
                                                &format!("run:budget_exceeded:{}", run_id),
                                                serde_json::json!({
                                                    "run_id": run_id,
                                                    "source": status.source,
                                                    "percent": status.percent,
                                                }),
                                            );
                                        }
                                        // Opt-in: also stop the sessions still running on
                                        // this quota. This one is spared when its session
                                        // is closing anyway: its turn has just ended.
                                        crate::runs::quota_stop::on_guard_status(
                                            &registry, &db_pool, &engine, quota_account_id.as_deref(), &status,
                                            closing.then_some(run_id.as_str()),
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
                                }
                                if let Some(bus) = remote_bus.as_ref().filter(|_| !is_delta) {
                                    bus.publish(crate::remote::RemoteRunEvent::Event {
                                        run_id: run_id.clone(),
                                        event: v.clone(),
                                    });
                                }
                                super::live_records::emit_prompts(&app, &run_id);
                                let _ = app.emit(&format!("run:event:{}", run_id), v.clone());
                                if let Some(m) = super::step_marks::step_mark(v, chrono::Utc::now().timestamp_millis()) {
                                    append_log(&log_buf, &format!("{}\n", m)).await;
                                    let _ = app.emit(&format!("run:event:{}", run_id), m);
                                }
                                if session_tools.lists_changed(v) {
                                    if let Some(bus) = &remote_bus {
                                        bus.publish(crate::remote::RemoteRunEvent::ListsChanged);
                                    }
                                }
                            }
                            // ---- non-JSON line (rare) ---------------------------
                            (None, _) => {
                                append_log(&log_buf, &format!("{}\n", l)).await;
                                if let Some(bus) = &remote_bus {
                                    bus.publish(crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: l.clone(),
                                        is_stderr: false,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": l, "is_stderr": false }),
                                );
                            }
                        }
                    }
                    _ => break,
                }
            }
            line = stderr_reader.next_line() => {
                if let Ok(Some(l)) = line {
                    let actions = liveness.on_output(tokio::time::Instant::now());
                    apply_liveness(actions, &app, &log_buf, &remote_bus, &run_id).await;
                    append_log(&log_buf, &format!("[stderr] {}\n", l)).await;
                    if let Some(bus) = &remote_bus {
                        bus.publish(crate::remote::RemoteRunEvent::Output {
                            run_id: run_id.clone(),
                            line: l.clone(),
                            is_stderr: true,
                        });
                    }
                    let _ = app.emit(
                        &format!("run:output:{}", run_id),
                        serde_json::json!({ "run_id": run_id, "line": l, "is_stderr": true }),
                    );
                }
            }
        }
    }

    routing.close().await;
    routing.hold_if_failed(&app);
    // Drain any trailing stderr after stdout closed — bounded: a descendant may
    // hold stderr open long after the session ended. (Skipped when we already
    // stopped waiting on the pipes.)
    let (trailing, stderr_complete) = if detached {
        (Vec::new(), true)
    } else {
        drain_trailing_lines(&mut stderr_reader, SIDECAR_EXIT_GRACE).await
    };
    if !stderr_complete {
        let pgid = registry.lock().await.get(&run_id).and_then(|h| h.pgid);
        watchdog_line(
            &app,
            &log_buf,
            &remote_bus,
            &run_id,
            "warn",
            &detach_notice(pgid),
        )
        .await;
    }
    // Stop reading for good: from here on nothing is emitted for this run except
    // its `run:done` below.
    drop(stdout_reader);
    drop(stderr_reader);
    for l in trailing {
        append_log(&log_buf, &format!("[stderr] {}\n", l)).await;
        if let Some(bus) = &remote_bus {
            bus.publish(crate::remote::RemoteRunEvent::Output {
                run_id: run_id.clone(),
                line: l.clone(),
                is_stderr: true,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": l, "is_stderr": true }),
        );
    }

    // Follow-ups still waiting for a turn can never start now: say so.
    let lost = registry
        .lock()
        .await
        .get_mut(&run_id)
        .map(|h| std::mem::take(&mut h.turn_gate.queued).len())
        .unwrap_or(0);
    if lost > 0 {
        let notice = crate::commands::runs::queued_prompts_lost_notice(lost);
        watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &notice).await;
    }

    // Final persist + live records, before `run:done`.
    {
        let buf = log_buf.lock().await;
        log_file.flush(&buf);
        live.emit_new(&app, &run_id, &buf);
    }

    // The sidecar is gone, so any request it was blocked on can never be answered.
    crate::runs::permission::clear_pending(&run_id);

    // How the sidecar process ended. stdout EOF usually lands just before the
    // exit, so poll briefly — without holding the registry lock across the wait.
    let mut exit_status: Option<std::process::ExitStatus> = None;
    for _ in 0..60 {
        let polled = {
            let mut reg = registry.lock().await;
            match reg.get_mut(&run_id) {
                Some(h) => h.child.try_wait().ok().flatten().map(Some),
                None => Some(None), // cancelled: removed by cancel_run
            }
        };
        if let Some(status) = polled {
            exit_status = status;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // Hold the registry lock until `run:done` is emitted. A resume (e.g. a
    // conductor `session_send` that sees the DB status flip) needs this lock to
    // register the next turn, so its `run:activated` can never overtake this
    // turn's `run:done` — otherwise the webview applies them out of order and
    // shows the live worker as finished.
    let mut reg = registry.lock().await;
    // Cancelled iff the entry was already removed by cancel_run, or a Stop
    // ended the session by interrupting its turn.
    let was_cancelled = reg.remove(&run_id).is_none_or(|h| h.turn_gate.stopping);
    let final_status = final_run_status(
        was_cancelled,
        unresolved_error,
        closed_code,
        closed_signal.as_deref(),
        exit_status,
    );
    let finished_at = chrono::Utc::now().to_rfc3339();
    // A turn finishing is not user activity, so it must not float the run in
    // History. last_activity_at is only pinned to the run's existing sort key
    // (old row values) so the new finished_at can't take over the COALESCE.
    let _ = sqlx::query(
        "UPDATE runs SET status = ?, finished_at = ?, \
         last_activity_at = COALESCE(last_activity_at, finished_at, started_at, created_at, ?), \
         output_path = ? WHERE id = ?",
    )
    .bind(final_status)
    .bind(&finished_at)
    .bind(&finished_at)
    .bind(log_path.to_string_lossy().as_ref())
    .bind(&run_id)
    .execute(&db_pool)
    .await;

    // Read from the DB, not memory: a quota stop's registry entry may already
    // be gone (`stop_local_sidecar`), while its `end_reason` was written first.
    let (role, end_reason): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT role, end_reason FROM runs WHERE id = ?")
            .bind(&run_id)
            .fetch_optional(&db_pool)
            .await
            .map_err(|e| tracing::warn!(event = "run_done_meta_failed", run_id = %run_id, error = %e))
            .ok()
            .flatten()
            .unwrap_or_default();
    if let Some(bus) = &remote_bus {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.clone(),
            status: final_status.to_string(),
            worker: role.as_deref() == Some("worker"),
            end_reason: end_reason.clone(),
        });
    }
    let mut done = serde_json::json!({ "run_id": run_id, "status": final_status });
    if let Some(reason) = stop_reason {
        done["reason"] = Value::String(reason);
    }
    if let Some(end_reason) = end_reason {
        done["end_reason"] = Value::String(end_reason);
    }
    let _ = app.emit(&format!("run:done:{}", run_id), done);
    drop(reg);

    // Close the conductor control loop: hand this finished run's id to the
    // conductor wake consumer (a channel send, never a direct resume). If the run
    // is a worker, the consumer auto-resumes its idle conductor so it reads the
    // result and continues without the human having to prod it; if the run is
    // itself a conductor, the consumer frees its auto-wake slot. The channel hop
    // keeps this drain future independent of `resume_run` (which spawns another
    // drain), which would otherwise make the drain's auto-traits cyclic.
    if let Some(cst) = app.try_state::<crate::conductor::ConductorState>() {
        cst.notify_run_finished(run_id.clone());
    }

    // The turn's log is final: make it findable from other sessions.
    crate::commands::session_search::refresh_run(&db_pool, &run_id).await;
}

/// Grace window after a background task drains to 0 before the deferred
/// drain-close fires. Long enough for the CLI's in-process wake-up turn to start
/// emitting (which disarms the close), short enough that a genuinely idle session
/// still finishes promptly. Biased generous: closing late only delays `run:done`
/// by this much, while closing early reintroduces "AbortError: Stream closed".
const DRAIN_CLOSE_GRACE: std::time::Duration = std::time::Duration::from_millis(3000);

/// Read whatever is left on a pipe after the session ended, but give up after
/// `grace`: a descendant that inherited the pipe can hold it open indefinitely.
/// Returns the lines read and whether EOF was reached.
async fn drain_trailing_lines<R>(
    reader: &mut tokio::io::Lines<R>,
    grace: std::time::Duration,
) -> (Vec<String>, bool)
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let mut lines = Vec::new();
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        match tokio::time::timeout_at(deadline, reader.next_line()).await {
            Ok(Ok(Some(l))) => lines.push(l),
            Ok(_) => return (lines, true),
            Err(_) => return (lines, false),
        }
    }
}

/// Is any process of group `pgid` still alive (signal 0 = existence check)?
fn process_group_alive(pgid: u32) -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::killpg(pgid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pgid;
        false
    }
}

/// Visible notice, always emitted when we stop waiting on pipes some process
/// still holds open after the session ended. Those processes are left running
/// (never killed on this path). When the session's original process group is
/// still alive the notice names it so the user can stop it; otherwise the holder
/// left the group (e.g. `setsid()`) and can't be addressed by it.
fn detach_notice(pgid: Option<u32>) -> String {
    match pgid.filter(|g| process_group_alive(*g)) {
        Some(pgid) => format!(
            "⚠ The session has ended, but process(es) it started are still running (process group {pgid}) and kept its output open. They were left running and are listed under Background processes, where you can stop them (or run `kill -TERM -{pgid}`)."
        ),
        None => "⚠ The session has ended, but a process it started (outside its process group) is still holding its output open. Puppeteer stopped waiting for it and left it running; it is listed under Background processes.".to_string(),
    }
}

/// Final status of a run whose sidecar is gone. `cancelled` wins (the user
/// stopped it); otherwise `failed` when the session ended on an unresolved
/// `_puppeteer_error`, reported a non-zero code or a signal with `_puppeteer_closed`, or
/// the process exited unsuccessfully. An unknown exit status (not reaped yet,
/// or left running when we stopped waiting) counts as success.
fn final_run_status(
    was_cancelled: bool,
    unresolved_error: bool,
    closed_code: Option<i64>,
    closed_signal: Option<&str>,
    exit_status: Option<std::process::ExitStatus>,
) -> &'static str {
    if was_cancelled {
        return "cancelled";
    }
    let bad_close = closed_code.is_some_and(|c| c != 0) || closed_signal.is_some();
    let bad_exit = exit_status.is_some_and(|s| !s.success());
    if unresolved_error || bad_close || bad_exit {
        "failed"
    } else {
        "done"
    }
}

/// A sidecar's `_puppeteer_context_usage` as the run log's `context_usage`
/// line: the same fields, tagged with the run's engine.
fn context_usage_record(event: &Value, engine: &str) -> Value {
    let mut record = serde_json::Map::new();
    record.insert("type".into(), Value::from("context_usage"));
    record.insert("engine".into(), Value::from(engine));
    if let Some(fields) = event.as_object() {
        for (key, value) in fields {
            if key != "type" && key != "engine" {
                record.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(record)
}

/// Does this `_puppeteer_ready` declare the sidecar's liveness heartbeat?
fn ready_declares_heartbeat(ready: &Value) -> bool {
    ready
        .pointer("/capabilities/heartbeat_ms")
        .and_then(|v| v.as_u64())
        .is_some_and(|ms| ms > 0)
}

/// Is this raw SDK message the MAIN thread's turn making progress? Unlike
/// [`is_wake_activity`], messages of subagents (`parent_tool_use_id` set) don't
/// count: background subagents keep streaming after the parent turn's `result`
/// (seen in real logs), and treating that as an active turn would block the
/// drain-close forever and flag a finished turn as "quiet".
fn is_main_turn_activity(value: &Value) -> bool {
    let main_thread = matches!(value.get("parent_tool_use_id"), None | Some(Value::Null));
    match value.get("type").and_then(|t| t.as_str()) {
        Some("assistant") | Some("user") | Some("stream_event") => main_thread,
        Some("system") => value.get("subtype").and_then(|s| s.as_str()) == Some("init"),
        _ => false,
    }
}

/// Is this raw SDK message a partial-message delta (`includePartialMessages`)?
fn is_partial_delta(value: &Value) -> bool {
    value.get("type").and_then(|t| t.as_str()) == Some("stream_event")
}

/// Does this raw SDK stream message mean a (wake-up) turn is actively running?
/// Used to disarm a pending deferred drain-close: once the CLI has started a turn,
/// its own `result` is what should close stdin — not the drain event that preceded
/// it. Only `system/init` counts among system messages; `background_tasks_changed`
/// (also `type: system`) is the drain signal itself and must not disarm.
fn is_wake_activity(value: &Value) -> bool {
    match value.get("type").and_then(|t| t.as_str()) {
        Some("assistant") | Some("user") | Some("stream_event") => true,
        Some("system") => {
            value.get("subtype").and_then(|s| s.as_str()) == Some("init")
        }
        _ => false,
    }
}

/// Does this `result` event close the turn the user started?
///
/// A user turn ends with a plain `result` (no `origin`). But the CLI also runs
/// turns nobody typed a prompt for — a background task that outlived the
/// previous session, a scheduled wake-up — and those emit their own `result`,
/// tagged with `origin: { kind: … }`. On a resume these land BEFORE the user's
/// real turn even starts, so treating them as "turn over" closes the sidecar's
/// stdin too early: the SDK then ends the CLI's input stream and every
/// subsequent permission request dies instantly with "AbortError: Stream
/// closed", leaving the turn running but unable to ask for approval.
///
/// Only origin-less results end the user's turn; the rest are pass-through.
fn result_ends_user_turn(value: &Value) -> bool {
    match value.get("origin") {
        None | Some(Value::Null) => true,
        Some(_) => false,
    }
}

/// How many of a `background_tasks_changed` event's `tasks` should keep stdin
/// open. `ambient: true` tasks (e.g. the artifact watcher the CLI auto-arms on
/// publish) watch passively for the whole process life and never wake the
/// session for a new turn, so counting them would keep the run "running" forever.
fn count_blocking_bg_tasks(tasks: &Value) -> usize {
    tasks.as_array().map_or(0, |t| {
        t.iter()
            .filter(|task| task.get("ambient").and_then(Value::as_bool) != Some(true))
            .count()
    })
}

/// Should this `result` cause the drain to close the sidecar's stdin (ending the
/// turn and letting the process exit)?
///
/// A live background task always keeps stdin open: the CLI will wake the session
/// in-process when it finishes, and closing stdin would kill that wake-up turn's
/// permission channel. With no tasks left, stdin closes when EITHER:
///   • this `result` ends the user's own turn (origin-less); or
///   • the user's turn already ended earlier in this sidecar (`user_turn_ended`)
///     and this is the origin-tagged `task-notification` result that fires once
///     the last background task the turn spawned drains — the true end of work.
/// The `user_turn_ended` guard is what stops a spurious leftover task-notification
/// result (arriving BEFORE the user's turn on resume) from closing stdin early.
fn result_should_close_stdin(value: &Value, live_bg_tasks: usize, user_turn_ended: bool) -> bool {
    if live_bg_tasks != 0 {
        return false;
    }
    result_ends_user_turn(value) || user_turn_ended
}

/// Is a `background_tasks_changed` draining to an empty set eligible to (eventually)
/// close stdin? Same shape as `result_should_close_stdin` minus the `result` check,
/// for the case where the count reaches 0 via a `background_tasks_changed` event.
///
/// NOTE: a `true` here no longer closes stdin immediately — the caller ARMS a
/// [`DRAIN_CLOSE_GRACE`] deadline instead, because the drain event usually lands
/// just before the CLI's in-process wake-up turn and closing now would kill that
/// turn's permission channel ("AbortError: Stream closed"). The deadline is
/// disarmed by [`is_wake_activity`] if a wake turn starts, and only fires (closes)
/// if the session stays idle. The `user_turn_ended` guard still stops a spurious
/// leftover task draining on resume (before the real turn runs) from arming at all.
///
/// `turn_active` (a turn has streamed content since the last `result`) also
/// blocks it: `user_turn_ended` stays true for the sidecar's whole life, so a
/// task draining in the MIDDLE of a later follow-up turn — e.g. a backgrounded
/// apply finishing while a foreground poll loop is still running — would
/// otherwise close stdin mid-turn. The next tool needing approval then hangs
/// with no prompt ever shown. That turn's own `result` closes instead.
fn drain_should_close_stdin(
    live_bg_tasks: usize,
    user_turn_ended: bool,
    turn_active: bool,
) -> bool {
    live_bg_tasks == 0 && user_turn_ended && !turn_active
}

async fn capture_session_id(
    session_id_arc: &Arc<TokioMutex<Option<String>>>,
    db_pool: &sqlx::SqlitePool,
    run_id: &str,
    value: &Value,
) {
    if value.get("type").and_then(|v| v.as_str()) != Some("system") {
        return;
    }
    if value.get("subtype").and_then(|v| v.as_str()) != Some("init") {
        return;
    }
    let Some(sid) = value.get("session_id").and_then(|v| v.as_str()) else {
        return;
    };
    let sid = sid.to_string();
    {
        let mut g = session_id_arc.lock().await;
        if g.as_deref() == Some(sid.as_str()) {
            return;
        }
        *g = Some(sid.clone());
    }
    let _ = sqlx::query("UPDATE runs SET session_id = ? WHERE id = ?")
        .bind(&sid)
        .bind(run_id)
        .execute(db_pool)
        .await;
}

/// Persist the latest structured `/usage` snapshot (claude.ai plan rate-limit
/// utilization + real per-account reset windows) into the `settings` KV under
/// `plan_usage`, as a normalized JSON blob stamped with the capture time. We
/// store only the fields the UI needs so we're insulated from churn in the
/// experimental SDK response shape.
pub(crate) async fn persist_plan_usage(
    db_pool: &sqlx::SqlitePool,
    key: &str,
    usage: &Value,
    origin: &crate::runs::plan_usage_order::Origin<'_>,
) -> bool {
    if !usage
        .get("rate_limits_available")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return false;
    }
    let limits = usage.get("rate_limits");
    if !limits.and_then(|v| v.as_object()).is_some() {
        return false;
    }

    // Extract one window ({ utilization, resets_at }) from the rate_limits map.
    let window = |limits: Option<&Value>, key: &str| -> Value {
        let w = limits.and_then(|l| l.get(key));
        serde_json::json!({
            "utilization": w.and_then(|x| x.get("utilization")).and_then(|x| x.as_f64()),
            "resets_at": w.and_then(|x| x.get("resets_at")).and_then(|x| x.as_str()),
            "status": null,
            "status_at": null,
        })
    };
    let mut snapshot = serde_json::json!({
        "captured_at": chrono::Utc::now().to_rfc3339(),
        "subscription_type": usage.get("subscription_type").and_then(|v| v.as_str()),
        "rate_limits_available": usage
            .get("rate_limits_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        "windows": {
            "five_hour": window(limits, "five_hour"),
            "seven_day": window(limits, "seven_day"),
            "seven_day_opus": window(limits, "seven_day_opus"),
            "seven_day_sonnet": window(limits, "seven_day_sonnet"),
        },
    });
    // Keep the live status captured from rate_limit_events (`/usage` has none).
    let prior = load_plan_usage_snapshot(db_pool, key).await;
    merge_prior_window_status(&mut snapshot, &prior);
    // Only over an older snapshot (RT-15).
    crate::runs::plan_usage_order::write(db_pool, key, snapshot, prior.as_ref(), origin).await
}

/// Persist `rate_limits` carried on Claude's `system.init`. This is the first
/// and often most reliable signal available to an idle usage probe, before the
/// experimental control `/usage` request has a chance to return.
pub(crate) async fn persist_plan_init_rate_limits(
    db_pool: &sqlx::SqlitePool,
    key: &str,
    event: &Value,
    origin: &crate::runs::plan_usage_order::Origin<'_>,
) -> bool {
    if event.get("type").and_then(|v| v.as_str()) != Some("system")
        || event.get("subtype").and_then(|v| v.as_str()) != Some("init")
    {
        return false;
    }
    let Some(limits) = event.get("rate_limits") else {
        return false;
    };
    if !limits.is_object() {
        return false;
    }

    let window = |key: &str| -> Value {
        let w = limits.get(key);
        serde_json::json!({
            "utilization": w.and_then(|x| x.get("utilization")).and_then(|x| x.as_f64()),
            "resets_at": w.and_then(|x| x.get("resets_at")).and_then(|x| x.as_str()),
            "status": null,
            "status_at": null,
        })
    };
    let mut snapshot = serde_json::json!({
        "captured_at": chrono::Utc::now().to_rfc3339(),
        "subscription_type": event.get("subscription_type").and_then(|v| v.as_str()),
        "rate_limits_available": true,
        "windows": {
            "five_hour": window("five_hour"),
            "seven_day": window("seven_day"),
            "seven_day_opus": window("seven_day_opus"),
            "seven_day_sonnet": window("seven_day_sonnet"),
        },
    });
    let prior = load_plan_usage_snapshot(db_pool, key).await;
    merge_prior_window_status(&mut snapshot, &prior);
    // Only over an older snapshot (RT-15).
    crate::runs::plan_usage_order::write(db_pool, key, snapshot, prior.as_ref(), origin).await
}

/// Merge a live Claude `rate_limit_event` into the same `plan_usage` snapshot
/// used by the global budget badge. These events can arrive before the
/// experimental `/usage` helper returns, so they keep the warning at the newest
/// known utilization while a turn is streaming.
pub(crate) async fn persist_plan_rate_limit_event(
    db_pool: &sqlx::SqlitePool,
    key: &str,
    event: &Value,
    origin: &crate::runs::plan_usage_order::Origin<'_>,
) -> bool {
    let Some(info) = event.get("rate_limit_info").and_then(|v| v.as_object()) else {
        return false;
    };
    let prior = load_plan_usage_snapshot(db_pool, key).await;
    let mut snapshot = prior.clone().unwrap_or_else(empty_plan_usage_snapshot);
    // RT-31: a newer CLI lists every window's live % under `unifiedWindows`.
    if crate::runs::plan_usage_live::apply_unified_windows(&mut snapshot, info) {
        return crate::runs::plan_usage_order::write(db_pool, key, snapshot, prior.as_ref(), origin).await;
    }
    let Some(window_key) = info
        .get("rateLimitType")
        .or_else(|| info.get("rate_limit_type"))
        .and_then(|v| v.as_str())
        .and_then(plan_window_key)
    else {
        return false;
    };
    // Without `unifiedWindows` the event carries only live status + reset time.
    // Update those without touching the % (`/usage` then knows the %), and
    // DON'T bump `captured_at` — that stamps the freshness of the %.
    let resets_at = info
        .get("resetsAt")
        .or_else(|| info.get("resets_at"))
        .and_then(plan_reset_to_string);
    let status = info
        .get("status")
        .or_else(|| info.get("overageStatus"))
        .and_then(|v| v.as_str())
        .map(plan_status_severity);
    let now = chrono::Utc::now().to_rfc3339();

    snapshot["rate_limits_available"] = serde_json::json!(true);
    if snapshot.get("windows").and_then(|v| v.as_object()).is_none() {
        snapshot["windows"] = empty_plan_usage_snapshot()["windows"].clone();
    }
    if let Some(windows) = snapshot.get_mut("windows").and_then(|v| v.as_object_mut()) {
        let entry = windows.entry(window_key.to_string()).or_insert_with(
            || serde_json::json!({ "utilization": null, "resets_at": null, "status": null, "status_at": null }),
        );
        if let Some(obj) = entry.as_object_mut() {
            if resets_at.is_some() {
                obj.insert("resets_at".to_string(), serde_json::json!(resets_at));
            }
            if let Some(status) = status {
                obj.insert("status".to_string(), serde_json::json!(status));
                obj.insert("status_at".to_string(), serde_json::json!(now));
            }
        }
    }

    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(snapshot.to_string())
        .execute(db_pool)
        .await
        .is_ok()
}

fn empty_plan_usage_snapshot() -> Value {
    serde_json::json!({
        "captured_at": chrono::Utc::now().to_rfc3339(),
        "subscription_type": null,
        "rate_limits_available": false,
        "windows": {
            "five_hour": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day_opus": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day_sonnet": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
        },
    })
}

/// Read the current plan-usage snapshot for `key` from settings, if any.
async fn load_plan_usage_snapshot(db_pool: &sqlx::SqlitePool, key: &str) -> Option<Value> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(db_pool)
            .await
            .ok()
            .flatten();
    stored
        .as_deref()
        .and_then(|json| serde_json::from_str::<Value>(json).ok())
}

/// Copy the live `status`/`status_at` per window from a prior snapshot onto a
/// freshly-built one. The `/usage` control response and `system/init` carry
/// `utilization` but no status, while `rate_limit_event`s carry live status —
/// so a `/usage` write must keep the status an event left.
fn merge_prior_window_status(snapshot: &mut Value, prior: &Option<Value>) {
    let Some(prior_windows) = prior
        .as_ref()
        .and_then(|s| s.get("windows"))
        .and_then(|w| w.as_object())
    else {
        return;
    };
    if let Some(windows) = snapshot.get_mut("windows").and_then(|v| v.as_object_mut()) {
        for (key, win) in windows.iter_mut() {
            let (Some(obj), Some(prior_win)) = (
                win.as_object_mut(),
                prior_windows.get(key).and_then(|v| v.as_object()),
            ) else {
                continue;
            };
            // A status stamped before this window began belongs to the window
            // that already reset; carrying a stale `blocked` over would block
            // the new window until the next rate_limit_event, which never comes
            // because the budget preflight stops the run first.
            if !status_in_current_window(key, obj, prior_win) {
                continue;
            }
            if let Some(status) = prior_win.get("status") {
                obj.insert("status".to_string(), status.clone());
            }
            if let Some(status_at) = prior_win.get("status_at") {
                obj.insert("status_at".to_string(), status_at.clone());
            }
        }
    }
}

/// Whether the prior `status_at` falls inside the window the fresh `resets_at`
/// ends, i.e. on or after `resets_at - window length`. The start is derived
/// rather than comparing `resets_at` strings, since each `/usage` read carries a
/// different fraction of a second. Times that don't parse keep the status.
fn status_in_current_window(
    key: &str,
    fresh: &serde_json::Map<String, Value>,
    prior: &serde_json::Map<String, Value>,
) -> bool {
    let length = match key {
        "five_hour" => chrono::Duration::hours(5),
        k if k.starts_with("seven_day") => chrono::Duration::days(7),
        _ => return true,
    };
    let time = |v: Option<&Value>| {
        v.and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
    };
    match (time(fresh.get("resets_at")), time(prior.get("status_at"))) {
        (Some(resets_at), Some(status_at)) => status_at >= resets_at - length,
        _ => true,
    }
}

/// Map a raw `rate_limit_event` status string onto our tri-state severity.
pub(crate) fn plan_status_severity(raw: &str) -> &'static str {
    let s = raw.to_ascii_lowercase();
    if s.contains("reject") || s.contains("block") || s.contains("exceed") || s.contains("over_limit")
    {
        "blocked"
    } else if s.contains("warn") || s.contains("approach") || s.contains("near") {
        "warning"
    } else {
        "allowed"
    }
}

pub(crate) fn plan_window_key(raw: &str) -> Option<&'static str> {
    match raw {
        "five_hour" => Some("five_hour"),
        "seven_day" => Some("seven_day"),
        "seven_day_opus" => Some("seven_day_opus"),
        "seven_day_sonnet" => Some("seven_day_sonnet"),
        _ => None,
    }
}

pub(crate) fn plan_reset_to_string(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return Some(s.to_string());
    }
    let raw = value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| value.as_f64().map(|n| n as i64))?;
    let ms = if raw > 1_000_000_000_000 {
        raw
    } else {
        raw * 1000
    };
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339())
}

/// Live-capture usage at turn end, stamped with the current time. Claude
/// results carry `modelUsage` — complete (subagents included) and per model —
/// so the turn is recorded from it as one row per model; results without it
/// (Codex) or runs without a baseline take the single-row legacy path.
#[allow(clippy::too_many_arguments)]
async fn capture_usage(
    db_pool: &sqlx::SqlitePool,
    run_id: &str,
    project_id: &str,
    project_name: &str,
    engine: &str,
    model: Option<&str>,
    cli_version: Option<&str>,
    results_in_process: usize,
    value: &Value,
) -> bool {
    use crate::runs::model_usage as mu;
    let created_at = chrono::Utc::now().to_rfc3339();
    let Some(cur) = mu::parse_model_usage(value) else {
        return insert_usage_from_result(
            db_pool, run_id, project_id, project_name, engine, model, value, &created_at,
        )
        .await;
    };
    let per_model = mu::live_turn_usage(db_pool, run_id, &cur, cli_version, results_in_process).await;
    let mut recorded = false;
    if per_model.is_none() {
        recorded = insert_usage_from_result(
            db_pool, run_id, project_id, project_name, engine, model, value, &created_at,
        )
        .await;
    }
    let meta = mu::RowMeta {
        run_id,
        project_id,
        project_name,
        engine,
        created_at: &created_at,
        deleted_run: false,
    };
    let baseline = mu::Baseline { usage: cur, carries_over: mu::carries_over(cli_version) };
    match mu::commit_live_turn(db_pool, &meta, per_model.as_ref(), value, &baseline).await {
        Ok(n) => recorded || n > 0,
        Err(e) => {
            eprintln!("[usage] recording turn of run {run_id} failed: {e}");
            recorded
        }
    }
}

/// Persist one usage row from a `result` stream event. Prefers the SDK-reported
/// `total_cost_usd` (Claude) — a session running total, so the row stores its
/// difference from the run's previous total (see `usage_cost`); otherwise
/// estimates the cost from token counts (Codex) and flags it. Empty results (no tokens, no cost) are skipped and
/// return `false`. Shared by live capture and the log backfill command.
pub(crate) async fn insert_usage_from_result(
    db_pool: &sqlx::SqlitePool,
    run_id: &str,
    project_id: &str,
    project_name: &str,
    engine: &str,
    model: Option<&str>,
    value: &Value,
    created_at: &str,
) -> bool {
    if value.get("type").and_then(|v| v.as_str()) != Some("result") {
        return false;
    }

    let usage = value.get("usage");
    let tok = |k: &str| -> i64 {
        usage
            .and_then(|u| u.get(k))
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
    };
    let input = tok("input_tokens");
    let output = tok("output_tokens");
    let cache_creation = tok("cache_creation_input_tokens");
    let cache_read = tok("cache_read_input_tokens");
    let total = input + output + cache_creation + cache_read;

    // Effective model: explicit field on the event (codex sets it) else the
    // model captured from `system.init`.
    let eff_model = value
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| model.map(str::to_string));

    let turn_estimate = crate::runs::pricing::estimate_cost(
        eff_model.as_deref().unwrap_or(""),
        input,
        output,
        crate::runs::pricing::CacheWrites::from_usage(usage),
        cache_read,
    );
    let reported = value.get("total_cost_usd").and_then(|v| v.as_f64());
    let (cost, estimated) = match reported {
        Some(total) => {
            let prev = crate::runs::usage_cost::previous_total(db_pool, run_id).await;
            let (c, est) = crate::runs::usage_cost::turn_cost(prev, total, turn_estimate);
            (c, est as i64)
        }
        None => (turn_estimate, 1_i64),
    };

    if total == 0 && cost == 0.0 {
        return false;
    }

    let num_turns = value.get("num_turns").and_then(|v| v.as_i64());
    let duration_ms = value.get("duration_ms").and_then(|v| v.as_i64());
    let id = uuid::Uuid::new_v4().to_string();

    let res = sqlx::query(
        "INSERT INTO run_usage (
            id, run_id, project_id, project_name, engine, model,
            input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
            total_tokens, cost_usd, cost_cumulative_usd, cost_estimated, num_turns, duration_ms,
            created_at, deleted_run
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
    )
    .bind(id)
    .bind(run_id)
    .bind(project_id)
    .bind(project_name)
    .bind(engine)
    .bind(eff_model)
    .bind(input)
    .bind(output)
    .bind(cache_creation)
    .bind(cache_read)
    .bind(total)
    .bind(cost)
    .bind(reported)
    .bind(estimated)
    .bind(num_turns)
    .bind(duration_ms)
    .bind(created_at.to_string())
    .execute(db_pool)
    .await;

    res.is_ok()
}

#[cfg(test)]
mod log_flusher_tests {
    use super::{ends_with_newline, LogFlusher};

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-log-flush-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn stamp(p: &std::path::Path) -> (u64, std::time::SystemTime) {
        let m = std::fs::metadata(p).unwrap();
        (m.len(), m.modified().unwrap())
    }

    #[test]
    fn fresh_log_replaces_then_only_appends_when_grown() {
        let p = tmp("r1.log");
        std::fs::write(&p, "stale from an earlier run\n").unwrap();
        let mut f = LogFlusher::new(p.clone(), false);
        let mut buf = String::from("line 1\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "line 1\n");
        // Unchanged buffer: the file is not touched (mtime/size stay).
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().append(true).open(&p).unwrap().set_modified(old).unwrap();
        let before = stamp(&p);
        f.flush(&buf);
        f.flush(&buf);
        assert_eq!(stamp(&p), before);
        // Grown: only the new bytes are appended (same inode, never shorter).
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&p).unwrap());
        buf.push_str("line 2\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "line 1\nline 2\n");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&p).unwrap()), ino);
        assert!(!p.with_file_name(".r1.log.flush-tmp").exists());
    }

    #[test]
    fn resumed_log_appends_after_the_existing_one() {
        let p = tmp("r2.log");
        std::fs::write(&p, "turn 1\n").unwrap();
        let mut f = LogFlusher::new(p.clone(), true);
        let mut buf = String::new();
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n");
        buf.push_str("--- resumed ---\nturn 2\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n--- resumed ---\nturn 2\n");
        // A torn append is cut back to what was flushed, then redone.
        f.torn = true;
        std::fs::write(&p, "turn 1\n--- resumed ---\nturn 2\ngarbage").unwrap();
        buf.push_str("turn 3\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n--- resumed ---\nturn 2\nturn 3\n");
    }

    /// Review-3 L2: resuming onto a log that ends mid-line starts on a new
    /// line instead of gluing the first new line onto the fragment.
    #[test]
    fn resumed_log_cut_mid_line_starts_on_a_new_line() {
        let p = tmp("r3.log");
        std::fs::write(&p, "turn 1\n{\"type\":\"assi").unwrap();
        let mut f = LogFlusher::new(p.clone(), true);
        let mut buf = String::from("--- resumed ---\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n{\"type\":\"assi\n--- resumed ---\n");
        // The cut-back of a torn append keeps that newline.
        f.torn = true;
        buf.push_str("turn 2\n");
        f.flush(&buf);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n{\"type\":\"assi\n--- resumed ---\nturn 2\n");
        // A complete log or an empty / missing one gets nothing added.
        let q = tmp("r4.log");
        std::fs::write(&q, "turn 1\n").unwrap();
        LogFlusher::new(q.clone(), true);
        assert_eq!(std::fs::read_to_string(&q).unwrap(), "turn 1\n");
        let e = tmp("r5.log");
        std::fs::write(&e, "").unwrap();
        LogFlusher::new(e.clone(), true);
        assert_eq!(std::fs::read_to_string(&e).unwrap(), "");
        assert!(!ends_with_newline(&tmp("missing.log")));
    }
}

#[cfg(test)]
mod permission_mode_tests {
    use super::sdk_permission_mode;

    #[test]
    fn every_mode_reaches_the_sdk_as_picked() {
        for mode in ["default", "acceptEdits", "bypassPermissions", "plan", "auto", "dontAsk"] {
            assert_eq!(sdk_permission_mode(mode), mode);
        }
        assert_eq!(sdk_permission_mode("yolo"), "default");
    }
}

#[cfg(test)]
mod plan_usage_tests {
    use super::*;

    #[test]
    fn status_severity_mapping() {
        assert_eq!(plan_status_severity("allowed"), "allowed");
        assert_eq!(plan_status_severity("allowed_warning"), "warning");
        assert_eq!(plan_status_severity("approaching_limit"), "warning");
        assert_eq!(plan_status_severity("rejected"), "blocked");
        assert_eq!(plan_status_severity("blocked"), "blocked");
        assert_eq!(plan_status_severity("something_else"), "allowed");
    }

    #[test]
    fn merge_preserves_prior_live_status() {
        // Fresh /usage snapshot has the % but no status yet.
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 12.0, "resets_at": "R", "status": null, "status_at": null },
            }
        });
        // Prior snapshot carries live status from a rate_limit_event. Times that
        // don't parse can't be placed in a window, so the status still merges.
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": null, "resets_at": "R", "status": "warning", "status_at": "T" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        let w = &fresh["windows"]["five_hour"];
        assert_eq!(w["utilization"].as_f64(), Some(12.0)); // % kept
        assert_eq!(w["status"].as_str(), Some("warning")); // live status merged in
        assert_eq!(w["status_at"].as_str(), Some("T"));
    }

    fn five_hour_merge(status_at: &str) -> Value {
        // `/usage` after the window reset: 3% used, new window ends 11:20
        // (so it started 06:20). The fraction of a second differs per read.
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 3.0, "resets_at": "2026-11-20T11:20:00.720190+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 99.0, "resets_at": "2026-11-20T06:20:00.176617+00:00", "status": "blocked", "status_at": status_at },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        fresh["windows"]["five_hour"].clone()
    }

    #[test]
    fn merge_drops_status_from_before_the_window_reset() {
        let w = five_hour_merge("2026-11-20T04:52:02Z");
        assert_eq!(w["utilization"].as_f64(), Some(3.0));
        assert!(w["status"].is_null());
        assert!(w["status_at"].is_null());
    }

    #[test]
    fn merge_keeps_status_from_the_current_window() {
        let w = five_hour_merge("2026-11-20T06:40:00Z");
        assert_eq!(w["status"].as_str(), Some("blocked"));
        assert_eq!(w["status_at"].as_str(), Some("2026-11-20T06:40:00Z"));
    }

    #[test]
    fn merge_measures_weekly_windows_in_days() {
        let mut fresh = serde_json::json!({
            "windows": {
                "seven_day": { "utilization": 40.0, "resets_at": "2026-11-25T00:00:00+00:00", "status": null, "status_at": null },
                "seven_day_opus": { "utilization": 1.0, "resets_at": "2026-11-25T00:00:00+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                // Two days into the window that started 11-18: still this window.
                "seven_day": { "status": "warning", "status_at": "2026-11-20T00:00:00Z" },
                // Stamped before 11-18: the window that already reset.
                "seven_day_opus": { "status": "blocked", "status_at": "2026-11-17T23:00:00Z" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        assert_eq!(fresh["windows"]["seven_day"]["status"].as_str(), Some("warning"));
        assert!(fresh["windows"]["seven_day_opus"]["status"].is_null());
    }

    #[test]
    fn merge_is_noop_without_prior() {
        let mut fresh = serde_json::json!({
            "windows": { "five_hour": { "utilization": 5.0, "status": null } }
        });
        merge_prior_window_status(&mut fresh, &None);
        assert_eq!(fresh["windows"]["five_hour"]["utilization"].as_f64(), Some(5.0));
    }
}

#[cfg(test)]
mod turn_end_tests {
    use super::*;

    #[test]
    fn plain_result_ends_the_user_turn() {
        let v = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 61, "origin": null,
        });
        assert!(result_ends_user_turn(&v));
        // Older CLIs omit the field entirely.
        let v = serde_json::json!({ "type": "result", "subtype": "success", "num_turns": 61 });
        assert!(result_ends_user_turn(&v));
    }

    #[test]
    fn background_origin_result_does_not_end_the_user_turn() {
        // Shape seen on resume when a background shell outlived the last session.
        let v = serde_json::json!({
            "type": "result",
            "subtype": "success",
            "num_turns": 0,
            "duration_ms": 9,
            "origin": { "kind": "task-notification" },
        });
        assert!(!result_ends_user_turn(&v));
        // Any other system-initiated origin is treated the same way.
        let v = serde_json::json!({
            "type": "result", "subtype": "success", "origin": { "kind": "wakeup" },
        });
        assert!(!result_ends_user_turn(&v));
    }

    // The four `result` events from the run that surfaced this bug, keyed by
    // (origin, live background tasks at that point) → whether stdin should close.
    #[test]
    fn close_gate_matches_the_real_run() {
        // Turn 2 (resume): spurious task-notification result BEFORE the user's
        // turn runs, no live tasks → must NOT close (user turn hasn't ended yet).
        let bg = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 0,
            "origin": { "kind": "task-notification" },
        });
        assert!(!result_should_close_stdin(&bg, 0, false));

        // Turn 3: real result but a docker build + 2 monitors still running →
        // the CLI will wake this session in-process, so keep stdin open.
        let with_tasks = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 14, "origin": null,
        });
        assert!(!result_should_close_stdin(&with_tasks, 3, false));

        // Turn 4: real result, all background tasks drained → close for real.
        let done = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 1, "origin": null,
        });
        assert!(result_should_close_stdin(&done, 0, false));
    }

    // Regression for run e075dd38: a user turn spawns background subagents, its
    // own foreground `result` lands while they're still running (kept open), then
    // the FINAL `result` that drains the last task is tagged
    // `origin: task-notification`. Once the user turn has ended and no tasks
    // remain, that task-notification result must close stdin — otherwise the
    // process never exits and the run is stuck "running".
    #[test]
    fn task_notification_end_after_user_turn_closes() {
        // Foreground result while 2 subagents still run → keep open, but it marks
        // the user turn as ended.
        let fg = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 15, "origin": null,
        });
        assert!(result_ends_user_turn(&fg));
        assert!(!result_should_close_stdin(&fg, 2, false));

        // Final wake-up result once the last task drained → close for real.
        let wake = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 1,
            "origin": { "kind": "task-notification" },
        });
        assert!(!result_ends_user_turn(&wake));
        assert!(result_should_close_stdin(&wake, 0, /* user_turn_ended */ true));
    }

    // Regression: the `task-notification` wake `result` can arrive BEFORE the
    // `background_tasks_changed` that clears the count. The result branch then
    // sees a non-zero count and keeps stdin open, so the close must happen when
    // the drain event finally brings the count to 0 — otherwise the process
    // never exits and the run (e.g. a conductor worker) is stuck "running".
    #[test]
    fn drain_after_wake_result_closes_when_count_hits_zero() {
        // User turn already ended earlier in this sidecar.
        let user_turn_ended = true;

        // Wake result arrives while the drain event is still in flight (count 1).
        let wake = serde_json::json!({
            "type": "result", "subtype": "success", "num_turns": 1,
            "origin": { "kind": "task-notification" },
        });
        assert!(!result_should_close_stdin(&wake, 1, user_turn_ended));

        // The delayed `background_tasks_changed` drains the last task → close now.
        assert!(drain_should_close_stdin(0, user_turn_ended, false));

        // A leftover task draining BEFORE the user's turn (resume) must NOT close.
        assert!(!drain_should_close_stdin(
            0, /* user_turn_ended */ false, false
        ));
        // Tasks still live never close on drain.
        assert!(!drain_should_close_stdin(2, user_turn_ended, false));
    }

    // Regression for run ab0c13b1: publishing an artifact auto-arms an `ambient`
    // watcher that lives as long as the process. It must not hold stdin open
    // after the user's turn ends, or the run stays "running" forever.
    #[test]
    fn ambient_artifact_watch_does_not_block_close() {
        let tasks = serde_json::json!([{
            "task_id": "saj02595w", "task_type": "monitor_ws",
            "description": "live updates for artifact (auto-armed on publish)",
            "ambient": true,
        }]);
        let live = count_blocking_bg_tasks(&tasks);
        assert_eq!(live, 0);
        let done = serde_json::json!({
            "type": "result", "subtype": "success", "stop_reason": "end_turn",
        });
        assert!(result_should_close_stdin(&done, live, false));
    }

    #[test]
    fn non_ambient_task_beside_ambient_keeps_stdin_open() {
        let tasks = serde_json::json!([
            { "task_id": "a", "task_type": "monitor_ws", "ambient": true },
            { "task_id": "b", "task_type": "local_bash" },
        ]);
        let live = count_blocking_bg_tasks(&tasks);
        assert_eq!(live, 1);
        let done = serde_json::json!({ "type": "result", "subtype": "success" });
        assert!(!result_should_close_stdin(&done, live, false));
    }

    #[test]
    fn tasks_without_ambient_field_still_count() {
        let tasks = serde_json::json!([
            { "task_id": "a", "task_type": "local_bash" },
            { "task_id": "b", "task_type": "local_agent", "ambient": false },
        ]);
        assert_eq!(count_blocking_bg_tasks(&tasks), 2);
    }

    // Regression: a follow-up turn on a live sidecar (an earlier turn already
    // ended, so `user_turn_ended` is true) whose background task drains while the
    // turn is still running (foreground tool in flight). Arming the close here
    // shut stdin mid-turn and the next tool needing approval hung with no prompt.
    #[test]
    fn drain_mid_turn_does_not_close() {
        assert!(!drain_should_close_stdin(0, true, /* turn_active */ true));
    }

    // Regression: the sidecar exits (and is reaped, so `child.id()` is None) while
    // a descendant that inherited its stdout/stderr keeps the pipes open. The
    // drain must reach teardown anyway — bounded reads, then a detach notice
    // naming the group — WITHOUT killing the descendant.
    #[cfg(unix)]
    #[tokio::test]
    async fn teardown_detaches_from_descendant_holding_pipes() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg("echo last-line >&2; sleep 30 & exit 0")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        detach_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pgid = child.id();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
        assert!(child.wait().await.unwrap().success());
        assert_eq!(child.id(), None, "reaped child has no id any more");

        let grace = std::time::Duration::from_millis(300);
        let started = std::time::Instant::now();
        let (out, out_eof) = drain_trailing_lines(&mut stdout, grace).await;
        let (err, err_eof) = drain_trailing_lines(&mut stderr, grace).await;
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "reads are bounded"
        );
        assert!(
            out.is_empty() && !out_eof,
            "stdout still held → no EOF, but we returned"
        );
        assert_eq!(
            err,
            vec!["last-line".to_string()],
            "trailing output is kept"
        );
        assert!(!err_eof);

        let notice = detach_notice(pgid);
        assert!(
            notice.contains(&format!("kill -TERM -{}", pgid.unwrap())),
            "{notice}"
        );
        // Nothing was killed: the descendant is still running.
        assert!(process_group_alive(pgid.unwrap()));

        // Test cleanup only (the drain never does this).
        kill_process_group(pgid.unwrap());
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!process_group_alive(pgid.unwrap()));
        // Original group gone (e.g. the holder did setsid()): still a visible
        // notice, just without a group to kill.
        let gone = detach_notice(pgid);
        assert!(
            gone.starts_with("⚠") && !gone.contains("kill -TERM"),
            "{gone}"
        );
        assert!(!detach_notice(None).contains("kill -TERM"));
    }

    // The holder escaped the session's process group (setsid): the original
    // group is gone, yet the pipe is still held. Detaching must still notify.
    #[cfg(unix)]
    #[tokio::test]
    async fn detach_notice_when_holder_left_the_group() {
        let pid_file = std::env::temp_dir().join(format!("puppeteer-setsid-{}", uuid::Uuid::new_v4()));
        let mut cmd = tokio::process::Command::new("sh");
        // The holder starts a new session, so it is no longer in our process
        // group (perl's POSIX::setsid is a portable setsid), records its pid,
        // then becomes `sleep` while still holding our stdout.
        cmd.arg("-c")
            .arg("perl -e 'use POSIX qw(setsid); setsid(); open(F, \">$ENV{PIDF}\"); print F $$; close F; exec @ARGV' sleep 30 & exit 0")
            .env("PIDF", &pid_file)
            .stdout(std::process::Stdio::piped());
        detach_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pgid = child.id();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(child.wait().await.unwrap().success());
        // Poll rather than sleep a fixed time: perl may not have written its pid
        // yet on a slow CI runner (the file can also exist but still be empty).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let holder: i32 = loop {
            let pid = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            match pid {
                Some(pid) => break pid,
                None if std::time::Instant::now() < deadline => {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await
                }
                None => panic!("holder never wrote its pid to {}", pid_file.display()),
            }
        };

        let (_, eof) =
            drain_trailing_lines(&mut stdout, std::time::Duration::from_millis(300)).await;
        assert!(!eof, "the escaped holder keeps stdout open");
        assert!(
            !process_group_alive(pgid.unwrap()),
            "original group is gone"
        );
        let notice = detach_notice(pgid);
        assert!(
            notice.starts_with("⚠") && !notice.contains("kill -TERM"),
            "{notice}"
        );
        // Detaching killed nothing: the holder is still alive.
        assert_eq!(unsafe { libc::kill(holder, 0) }, 0);

        // Test cleanup only.
        unsafe {
            libc::kill(holder, libc::SIGKILL);
        }
        let _ = std::fs::remove_file(&pid_file);
        drop(stdout);
    }

    // `ExitStatus::from_raw` takes a Unix wait status (signals included).
    #[cfg(unix)]
    #[test]
    fn final_status_rules() {
        use std::os::unix::process::ExitStatusExt;
        let ok = Some(std::process::ExitStatus::from_raw(0));
        let exit1 = Some(std::process::ExitStatus::from_raw(1 << 8));
        let sigkill = Some(std::process::ExitStatus::from_raw(9));
        assert_eq!(final_run_status(false, false, None, None, ok), "done");
        assert_eq!(final_run_status(false, false, None, None, None), "done");
        assert_eq!(final_run_status(false, false, Some(0), None, ok), "done");
        assert_eq!(final_run_status(false, true, None, None, ok), "failed");
        assert_eq!(final_run_status(false, false, None, None, exit1), "failed");
        assert_eq!(
            final_run_status(false, false, None, None, sigkill),
            "failed"
        );
        // `_puppeteer_closed { code: 1 }` (e.g. codex app-server exited 1): failed even
        // when the process itself exited cleanly or was left running (detached).
        assert_eq!(final_run_status(false, false, Some(1), None, ok), "failed");
        assert_eq!(
            final_run_status(false, false, Some(1), None, None),
            "failed"
        );
        // `_puppeteer_closed { code: null, signal: "SIGTERM" }` (codex killed by a
        // signal): failed, even if the process exit itself looked clean.
        assert_eq!(
            final_run_status(false, false, None, Some("SIGTERM"), ok),
            "failed"
        );
        assert_eq!(
            final_run_status(false, false, None, Some("SIGTERM"), None),
            "failed"
        );
        // A user cancel is never relabelled.
        assert_eq!(
            final_run_status(true, true, Some(1), Some("SIGKILL"), exit1),
            "cancelled"
        );
    }

    #[test]
    fn context_usage_becomes_a_tagged_log_record() {
        let event = serde_json::json!({
            "type": "_puppeteer_context_usage",
            "totalTokens": 65500, "maxTokens": 200000,
            "categories": { "mcp_tools": 9000, "mcp_tools_deferred": 20000 },
            "memoryFiles": { "count": 2, "tokens": 1500 },
        });
        let record = context_usage_record(&event, "claude");
        assert_eq!(
            record,
            serde_json::json!({
                "type": "context_usage", "engine": "claude",
                "totalTokens": 65500, "maxTokens": 200000,
                "categories": { "mcp_tools": 9000, "mcp_tools_deferred": 20000 },
                "memoryFiles": { "count": 2, "tokens": 1500 },
            })
        );
        // One line that `grep '"type":"context_usage"'` finds.
        let line = record.to_string();
        assert!(line.contains(r#""type":"context_usage""#) && !line.contains('\n'), "{line}");
        let codex = context_usage_record(
            &serde_json::json!({ "type": "_puppeteer_context_usage", "engine": "x", "totalTokens": 1780, "maxTokens": null }),
            "codex",
        );
        assert_eq!(codex, serde_json::json!({ "type": "context_usage", "engine": "codex", "totalTokens": 1780, "maxTokens": null }));
    }

    #[test]
    fn ready_capability_detection() {
        let ready = serde_json::json!({ "type": "_puppeteer_ready", "capabilities": { "heartbeat_ms": 30000 } });
        assert!(ready_declares_heartbeat(&ready));
        assert!(!ready_declares_heartbeat(
            &serde_json::json!({ "type": "_puppeteer_ready" })
        ));
    }

    // Background subagents stream after the parent's `result`; only main-thread
    // content (or a fresh init) marks the parent turn active.
    #[test]
    fn subagent_messages_are_not_main_turn_activity() {
        let sub = serde_json::json!({
            "type": "assistant", "parent_tool_use_id": "toolu_01CDnJDdZrRyPtWw6Eb3ujjS",
            "message": { "content": [] },
        });
        assert!(is_wake_activity(&sub));
        assert!(!is_main_turn_activity(&sub));

        let main =
            serde_json::json!({ "type": "assistant", "parent_tool_use_id": null, "message": {} });
        assert!(is_main_turn_activity(&main));
        let main_no_field = serde_json::json!({ "type": "user", "message": {} });
        assert!(is_main_turn_activity(&main_no_field));
        let init = serde_json::json!({ "type": "system", "subtype": "init" });
        assert!(is_main_turn_activity(&init));
        let progress = serde_json::json!({ "type": "system", "subtype": "task_progress" });
        assert!(!is_main_turn_activity(&progress));
        let drain = serde_json::json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] });
        assert!(!is_main_turn_activity(&drain));
    }

    // Deferred drain-close (fix for "AbortError: Stream closed"): when a background
    // task drains to 0, the drain event often arrives just BEFORE the CLI's
    // in-process wake-up turn starts. Closing stdin on it kills that turn's
    // permission channel. So the drain now only ARMS a grace deadline; any wake-turn
    // activity disarms it (the wake turn's own `result` closes instead), and the
    // timer closes only if the session stays idle. `is_wake_activity` is the disarm
    // signal — it must fire for turn content but NOT for the drain event itself.
    #[test]
    fn only_stream_events_are_partial_deltas() {
        assert!(is_partial_delta(&serde_json::json!({ "type": "stream_event" })));
        assert!(!is_partial_delta(&serde_json::json!({ "type": "assistant" })));
        assert!(!is_partial_delta(&serde_json::json!({ "type": "result" })));
    }

    #[test]
    fn wake_activity_disarms_but_drain_signal_does_not() {
        // Wake-turn content → disarm.
        assert!(is_wake_activity(&serde_json::json!({ "type": "assistant" })));
        assert!(is_wake_activity(&serde_json::json!({ "type": "user" })));
        assert!(is_wake_activity(&serde_json::json!({ "type": "stream_event" })));
        assert!(is_wake_activity(
            &serde_json::json!({ "type": "system", "subtype": "init" })
        ));

        // The drain signal itself is `type: system` too, but must NOT disarm —
        // otherwise it would cancel the very deadline it just armed.
        assert!(!is_wake_activity(&serde_json::json!({
            "type": "system", "subtype": "background_tasks_changed", "tasks": []
        })));
        // A `result` is handled by its own close gate, not by the disarm path.
        assert!(!is_wake_activity(&serde_json::json!({ "type": "result" })));
    }
}
