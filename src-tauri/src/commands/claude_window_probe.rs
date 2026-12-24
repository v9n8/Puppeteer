//! The probe behind [`super::claude_window_reading`]: `node <sidecar dir>/context-probe.mjs`
//! asks the Claude CLI for each model's context window under one login, sends no prompt and
//! writes no session. Spawned like the usage probe (`plan_usage_refresh.rs`): its own process
//! group, the parent session's env scrubbed, the account's `CLAUDE_CONFIG_DIR` only, tracked
//! as a background process, killed at the end or after [`PROBE_TIMEOUT`].
//!
//! Request (one stdin line): `{"type":"context_probe","models":[…]}`. The process runs in the
//! temp dir and the request names no `cwd`, so no project's settings or hooks apply. Answers,
//! one line per model: `_puppeteer_context_window` with `maxTokens` or `error`; a refused
//! request answers `_puppeteer_context_window_error` once.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use sqlx::Row;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use super::claude_window_reading::{Answers, ConfigDir, ProbeAsk};
use crate::procs::HideConsole;
use crate::runs::sidecar::{apply_claude_config_dir, augment_command_path, detach_sidecar_process_group, resolve_sidecar};

/// The whole run, all models: the script gives each model 15 s.
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_SAFE: u64 = 9_007_199_254_740_991;
/// An error is kept for the debug log only: short.
const MAX_ERROR: usize = 200;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProbeLine {
    Window(String, Result<u64, String>),
    AllFailed(String),
    Ignore,
}

fn short(error: &str) -> String {
    error.chars().take(MAX_ERROR).collect()
}

/// What one stdout line of the probe says about the `wanted` models.
pub(crate) fn read_probe_line(line: &str, wanted: &[String]) -> ProbeLine {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return ProbeLine::Ignore };
    match v.get("type").and_then(Value::as_str) {
        Some("_puppeteer_context_window") => {
            let Some(model) = v.get("model").and_then(Value::as_str).filter(|m| wanted.iter().any(|w| w == m)) else {
                return ProbeLine::Ignore;
            };
            let window = v.get("maxTokens").and_then(Value::as_u64).filter(|n| (1..=MAX_SAFE).contains(n));
            let result = match (v.get("error").and_then(Value::as_str), window) {
                (Some(error), _) => Err(short(error)),
                (None, Some(window)) => Ok(window),
                (None, None) => Err("no usable maxTokens".into()),
            };
            ProbeLine::Window(model.to_owned(), result)
        }
        Some("_puppeteer_context_window_error") => {
            ProbeLine::AllFailed(short(v.get("error").and_then(Value::as_str).unwrap_or("probe refused the request")))
        }
        _ => ProbeLine::Ignore,
    }
}

/// The probe process for `config`. Its PATH is set by the caller ([`augment_command_path`]
/// runs the login shell once).
pub(crate) fn probe_command(node_bin: &str, script: &Path, claude_path: &str, config: &ConfigDir, cwd: &Path) -> Command {
    let mut cmd = Command::new(node_bin);
    cmd.hide_console();
    cmd.current_dir(cwd).arg(script);
    if claude_path != "claude" && !claude_path.trim().is_empty() {
        cmd.env("PUPPETEER_CLAUDE_PATH", claude_path);
    }
    crate::runs::host_session_env::scrub(&mut cmd);
    match config {
        ConfigDir::Default => {}
        // The CLI then reads `~/.claude`. No `apply_claude_config_dir`: it would link the
        // inherited dir's config into `~/.claude`.
        ConfigDir::Home => {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
        ConfigDir::Account(dir) => apply_claude_config_dir(&mut cmd, dir.to_str()),
    }
    // stderr is never read: a full pipe would block the child.
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);
    cmd
}

/// Run `cmd` for `models` and read its answers until each model has one, the process ends,
/// or `timeout`. The process group is killed in every case. A model without an answer gets
/// the reason as its error.
pub(crate) async fn run_probe(mut cmd: Command, models: &[String], timeout: Duration) -> Answers {
    let all = |error: &str| models.iter().map(|m| (m.clone(), Err(error.to_owned()))).collect();
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return all(&format!("spawn: {e}")),
    };
    crate::runs::process_tree::adopt(child.id());
    let _proc = crate::procs::track(
        crate::procs::ProcSpec::new(crate::procs::ProcKind::Probe, "Context window check (claude)"),
        child.id(),
    );
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let request = format!("{}\n", serde_json::json!({ "type": "context_probe", "models": models }));
    let mut answers: Answers = Vec::new();
    let found = &mut answers;
    let read = async move {
        let mut stdin = stdin.ok_or("probe stdin unavailable")?;
        stdin.write_all(request.as_bytes()).await.map_err(|e| format!("write request: {e}"))?;
        stdin.flush().await.map_err(|e| format!("write request: {e}"))?;
        drop(stdin);
        let mut lines = BufReader::new(stdout.ok_or("probe stdout unavailable")?).lines();
        while found.len() < models.len() {
            let Some(line) = lines.next_line().await.map_err(|e| format!("read answer: {e}"))? else {
                return Err("no answer".to_string());
            };
            match read_probe_line(&line, models) {
                ProbeLine::Window(model, result) if !found.iter().any(|(m, _)| *m == model) => found.push((model, result)),
                ProbeLine::AllFailed(error) => return Err(error),
                _ => {}
            }
        }
        Ok::<(), String>(())
    };
    let outcome = tokio::time::timeout(timeout, read).await;
    if let Some(pid) = child.id() {
        crate::runs::sidecar::kill_process_group(pid);
    }
    let _ = child.kill().await;
    let unanswered = match outcome {
        Ok(Ok(())) => "no answer".to_string(),
        Ok(Err(error)) => error,
        Err(_) => "timed out".to_string(),
    };
    models
        .iter()
        .map(|m| {
            let answer = answers.iter().find(|(a, _)| a == m).map(|(_, r)| r.clone());
            (m.clone(), answer.unwrap_or_else(|| Err(unanswered.clone())))
        })
        .collect()
}

/// The real probe: the app's node and sidecar dir (settings, as the usage probe reads them).
pub(crate) async fn probe_cli(ask: ProbeAsk) -> Answers {
    let all = |error: &str| ask.models.iter().map(|m| (m.clone(), Err(error.to_owned()))).collect();
    let Some(app) = super::claude_window_reading::app() else { return all("app not started") };
    let rows = match sqlx::query("SELECT key, value FROM settings").fetch_all(&ask.db).await {
        Ok(rows) => rows,
        Err(e) => return all(&format!("settings: {e}")),
    };
    let (mut node_path, mut sidecar_path, mut claude_path) = ("node".to_string(), String::new(), "claude".to_string());
    for row in &rows {
        let value: String = row.get("value");
        match row.get::<String, _>("key").as_str() {
            "node_path" => node_path = value,
            "sidecar_path" => sidecar_path = value,
            "claude_path" => claude_path = value,
            _ => {}
        }
    }
    let (node_bin, index) = match resolve_sidecar(app, &node_path, &sidecar_path) {
        Ok(found) => found,
        Err(e) => return all(&e),
    };
    // Beside the sidecar's entry: absent before RT-75, or next to a custom `sidecar_path`.
    let script = index.with_file_name("context-probe.mjs");
    if !script.is_file() {
        return all("context-probe.mjs not found beside the sidecar");
    }
    let mut cmd = probe_command(&node_bin, &script, &claude_path, &ask.config, &std::env::temp_dir());
    augment_command_path(&mut cmd);
    run_probe(cmd, &ask.models, PROBE_TIMEOUT).await
}

#[cfg(test)]
#[path = "claude_window_probe_tests.rs"]
mod tests;
