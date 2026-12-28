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
//!         `result`, it starts the next follow-up waiting, or ends the session.
//!     `_puppeteer_steered` → the engine took a steer; only now is it logged.
//!     `_puppeteer_context_usage` → logged for both engines, streamed if usable.
//!
//! Auth: the SDK uses its bundled CLI, which reads the same macOS Keychain login
//! as `claude` — so runs bill against the user's subscription, no API key.

use crate::runs::liveness::{
    Action as LivenessAction, Liveness, SIDECAR_EXIT_GRACE, WATCHDOG_TICK,
};
use crate::runs::generation::RegistryGen;
use crate::runs::permission::PermissionRequestEvent;
use crate::runs::turn_timing::{SpawnMarks, TurnTiming};
use crate::{conductor::idle, runs::{LogBuf, RunRegistry}};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdout};
use tokio::sync::Mutex as TokioMutex;
#[cfg(test)]
mod codex_bg_tests;
mod context_usage;
mod delta_coalesce;
mod drain_line;
mod drain_result;
mod drain_tail;
mod drain_tick;
mod drain_warm;
mod plan_usage;
mod steer_hold;
use drain_result::quota_stop_notice;
use drain_tick::{append_log, apply_liveness, watchdog_line};
use plan_usage::{empty_plan_usage_snapshot, load_plan_usage_snapshot, merge_prior_window_status};
pub(crate) use drain_tail::skips_finish_push;
pub(crate) use plan_usage::{plan_reset_to_string, plan_status_severity, plan_window_key};
use super::{bg_tasks, codex_plan_mode, drain_end, drain_watch, queued_turn, unread};
use super::{live_records, noise_events, steer_outcome, step_marks, turn_refused};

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
        crate::commands::codex_accounts::apply_global_config(cmd, Path::new(home));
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
/// `PUPPETEER_SIDECAR_PATH` env (debug only) → (debug only) repo
/// `<crate>/../sidecar/index.mjs` when `node_modules/` is beside it → bundled
/// `<resource_dir>/sidecar/index.mjs` → `<crate>/../sidecar/index.mjs`.
/// See `sidecar_path` for why debug builds skip the bundled copy.
pub fn resolve_sidecar(
    app: &AppHandle,
    node_path: &str,
    sidecar_override: &str,
) -> Result<(String, PathBuf), String> {
    resolve_sidecar_script(app, node_path, sidecar_override, "PUPPETEER_SIDECAR_PATH", "sidecar", "Claude")
}

/// Best-effort path to the built-in `puppeteer` MCP server script
/// (`sidecar-mcp/index.mjs`). Mirrors `resolve_sidecar_script` resolution
/// (`PUPPETEER_MCP_SIDECAR_PATH` env, debug only → bundled resource → dev fallback) but never
/// errors: the caller skips injecting the built-in server when the file is
/// absent, so a missing script degrades gracefully instead of failing a run.
pub fn resolve_mcp_sidecar_script(app: &AppHandle) -> PathBuf {
    if let Some(p) = super::sidecar_path::dev_env_path("PUPPETEER_MCP_SIDECAR_PATH") {
        return p;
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
/// [`resolve_mcp_sidecar_script`] (`PUPPETEER_MCP_SIDECAR_DIR` env, debug only → bundled resource
/// → dev fallback); never errors — callers skip injection when the file is
/// absent.
pub fn resolve_mcp_script(app: &AppHandle, filename: &str) -> PathBuf {
    if let Some(dir) = super::sidecar_path::dev_env_path("PUPPETEER_MCP_SIDECAR_DIR") {
        return dir.join(filename);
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
pub fn resolve_db_path(_app: &AppHandle) -> PathBuf {
    crate::data_root::root_dir()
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
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|r| r.join(rel_dir).join("index.mjs"))
        .filter(|p| p.exists());
    let script = super::sidecar_path::pick_sidecar_script(
        sidecar_override,
        super::sidecar_path::dev_env_path(env_var),
        bundled,
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(rel_dir),
        cfg!(debug_assertions),
    );

    if !script.exists() {
        return Err(format!(
            "{label} sidecar not found at {}. Ensure the {rel_dir}/ directory is \
             present, or set the matching path setting.",
            script.display()
        ));
    }

    let node = resolve_node_bin(node_path);
    Ok((node, script))
}

use super::shell_env::probe_shell_env;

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

    if let Some(node) = super::bin_locations::node_fallback() {
        return node.to_string_lossy().into_owned();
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
/// removes the variable from its env before spawning anything. Unix only: on
/// Windows the job from `process_tree::adopt` does this.
pub fn detach_sidecar_process_group(cmd: &mut tokio::process::Command) {
    detach_process_group(cmd);
    if cfg!(unix) {
        cmd.env("PUPPETEER_OWN_PROCESS_GROUP", "1");
    }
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
        // Windows: the job `process_tree::adopt` put the tree in.
        crate::runs::process_tree::kill(pid)
    }
}

/// Drain the sidecar's stdout/stderr until EOF, bridging events to the frontend
/// and persisting the stream-json log. On EOF, updates the run row and emits
/// `run:done:<run_id>`. Shared by both `start_run` and `resume_run`.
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
    log_buf: Arc<TokioMutex<LogBuf>>,
    log_path: PathBuf,
    merge_existing_log: bool,
    spawn_marks: SpawnMarks,
    // Minutes an unattended turn may run (`runs::unattended`); None = no clock.
    time_limit: Option<u32>,
    generation: u64,
) {
    let life = super::finishing::begin(&registry, &run_id, generation).await;
    let mut stdout_reader = BufReader::new(stdout).lines();
    let mut stderr_reader = BufReader::new(stderr).lines();

    // Remote Control (C1) event tap: publish each run event onto the in-process
    // broadcast bus AS WE emit it locally. When
    // Remote Control is disabled / no forwarder is subscribed, publish is a
    // no-op, so there is zero cost on the local path. Cloned once here (cheap:
    // a broadcast::Sender handle). Absent state → None → never publishes.
    let remote_bus = app
        .try_state::<crate::remote::RemoteBus>()
        .map(|s| s.inner().clone());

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

    let context_account = context_usage::account(&registry, &run_id, generation, codex_account_id.as_deref()).await;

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
    // After an older drain's `run:done` (`finishing`).
    super::finishing::tail_settled(&registry, &run_id).await;
    if !project_id.is_empty() {
        let _ = app.emit(
            "run:activated",
            serde_json::json!({ "run_id": run_id, "project_id": project_id, "generation": generation }),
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
    let mut steer_hold = None;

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
    // Follow-ups a turn's end handed off, delivered off this loop.
    let mut queued_starts = super::queued_turn::QueuedStarts::default();

    // Watchdog: nothing may wait forever silently, and nothing is stopped or
    // answered on suspicion. Policy lives in `runs::liveness` (notices only);
    // the drain itself only tears down on definitive evidence (process exited,
    // stdout EOF, `_puppeteer_closed`).
    let mut liveness = Liveness::new(tokio::time::Instant::now());
    let mut watchdog_tick = tokio::time::interval(WATCHDOG_TICK);
    watchdog_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Armed once the session is provably over (`_puppeteer_closed`, the sidecar
    // process exited, or its entry is gone). If stdout hasn't reached EOF by then, a descendant holds
    // it: we stop waiting and finish the run (descendants are left running —
    // they may be legitimate — and reported), instead of waiting forever.
    let mut exit_deadline: Option<tokio::time::Instant> = None;
    // stderr reached EOF: its arm is off, or the closed pipe wins every poll.
    let mut stderr_done = false;
    let mut stderr_redactor = drain_tail::StderrRedactor::default();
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
    let (mut wrap_up_at, mut time_limit_at) = super::unattended::clock(time_limit);
    let mut stop_reason: Option<String> = None;

    // Persist the buffer as the run streams (it survives a restart mid-run);
    // emit records pushed from outside (live_records).
    let mut log_file = super::log_flusher::LogFlusher::new(log_path.clone(), merge_existing_log);
    let mut live = super::live_records::LiveRecords::default();
    let mut session_tools = super::session_tool_watch::SessionToolWatch::default();
    let mut flush_tick = tokio::time::interval(std::time::Duration::from_millis(500));
    flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut deltas = delta_coalesce::DeltaStream::new(&app, &run_id);
    let mut warm = drain_warm::Warm::new(&log_path);
    let mut routing = crate::runs::routing::record::Recorder::new(&db_pool, &run_id, &engine);
    let images_dir = super::image_assets::images_dir(&log_path, &run_id);

    loop {
        tokio::select! {
            _ = flush_tick.tick() => { deltas.flush(); live.flush(&app, &run_id, &log_buf, &mut log_file, false).await }
            _ = super::deadline::sleep_until(deltas.deadline()) => deltas.flush(),
            _ = super::deadline::sleep_until(warm.deadline) => drain_warm::on_idle(generation, &mut warm),
            // Watchdog: surface long waits (notices only), and detect the one
            // definitive hang the drain can see itself — the sidecar process has
            // exited (or its entry is gone) but stdout never reached EOF (an orphan
            // still holds the pipe).
            _ = watchdog_tick.tick() => {
                drain_tick::on_watchdog_tick(
                    &app, &run_id, &registry, generation, &log_buf, &remote_bus, &engine, turn_active,
                    &mut liveness, &mut exit_deadline,
                )
                .await;
            }
            // Deferred drain-close safety net: a background task drained to 0 and no
            // wake turn started within the grace window, so the session is genuinely
            // idle — close stdin now so the process exits and the run isn't stuck
            // "running". Pends forever while unarmed so this arm never wins then.
            _ = super::deadline::sleep_until(drain_close_deadline) => {
                drain_close_deadline = None;
                if drain_should_close_stdin(live_bg_tasks, user_turn_ended_once, turn_active) {
                    let mut reg = registry.lock().await;
                    // A follow-up sent in the window has not streamed yet: its
                    // turn is coming, and its own `result` closes instead.
                    if let Some(handles) = reg.own_mut(&run_id, generation).filter(|h| !h.turn_gate.busy) {
                        handles.stdin.take();
                    }
                    drop(reg);
                    super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                }
            }
            _ = super::deadline::sleep_until(steer_hold) => steer_hold::on_expired(&mut steer_hold, &db_pool, &registry, &run_id, generation, turn_active, &mut queued_starts).await,
            // The session is provably over (`_puppeteer_closed`, the sidecar process
            // exited, or its entry is gone) yet stdout is still open: something it started inherited
            // the pipe. Nothing more can come from the session, so stop waiting
            // and finish the run. The descendants are NOT killed (they may be
            // legitimate, e.g. a dev server); they are reported with their group.
            _ = super::deadline::sleep_until(exit_deadline) => {
                let pgid = registry.lock().await.own(&run_id, generation).and_then(|h| h.pgid);
                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &detach_notice(pgid)).await;
                detached = true;
                break;
            }
            // Most of an unattended turn's time is gone: ask it once to wrap up.
            _ = super::deadline::sleep_until(wrap_up_at) => {
                wrap_up_at = None;
                super::unattended::send_wrap_up(&registry, &run_id, generation).await;
            }
            // An unattended turn ran out of time: say why, then kill the
            // sidecar; the run ends `failed` once its process is gone.
            _ = super::deadline::sleep_until(time_limit_at) => {
                time_limit_at = None;
                let reason = crate::runs::unattended::time_reason(time_limit.unwrap_or_default());
                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &reason).await;
                unresolved_error = true;
                stop_reason = Some(reason);
                crate::runs::unattended::stop_sidecar(&registry, &run_id, generation).await;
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

                        drain_line::on_line(
                            &app, &run_id, &project_path, &db_pool, &registry, &session_id_arc, &log_buf, generation, &remote_bus,
                            &project_id, &project_name, &engine, context_account.as_deref(), &codex_account_id, &quota_account_id, &plan_usage_key, &codex_plan_usage_key,
                            &l, &parsed, kind, now, &mut last_model, &mut cli_version, &mut results_in_process, &mut live_bg_tasks,
                            &mut user_turn_ended_once, &mut drain_close_deadline, &mut turn_active, &mut gate_marked, &mut timing,
                            &mut queued_starts, &mut bg_last, &mut live, &mut log_file, &mut session_tools, &mut exit_deadline,
                            &mut closed_code, &mut closed_signal, &mut unresolved_error, &mut stop_reason, &mut steer_hold, &mut deltas, &mut warm,
                        )
                        .await;
                    }
                    _ => break,
                }
            }
            line = stderr_reader.next_line(), if !stderr_done => {
                stderr_done = super::drain_watch::stderr_ended(&line);
                if let Ok(Some(l)) = line {
                    let l = stderr_redactor.line(&l);
                    let actions = liveness.on_output(tokio::time::Instant::now());
                    apply_liveness(actions, &app, &log_buf, &remote_bus, &run_id).await;
                    append_log(&log_buf, &format!("[stderr] {}\n", l)).await;
                    if let Some(bus) = &remote_bus {
                        bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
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

    deltas.flush();
    routing.close().await;
    routing.hold_if_failed(&app);
    drain_tail::finish_drain(
        app, run_id, db_pool, registry, generation, log_buf, log_path, remote_bus, life,
        stdout_reader, stderr_reader, stderr_redactor, queued_starts, live, log_file,
        detached, unresolved_error, gate_marked, closed_code, closed_signal, stop_reason,
    )
    .await;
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
pub(crate) fn final_run_status(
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
/// drain-close forever and flag a finished turn as "quiet". Codex marks a
/// sub-agent thread's lines `foreign_thread` instead (collab-input.mjs).
fn is_main_turn_activity(value: &Value) -> bool {
    let main_thread = matches!(value.get("parent_tool_use_id"), None | Some(Value::Null))
        && value.get("foreign_thread").and_then(Value::as_bool) != Some(true);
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
    crate::runs::db_retry::execute_with_retry("session_id", run_id, || sqlx::query("UPDATE runs SET session_id = ? WHERE id = ?")
        .bind(&sid)
        .bind(run_id)
        .execute(db_pool))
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
        return crate::runs::plan_usage_order::write_live(db_pool, key, snapshot, prior.as_ref(), origin).await;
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

/// Live-capture usage at turn end, stamped with the current time. Claude
/// results carry `modelUsage` — complete (subagents included) and per model —
/// so the turn is recorded from it as one row per model (a fork's first turn: one
/// estimated row from its own `usage`); results without it (Codex) or runs
/// without a baseline take the single-row legacy path.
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
    let turn = mu::live_turn_usage(db_pool, run_id, &cur, cli_version, results_in_process).await;
    let mut recorded = false;
    if turn.is_none() {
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
    match mu::commit_live_turn(db_pool, &meta, turn.as_ref(), value, model, &baseline).await {
        Ok(n) => recorded || n > 0,
        Err(e) => {
            tracing::warn!(event = "usage_turn_record_failed", run_id = %run_id, error = %e);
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
mod permission_mode_tests;

#[cfg(test)]
mod turn_end_tests;
