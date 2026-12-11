use super::run_codex_account::set_run_codex_account_inner;
use crate::commands::github::RunRecord;
use crate::db::Db;
use crate::runs::broker::{audit, BrokerHandle};
use crate::runs::generation::{RegistryGen, StopWait};
use crate::runs::sidecar::{
    apply_claude_config_dir, apply_codex_home, apply_mcp_tool_timeout, augment_command_path,
    detach_sidecar_process_group, drain_sidecar, kill_process_group, resolve_codex_sidecar,
    resolve_sidecar, sdk_permission_mode,
};
use crate::runs::ssh_access::{self, SshAccessGuard};
use crate::runs::stdin_writer::{SendOutcome, SidecarInput};
use crate::runs::turn_timing::SpawnMarks;
use crate::runs::{codex_plan_mode, BrokerRunCtx, BrokerRunGuard, BrokerRuns, LogBuf, QueuedPrompt, RunHandles, RunRegistry, TurnGate};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tokio::process::Command;
use tokio::sync::Mutex as TokioMutex;
use uuid::Uuid;
mod account;
mod cancel;
mod log_page;
mod log_records;
mod resume;
mod send;
mod slash_refresh;
mod start;
mod start_wiring;
mod trash_ops;
use super::{run_keep, sessions, skill_proposals, transcript_lines};
pub use account::{set_run_claude_account, set_run_claude_account_inner, set_run_codex_account};
pub use cancel::*;
pub use log_page::{get_run_log, get_run_log_forward, get_run_log_page, get_run_log_path, get_run_log_revision, LogSource, RunLogRevision};
pub(crate) use log_page::{build_revision, fetch_run_log_row, resolve_log_source, stat_file};
pub use log_records::{get_run_tool_records, get_run_user_records, search_run_log, RunLogHit, RunLogSearch};
pub(crate) use log_records::{find_match, match_snippet, record_texts};
pub(crate) use resume::resume_run_with;
pub use send::*;
pub use slash_refresh::refresh_codex_slash;
pub(crate) use start::start_run_inner;
pub(crate) use start_wiring::{engine_of_model, fallback_effort, is_valid_permission_mode, resolve_effort, resolve_permission_mode, resolve_shim_dir, wire_tool_broker, EFFORT_LEVELS};
use start_wiring::{assemble_run_mcp, fallback_model, resolve_engine, resolve_model_for_engine, wire_broker};
pub use trash_ops::{purge_run, restore_run, trash_all_runs, trash_run};
pub(crate) use trash_ops::{delete_run_tree, is_plain_session_id, notify_trash_changed, prune_run_audit, purge_project_runs, purge_run_tree, run_in_trash, trash_run_tree, DeleteOutcome};
#[cfg(test)]
pub(crate) use trash_ops::{delete_run_inner, restore_run_inner, trash_all_runs_inner};

/// A pasted/attached image carried on a user turn. `data` is raw base64 (no
/// `data:` prefix). Both sidecars accept base64: Claude as an image content
/// block, Codex as a `data:` URL `image_url` input item — so no temp file.
#[derive(Debug, Clone, Deserialize)]
pub struct ImageAttachment {
    pub media_type: String,
    pub data: String,
}

#[derive(Debug, Deserialize)]
pub struct StartRunPayload {
    pub run_id: String,
    pub engine_override: Option<String>,
    /// Per-run override of permission mode. When None we fall back to the
    /// project's default, else settings.default_permission_mode.
    pub permission_mode_override: Option<String>,
    /// Custom user prompt to use instead of the default analyze/review template.
    /// The file reference is still appended automatically.
    pub prompt_override: Option<String>,
    /// Per-run model override. When None/empty we fall back to the run's own
    /// model, else the project's, else the per-engine default model setting
    /// (claude_model / codex_model); empty means engine default.
    pub model_override: Option<String>,
    /// Per-run reasoning effort. When None/empty we fall back to the run's own,
    /// else the project's, else the `default_effort` setting; empty there means
    /// the engine's default.
    #[serde(default)]
    pub effort_override: Option<String>,
    /// Per-run response style (UX-17): a built-in key or a style id. When
    /// None/empty the run keeps its own stored style, else the default style.
    #[serde(default)]
    pub style_override: Option<String>,
    /// Images pasted into the composer for the first turn.
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
    /// Proceed even when the global token budget is exceeded (user confirmed).
    #[serde(default)]
    pub override_budget: bool,
    /// Extra text appended to the system prompt, on top of any git-account
    /// context. Used by the Conductor to inject role/orchestration framing.
    #[serde(default)]
    pub append_system_prompt: Option<String>,
    /// When set, this run is a Conductor: inject the loopback `conductor` MCP
    /// server (Streamable HTTP) carrying this bearer token so the run can drive
    /// worker sessions via the `session_*` tools. `None` for ordinary runs.
    #[serde(default)]
    pub conductor_token: Option<String>,
    /// Nobody watches this turn: a schedule fired it or Remote Control started
    /// it. It gets the `runs::unattended` limits.
    #[serde(default)]
    pub unattended: bool,
}

/// JSON the sidecar consumes on its `prompt` line: a flat array of
/// `{ media_type, data }` the sidecar formats per engine.
pub(crate) fn images_payload(images: &[ImageAttachment]) -> Vec<serde_json::Value> {
    images
        .iter()
        .map(|img| serde_json::json!({ "media_type": img.media_type, "data": img.data }))
        .collect()
}

/// Stream-json `content` for the persisted log. With images, content becomes a
/// block array (Claude-shaped image blocks) so the history view re-renders the
/// thumbnails; without images it stays a plain string for back-compat.
fn log_user_content(text: &str, images: &[ImageAttachment]) -> serde_json::Value {
    if images.is_empty() {
        return serde_json::Value::String(text.to_string());
    }
    let mut blocks: Vec<serde_json::Value> = Vec::new();
    if !text.is_empty() {
        blocks.push(serde_json::json!({ "type": "text", "text": text }));
    }
    for img in images {
        blocks.push(serde_json::json!({
            "type": "image",
            "source": { "type": "base64", "media_type": img.media_type, "data": img.data },
        }));
    }
    serde_json::Value::Array(blocks)
}

/// The persisted log's record of a prompt Puppeteer handed the engine: the
/// stream-json user message the history view renders (the engines do not echo
/// it), with the Rewind snapshot `turn` taken just before it, if any.
fn prompt_log_line(text: &str, images: &[ImageAttachment], turn: Option<i64>) -> String {
    quoted_prompt_log_line(text, images, turn, None)
}

/// [`prompt_log_line`] of a prompt that carried structured quotes: the record
/// names them (`quote_set`, see `runs::quotes`) so the history view shows them
/// as cards on the message.
pub(crate) fn quoted_prompt_log_line(text: &str, images: &[ImageAttachment], turn: Option<i64>, quote_set: Option<&str>) -> String {
    let mut line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": log_user_content(text, images) } });
    if let Some(turn) = turn {
        line["turn"] = serde_json::Value::from(turn);
    }
    if let Some(set) = quote_set {
        line["quote_set"] = serde_json::Value::from(set);
    }
    format!("{line}\n")
}

/// The persisted log's record of a steer ([`steer_run`]): rendered like a
/// prompt, but marked `steer` and never given a `turn` — it is no turn of its
/// own, so Rewind must neither cut there nor count it (`runs::rewind`).
fn steer_log_line(text: &str, images: &[ImageAttachment]) -> String {
    let line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": log_user_content(text, images) }, "steer": true });
    format!("{line}\n")
}

/// [`steer_log_line`] of a steer the engine took, from the sidecar's
/// `_puppeteer_steered` report, which echoes the steer it was handed.
pub(crate) fn steered_log_line(steered: &serde_json::Value) -> String {
    let text = steered.get("text").and_then(|t| t.as_str()).unwrap_or("");
    let images: Vec<ImageAttachment> = steered
        .get("images")
        .and_then(|i| serde_json::from_value(i.clone()).ok())
        .unwrap_or_default();
    steer_log_line(text, &images)
}

async fn claude_usage_capture_mode(db: &Db, claude_account_id: Option<&str>) -> &'static str {
    match crate::commands::stats::budget_status_for(db, "claude", claude_account_id).await {
        Ok(status) if status.source == "plan" && (status.is_warning || status.is_over) => "warning",
        _ => "normal",
    }
}

/// Hand a Claude run its fallback model (AC-17): the `claude_fallback_model`
/// setting, [`DEFAULT_CLAUDE_FALLBACK_MODEL`](crate::commands::settings::DEFAULT_CLAUDE_FALLBACK_MODEL)
/// while it is unset, none when it is "". The sidecar leaves it out when it is
/// the run's model or the run is a side task.
fn apply_claude_fallback_model(cmd: &mut Command, setting: Option<&str>) {
    let model = setting.unwrap_or(crate::commands::settings::DEFAULT_CLAUDE_FALLBACK_MODEL).trim();
    if !model.is_empty() {
        cmd.env("PUPPETEER_FALLBACK_MODEL", model);
    }
}

#[tauri::command]
pub async fn start_run(
    app: AppHandle,
    webview: tauri::Webview,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    payload: StartRunPayload,
) -> Result<(), String> {
    let payload = crate::remote::permission_ceiling::start_payload(&app, &webview, db.inner(), payload).await?;
    start_run_inner(app, db.inner().clone(), registry.inner().clone(), payload).await
}

/// How long a Stop waits for the engine to end its turn, and then for the
/// sidecar to exit, before it kills the sidecar.
pub(crate) const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Refusal of new input while a Stop waits for the turn to end.
pub(crate) const STOPPING_REFUSED: &str = "run is stopping";

/// The prompt of the turn now starting reached the sidecar's input: the mark
/// the turn's `turn_timing` counts its first token and its length from.
async fn mark_prompt_sent(registry: &RunRegistry, run_id: &str) {
    if let Some(handle) = registry.lock().await.get_mut(run_id) {
        handle.turn_gate.prompt_at = Some(std::time::Instant::now());
    }
}

/// How many MCP servers an assembled map hands the sidecar (`Null`: none).
fn server_count(mcp: &serde_json::Value) -> usize {
    mcp.as_object().map_or(0, |servers| servers.len())
}

#[derive(Debug, Deserialize)]
pub struct RespondPermissionPayload {
    pub run_id: String,
    pub request_id: String,
    pub decision: String,
    #[serde(default)]
    pub reason: Option<String>,
    /// AskUserQuestion answers (question text -> answer string). Folded into the
    /// tool's `updatedInput` by the sidecar so the model receives the selection.
    #[serde(default)]
    pub answers: Option<serde_json::Value>,
    /// Optional freeform text the user typed instead of a structured option.
    #[serde(default)]
    pub response: Option<String>,
    /// The user picked "always" (or the decision came from a standing
    /// allow-list). Forwarded to the sidecar so an engine with its own
    /// session-scoped approval cache (codex `acceptForSession`) can stop
    /// re-asking. Remote decisions are once-only (BR-016/AC-17) and never set it.
    #[serde(default)]
    pub remember: bool,
    /// The webview answered from the project's standing allow / deny list, not
    /// a person. Only labels the audit record (AC-22).
    #[serde(default)]
    pub auto_rule: bool,
}

#[tauri::command]
pub async fn respond_permission(
    app: AppHandle,
    webview: tauri::Webview,
    registry: State<'_, RunRegistry>,
    broker_approvals: State<'_, crate::runs::BrokerApprovals>,
    payload: RespondPermissionPayload,
) -> Result<(), String> {
    let (run_id, request_id) = (payload.run_id.clone(), payload.request_id.clone());
    // The bridge label is the one fact about a caller the backend can trust, so
    // a remote desktop is audited as remote whatever its payload says.
    let origin = if crate::remote::guard::from_remote_bridge(&webview) {
        audit::Origin::Remote
    } else if payload.auto_rule {
        audit::Origin::AutoRule
    } else {
        audit::Origin::Local
    };
    match respond_permission_inner(registry.inner(), broker_approvals.inner(), payload, origin).await {
        Ok(_) => {}
        // Someone else (a paired phone) answered first; the prompt is gone
        // either way, so there is nothing to report or to republish.
        Err(e) if e == PERMISSION_ALREADY_HANDLED => return Ok(()),
        Err(e) => return Err(e),
    }
    // Answered here: a paired phone still shows the prompt (its Inbox lists
    // every run's), so tell it to drop it. No-op with Remote Control off.
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::PermissionResolved { run_id, request_id });
    }
    Ok(())
}

/// Error of [`respond_permission_inner`] when the request is no longer open:
/// another surface answered it first, or it was withdrawn.
pub(crate) const PERMISSION_ALREADY_HANDLED: &str = "permission already handled";

/// Core of [`respond_permission`] over concrete refs so background tasks (the
/// Remote Control host agent, FR-007) can reuse the exact same permission-answer
/// path without a Tauri `State`. Same contract as the command.
///
/// The request is CLAIMED first (taken out of the pending store), so when the
/// desktop and a phone answer at once exactly one reaches the sidecar; the
/// other gets [`PERMISSION_ALREADY_HANDLED`] and writes nothing. A delivery
/// failure puts the request back so it can be retried. A delivered answer is
/// audited once, from `origin` (AC-22). Returns the request.
pub(crate) async fn respond_permission_inner(
    registry: &RunRegistry,
    broker_approvals: &crate::runs::BrokerApprovals,
    payload: RespondPermissionPayload,
    origin: audit::Origin,
) -> Result<crate::runs::permission::PermissionRequestEvent, String> {
    if !matches!(payload.decision.as_str(), "allow" | "deny" | "ask") {
        return Err(format!("unknown permission decision: {}", payload.decision));
    }
    let Some(claimed) =
        crate::runs::permission::take_pending(&payload.run_id, &payload.request_id)
    else {
        return Err(PERMISSION_ALREADY_HANDLED.to_string());
    };
    // GĐ3: a broker-side `Ask` (gh/glab) registers its request_id here. If this
    // response matches one, resolve its oneshot and return — the sidecar knows
    // nothing about it, so we must NOT route it over stdin. Non-matching ids fall
    // through to the unchanged sidecar path below.
    {
        let mut pending = broker_approvals.lock().await;
        if let Some(tx) = pending.remove(&payload.request_id) {
            let _ = tx.send(crate::runs::BrokerAnswer::of(&payload, origin));
            audit_answer(&claimed.event, &payload, origin);
            return Ok(claimed.event);
        }
    }
    // Route the decision back to the sidecar's canUseTool callback over stdin.
    let line = permission_response_line(&payload, origin);
    if let Err(e) = write_run_stdin(
        registry,
        &payload.run_id,
        &line,
        "run is not accepting input",
    )
    .await
    {
        crate::runs::permission::restore_pending(claimed);
        return Err(e);
    }
    audit_answer(&claimed.event, &payload, origin);
    codex_plan_mode::after_answer(registry, &claimed, &payload.decision).await;
    Ok(claimed.event)
}

/// The `permission_response` line for the sidecar. `origin` says whether the
/// answer came from this desktop (a standing choice applied here included) or
/// a remote surface: codex denies a local answer with `decline` (the turn goes
/// on) and a remote one with `cancel` (AC-16).
fn permission_response_line(payload: &RespondPermissionPayload, origin: audit::Origin) -> String {
    let origin = if origin == audit::Origin::Remote { "remote" } else { "local" };
    format!(
        "{}\n",
        serde_json::json!({
            "type": "permission_response",
            "requestId": payload.request_id,
            "decision": payload.decision,
            "reason": payload.reason,
            "answers": payload.answers,
            "response": payload.response,
            "remember": payload.remember,
            "origin": origin,
        })
    )
}

fn audit_answer(
    event: &crate::runs::permission::PermissionRequestEvent,
    payload: &RespondPermissionPayload,
    origin: audit::Origin,
) {
    let decision = audit::decision_label(&payload.decision, payload.remember, origin);
    audit::tool_decision(event, decision, origin);
}

/// Queue one NDJSON line for a live run's sidecar and wait (bounded) for it to
/// be written. The registry lock is held only to clone the run's input handle.
/// A timeout never cancels the write or closes the input: it returns `Queued`
/// and callers carry on as if written (see `stdin_writer`), except the
/// Conductor turn origin, which waits for `Written` (`runs::turn_sender`).
pub(crate) async fn write_run_stdin(
    registry: &RunRegistry,
    run_id: &str,
    line: &str,
    not_accepting: &str,
) -> Result<SendOutcome, String> {
    let input = {
        let reg = registry.lock().await;
        let handle = reg
            .get(run_id)
            .ok_or_else(|| "run not active".to_string())?;
        handle
            .stdin
            .clone()
            .ok_or_else(|| not_accepting.to_string())?
    };
    let sent = input.send(line.to_string()).await;
    if sent == Ok(SendOutcome::Queued) {
        tracing::warn!(event = "stdin_ack_timeout", run_id = %run_id);
    }
    sent
}

/// Hand a freshly started run's first turn to its input writer. Never waits
/// for the write: the run is already registered (cancellable) and drained, and
/// a sidecar that doesn't read raises the input-stalled notice instead.
fn queue_first_prompt(input: Option<&SidecarInput>, first_line: Option<String>) {
    if let (Some(input), Some(line)) = (input, first_line) {
        // Only fails when the input is already closed (the sidecar died at
        // startup); the drain reports that run's end. Logged for diagnosis.
        if let Err(e) = input.queue(line) {
            tracing::warn!("failed to queue first prompt for sidecar: {}", e);
        }
    }
}

/// Surface a sidecar that stopped reading its input (a write blocked for long)
/// as a liveness notice with a stop action, and clear it once the write lands.
fn input_stall_hook(app: &AppHandle, run_id: &str) -> crate::runs::stdin_writer::StallHook {
    use tauri::Emitter;
    let app = app.clone();
    let run_id = run_id.to_string();
    Box::new(move |stalled| {
        let topic = format!("run:attention:{}", run_id);
        let payload = if stalled {
            let message = "The session is not reading its input (a message to it has been waiting). It may be busy or stuck — stop the session if it doesn't recover.";
            let _ = app.emit(
                &format!("run:output:{}", run_id),
                serde_json::json!({ "run_id": run_id, "line": format!("⚠ {}", message), "is_stderr": false, "level": "warn" }),
            );
            serde_json::json!({
                "run_id": run_id, "key": "input_stalled", "kind": "input_stalled",
                "message": message, "params": {}, "active": true,
            })
        } else {
            serde_json::json!({ "run_id": run_id, "key": "input_stalled", "active": false })
        };
        let _ = app.emit(&topic, payload);
    })
}

/// Permission requests a live run is still blocked on. Lets a webview listener
/// that attached (or re-attached) after the `run:permission_request` event was
/// emitted recover prompts it never received, instead of leaving the run hung.
#[tauri::command]
pub async fn list_pending_permissions(
    run_id: String,
) -> Result<Vec<crate::runs::permission::PermissionRequestEvent>, String> {
    Ok(crate::runs::permission::pending_for(&run_id)
        .into_iter()
        .map(|p| p.event)
        .collect())
}

/// Ids of every run whose sidecar is still registered (alive). The webview uses
/// it to reconcile sessions it still shows as "running" after missing their
/// `run:done` (e.g. the run ended before its listener attached).
#[tauri::command]
pub async fn list_live_runs(registry: State<'_, RunRegistry>) -> Result<Vec<String>, String> {
    Ok(registry.lock().await.keys().cloned().collect())
}

/// Row fields every log-resolving command needs.
pub(crate) struct RunLogRow {
    output_path: Option<String>,
    engine: Option<String>,
    session_id: Option<String>,
    transcript_path: Option<String>,
    project_path: String,
    /// Codex rollout stores to look in when `transcript_path` is gone (empty
    /// for other engines).
    codex_roots: Vec<PathBuf>,
}

/// The transcript this run mirrors, when it has one.
fn resolve_transcript(row: &RunLogRow) -> Option<PathBuf> {
    row.transcript_path
        .as_ref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(
            || match (row.engine.as_deref(), row.session_id.as_deref()) {
                (Some("claude"), Some(sid)) => {
                    crate::commands::sessions::claude_sessions_dir(&row.project_path)
                        .map(|d| d.join(format!("{}.jsonl", sid)))
                        .filter(|p| p.is_file())
                }
                (Some("codex"), Some(sid)) => {
                    crate::commands::codex_sessions::codex_session_file_in(&row.codex_roots, sid)
                }
                _ => None,
            },
        )
}

/// How far into the file to look for the `system` init line.
const PREAMBLE_SCAN_BYTES: u64 = 256 * 1024;

/// Find the run's `system` init record near the start of the file.
fn read_preamble(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; PREAMBLE_SCAN_BYTES as usize];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    let mut first_json: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with("[stderr]") || line.starts_with("[log:") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty == "system" {
            return Some(line.to_string());
        }
        if first_json.is_none() {
            first_json = Some(line.to_string());
        }
    }
    // No system line in the scanned prefix — the first JSON record at least keeps
    // the parser's "this really is a stream log" check satisfied.
    first_json
}

/// Walk backwards from `before`, collecting whole records.
///
/// Returns `(records oldest-first, byte offset the first record starts at)`.
///
/// `max_bytes` is a soft cap, not a window size: a single record can legitimately
/// exceed it (a user turn carrying a pasted image is raw base64 and routinely
/// runs to megabytes), so the walk always yields at least one complete record
/// before the cap can stop it. Reading a fixed number of trailing bytes would
/// have sliced such a record in half.
fn read_records_backwards(
    path: &Path,
    before: u64,
    max_records: usize,
    max_bytes: u64,
) -> std::io::Result<(Vec<String>, u64)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let end = before.min(len);
    if end == 0 || max_records == 0 {
        return Ok((Vec::new(), 0));
    }

    const CHUNK: u64 = 64 * 1024;
    let mut region_start = end;
    let mut buf: Vec<u8> = Vec::new();

    loop {
        let next_start = region_start.saturating_sub(CHUNK);
        let read_len = (region_start - next_start) as usize;
        if read_len == 0 {
            break;
        }
        let mut chunk = vec![0u8; read_len];
        f.seek(SeekFrom::Start(next_start))?;
        f.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&buf);
        buf = chunk;
        region_start = next_start;

        if region_start == 0 {
            break;
        }

        // How many WHOLE records the buffer currently holds. Every '\n'
        // terminates one, but while the region starts mid-file the first of them
        // closes a record whose head we never read — that one gets discarded, so
        // it must not be counted. Bytes after the final '\n' are a whole record
        // too (the file's last line, when it isn't newline-terminated).
        let newlines = buf.iter().filter(|b| **b == b'\n').count();
        let trailing = usize::from(buf.last().map(|b| *b != b'\n').unwrap_or(false));
        let complete = newlines.saturating_sub(1) + trailing;

        if complete >= max_records {
            break;
        }
        // Soft byte cap — only allowed to stop the walk once at least one whole
        // record is in hand. Without that condition a record longer than the cap
        // would end the walk with nothing to return, and paging could never get
        // past it.
        if buf.len() as u64 >= max_bytes && complete >= 1 {
            break;
        }
    }

    // Record starts within `buf`. When the region begins mid-file, byte 0 is the
    // tail of a record whose head we never read — skip it.
    let mut starts: Vec<usize> = Vec::new();
    if region_start == 0 {
        starts.push(0);
    }
    for (i, b) in buf.iter().enumerate() {
        if *b == b'\n' {
            starts.push(i + 1);
        }
    }

    let mut segs: Vec<(usize, usize)> = Vec::new();
    for (i, s) in starts.iter().enumerate() {
        // Each record ends just before the next record's start (i.e. at its
        // newline); the final one runs to the end of the region.
        let e = starts.get(i + 1).map(|n| n - 1).unwrap_or(buf.len());
        if e > *s {
            segs.push((*s, e));
        }
    }
    if segs.is_empty() {
        return Ok((Vec::new(), region_start));
    }
    let take_from = segs.len().saturating_sub(max_records);
    let kept = &segs[take_from..];
    let cursor = region_start + kept[0].0 as u64;
    let records = kept
        .iter()
        .map(|(s, e)| {
            String::from_utf8_lossy(&buf[*s..*e])
                .trim_end_matches('\r')
                .to_string()
        })
        .collect();
    Ok((records, cursor))
}

/// Forward sibling of `read_records_backwards`: whole records starting AT `after`
/// (a record boundary — a cursor from a previous read) reading toward EOF.
/// Returns the records and the byte offset just past the last one, which the
/// next forward read resumes from.
fn read_records_forward(
    path: &Path,
    after: u64,
    max_records: usize,
    max_bytes: u64,
) -> std::io::Result<(Vec<String>, u64)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let start = after.min(len);
    if start >= len || max_records == 0 {
        return Ok((Vec::new(), len));
    }
    f.seek(SeekFrom::Start(start))?;

    const CHUNK: usize = 64 * 1024;
    let mut chunk = vec![0u8; CHUNK];
    let mut buf: Vec<u8> = Vec::new();
    let mut records: Vec<String> = Vec::new();
    // Bytes of COMPLETE records consumed (newline included), so the cursor lands
    // on the next record's first byte.
    let mut consumed: u64 = 0;
    let mut done = false;

    while !done {
        let n = f.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            consumed += line.len() as u64;
            let s = String::from_utf8_lossy(&line[..line.len() - 1])
                .trim_end_matches('\r')
                .to_string();
            if !s.is_empty() {
                records.push(s);
            }
            if records.len() >= max_records || (consumed >= max_bytes && !records.is_empty()) {
                done = true;
                break;
            }
        }
    }
    // The file's final record isn't newline-terminated — include it if there's
    // still room (and we didn't already stop on a limit).
    if !done && records.len() < max_records && !buf.is_empty() {
        let s = String::from_utf8_lossy(&buf)
            .trim_end_matches('\r')
            .to_string();
        if !s.is_empty() {
            consumed += buf.len() as u64;
            records.push(s);
        }
    }

    Ok((records, start + consumed))
}

pub mod subagents;

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// Prop gating `search_run_log` (and the find bar it backs).
pub const FIND_IN_PAGE_FEATURE: &str = "text_tools.find_in_page";

/// Scan a log file for records whose text ([`record_texts`]) contains `query`.
/// Offsets are counted the way `get_run_user_records` counts them, so each one
/// is a valid forward-read cursor.
fn search_log_file(
    path: &Path,
    query: &str,
    case_sensitive: bool,
    max_hits: usize,
) -> std::io::Result<RunLogSearch> {
    use std::io::{BufRead, BufReader};

    let mut hits: Vec<RunLogHit> = Vec::new();
    let mut truncated = false;
    if query.is_empty() {
        return Ok(RunLogSearch { hits, truncated });
    }
    let file = fs::File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut offset: u64 = 0;
    let mut raw: Vec<u8> = Vec::new();
    loop {
        raw.clear();
        let n = reader.read_until(b'\n', &mut raw)?;
        if n == 0 {
            break;
        }
        let start = offset;
        offset += n as u64;

        let line = String::from_utf8_lossy(&raw[..n]);
        let line = line.trim_end_matches('\n').trim_end_matches('\r');
        // Cheap reject before paying for a JSON parse.
        if !line.contains("\"user\"") && !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let hit = record_texts(&v).into_iter().find_map(|text| {
            find_match(&text, query, case_sensitive).map(|(s, e)| match_snippet(&text, s, e))
        });
        if let Some(snippet) = hit {
            if hits.len() == max_hits {
                truncated = true;
                break;
            }
            hits.push(RunLogHit { offset: start, snippet });
        }
    }
    Ok(RunLogSearch { hits, truncated })
}

/// Source-run fields needed to clone a run into a new `fetched` record.
struct ClonableRun {
    project_id: String,
    repo_id: Option<String>,
    run_type: String,
    ref_number: Option<i64>,
    /// Resolved, existing input markdown path (issue/PR details).
    resolved_input: String,
    engine: String,
    claude_account_id: Option<String>,
    codex_account_id: Option<String>,
}

/// Source-run fields needed for cross-engine handoff. Unlike rerun, a handoff
/// can originate from a standalone chat session, which intentionally has no
/// input markdown file.
struct HandoffSourceRun {
    project_id: String,
    repo_id: Option<String>,
    run_type: String,
    ref_number: Option<i64>,
    input_path: Option<String>,
    engine: String,
    project_path: String,
    title: Option<String>,
    /// The engine's session id and the cwd it ran in: where its Claude session
    /// JSONL lives (the Codex import experiment, `runs::handoff`).
    session_id: Option<String>,
    worktree_path: Option<String>,
    session_cwd: Option<String>,
}

/// Load a run and resolve its original input markdown so it can be re-run or
/// handed off to another engine without re-fetching from GitHub.
async fn load_clonable_run(db: &sqlx::SqlitePool, run_id: &str) -> Result<ClonableRun, String> {
    use sqlx::Row;

    let row = sqlx::query(
        "SELECT r.project_id, r.repo_id, r.type, r.ref_number, r.input_path, r.output_path, r.engine, r.status, r.claude_account_id,
                r.codex_account_id, p.path as project_path
         FROM runs r
         JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let project_id: String = row.get("project_id");
    let repo_id: Option<String> = row.get("repo_id");
    let run_type: String = row.get("type");
    let ref_number: Option<i64> = row.get("ref_number");
    let stored_input: Option<String> = row.get("input_path");
    let stored_output: Option<String> = row.get("output_path");
    let status: String = row.get("status");
    let engine: String = row.get("engine");
    let claude_account_id: Option<String> = row.get("claude_account_id");
    let codex_account_id: Option<String> = row.get("codex_account_id");
    let project_path: String = row.get("project_path");

    // Resolve input file: prefer stored input_path, else output_path (only valid
    // when status='fetched'), else derive from run_type+ref_number for issues.
    let resolved_input = stored_input
        .or_else(|| {
            if status == "fetched" {
                stored_output
            } else {
                None
            }
        })
        .or_else(|| {
            if run_type == "analyze_issue" {
                ref_number.map(|n| {
                    crate::data_root::get()
                        .issue_fallback_file(&project_path, n)
                        .to_string_lossy()
                        .to_string()
                })
            } else {
                None
            }
        })
        .ok_or("Cannot locate original input file — please fetch this PR/issue again")?;

    if !Path::new(&resolved_input).exists() {
        return Err(format!(
            "Input file no longer exists: {} — please fetch again",
            resolved_input
        ));
    }

    Ok(ClonableRun {
        project_id,
        repo_id,
        run_type,
        ref_number,
        resolved_input,
        engine,
        claude_account_id,
        codex_account_id,
    })
}

/// Load a run for cross-engine handoff. Free-form session runs have no input
/// file, so keep their input nullable; issue/PR runs still resolve and validate
/// their cached markdown because `start_run` needs it.
async fn load_handoff_source_run(
    db: &sqlx::SqlitePool,
    run_id: &str,
) -> Result<HandoffSourceRun, String> {
    use sqlx::Row;

    let row = sqlx::query(
        "SELECT r.project_id, r.repo_id, r.type, r.ref_number, r.input_path, r.output_path, r.engine, r.status,
                r.title, r.session_id, r.worktree_path, r.session_cwd, p.path as project_path
         FROM runs r
         JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let project_id: String = row.get("project_id");
    let repo_id: Option<String> = row.get("repo_id");
    let run_type: String = row.get("type");
    let ref_number: Option<i64> = row.get("ref_number");
    let stored_input: Option<String> = row.get("input_path");
    let stored_output: Option<String> = row.get("output_path");
    let status: String = row.get("status");
    let engine: String = row.get("engine");
    let project_path: String = row.get("project_path");
    let title: Option<String> = row.get("title");
    let session_id: Option<String> = row.get("session_id");
    let worktree_path: Option<String> = row.get("worktree_path");

    let input_path = if run_type == "session" {
        None
    } else {
        let resolved_input = stored_input
            .or_else(|| {
                if status == "fetched" {
                    stored_output
                } else {
                    None
                }
            })
            .or_else(|| {
                if run_type == "analyze_issue" {
                    ref_number.map(|n| {
                        crate::data_root::get()
                            .issue_fallback_file(&project_path, n)
                            .to_string_lossy()
                            .to_string()
                    })
                } else {
                    None
                }
            })
            .ok_or("Cannot locate original input file — please fetch this PR/issue again")?;

        if !Path::new(&resolved_input).exists() {
            return Err(format!(
                "Input file no longer exists: {} — please fetch again",
                resolved_input
            ));
        }

        Some(resolved_input)
    };

    Ok(HandoffSourceRun {
        project_id,
        repo_id,
        run_type,
        ref_number,
        input_path,
        engine,
        project_path,
        title,
        session_id,
        worktree_path,
        session_cwd: row.get("session_cwd"),
    })
}

/// Create a new run record by cloning an existing one. Reuses the original input
/// markdown file so the AI can be re-executed without re-fetching from GitHub.
/// Returns the newly created RunRecord (status='fetched'); the frontend then
/// calls start_run with the new id.
#[tauri::command]
pub async fn rerun_run(db: State<'_, Db>, run_id: String) -> Result<RunRecord, String> {
    let src = load_clonable_run(db.inner(), &run_id).await?;

    let new_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, claude_account_id, codex_account_id, input_path, output_path, created_at)
         VALUES (?, ?, ?, ?, ?, 'fetched', ?, ?, ?, ?, ?, ?)",
    )
    .bind(&new_id)
    .bind(&src.project_id)
    .bind(&src.repo_id)
    .bind(&src.run_type)
    .bind(src.ref_number)
    .bind(&src.engine)
    .bind(&src.claude_account_id)
    .bind(&src.codex_account_id)
    .bind(&src.resolved_input)
    .bind(&src.resolved_input)
    .bind(&now)
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(RunRecord {
        id: new_id,
        project_id: src.project_id,
        repo_id: src.repo_id,
        run_type: src.run_type,
        ref_number: src.ref_number,
        status: "fetched".to_string(),
        engine: src.engine,
        model: None,
        input_path: Some(src.resolved_input.clone()),
        output_path: Some(src.resolved_input),
        session_id: None,
        claude_account_id: src.claude_account_id,
        codex_account_id: src.codex_account_id,
        started_at: None,
        finished_at: None,
        created_at: now,
        last_activity_at: None,
        title: None,
        pinned: false,
        protected: false,
        role: None,
        conductor_run_id: None,
        style: None, effort: None,
        forked_from_run_id: None, end_reason: None, flag_id: None, worktree_path: None, archived_at: None, unread_at: None,
    })
}

/// [`create_handoff_run`] is refused while it is off (`features::require`).
pub const HANDOFF_FEATURE: &str = "sessions.handoff";

#[derive(Debug, Serialize, Clone)]
pub struct HandoffResult {
    pub run: RunRecord,
    /// Absolute path to the written transcript file the new run should read to
    /// pick up where the previous engine left off.
    pub context_path: String,
    /// How many first lines of that file hold the handoff summary, so the new
    /// run is told to read only those; `None` when there is no summary (the
    /// file is the whole transcript, as before AC-19).
    pub summary_lines: Option<usize>,
}

/// Fork the current conversation onto another engine. Clones the source run into
/// a new `fetched` record targeting `target_engine`, and writes the prior
/// conversation to a context file the new run is told to read: a short handoff
/// summary first, then the full transcript (`runs::handoff`). This is a
/// cross-engine *handoff* (Claude↔Codex) — true session resume only works
/// within one engine (see `resume_run`), so context is carried via the file.
#[tauri::command]
pub async fn create_handoff_run(
    app: AppHandle,
    db: State<'_, Db>,
    handoff: State<'_, crate::runs::handoff::HandoffState>,
    run_id: String,
    target_engine: String,
    transcript: String,
) -> Result<HandoffResult, String> {
    crate::features::require(db.inner(), HANDOFF_FEATURE).await?;
    if target_engine != "claude" && target_engine != "codex" {
        return Err(format!("Unknown engine: {target_engine}"));
    }

    let src = load_handoff_source_run(db.inner(), &run_id).await?;

    let new_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();

    // A summary that fails or times out only costs the new run the shortcut:
    // it then reads the whole transcript, as before.
    let summary = match crate::runs::handoff::summarize(&app, db.inner(), handoff.inner(), &transcript).await {
        Ok(text) => Some(text),
        Err(e) => {
            tracing::warn!(event = "handoff_summary_failed", run_id = %run_id, error = %e);
            None
        }
    };

    // Persist the transcript next to the per-run logs so the new run can read it.
    let context_path = crate::data_root::get().handoff_context_file(&src.project_path, &new_id);
    fs::create_dir_all(context_path.parent().unwrap_or(Path::new(""))).map_err(|e| e.to_string())?;
    let (body, summary_lines) = crate::runs::handoff::context_file(&src.engine, summary.as_deref(), &transcript);
    fs::write(&context_path, body).map_err(|e| e.to_string())?;
    let context_path = context_path.to_string_lossy().to_string();

    if crate::runs::handoff::codex_import_enabled() && src.engine == "claude" && target_engine == "codex" {
        let cwd = src.worktree_path.as_deref().or(src.session_cwd.as_deref()).unwrap_or(&src.project_path);
        let source = crate::home::home_dir().and_then(|home| {
            crate::runs::handoff::claude_import_source(Path::new(&home), cwd, src.session_id.as_deref().unwrap_or(""))
        });
        match source {
            Some(path) => handoff.remember_import(&new_id, path),
            None => tracing::info!(event = "handoff_codex_import_skipped", run_id = %run_id, reason = "no Claude session JSONL under ~/.claude/projects"),
        }
    }

    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, input_path, output_path, created_at, title)
         VALUES (?, ?, ?, ?, ?, 'fetched', ?, ?, ?, ?, ?)",
    )
    .bind(&new_id)
    .bind(&src.project_id)
    .bind(&src.repo_id)
    .bind(&src.run_type)
    .bind(src.ref_number)
    .bind(&target_engine)
    .bind(src.input_path.as_deref())
    .bind(src.input_path.as_deref())
    .bind(&now)
    .bind(src.title.as_deref())
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(HandoffResult {
        run: RunRecord {
            id: new_id,
            project_id: src.project_id,
            repo_id: src.repo_id,
            run_type: src.run_type,
            ref_number: src.ref_number,
            status: "fetched".to_string(),
            engine: target_engine,
            model: None,
            input_path: src.input_path.clone(),
            output_path: src.input_path,
            session_id: None,
            claude_account_id: None,
            codex_account_id: None,
            started_at: None,
            finished_at: None,
            created_at: now,
            last_activity_at: None,
            title: src.title,
            pinned: false,
            protected: false,
            role: None,
            conductor_run_id: None,
            style: None, effort: None,
            forked_from_run_id: None, end_reason: None, flag_id: None, worktree_path: None, archived_at: None, unread_at: None,
        },
        context_path,
        summary_lines,
    })
}

/// Create a standalone `session` run not tied to any GitHub issue/PR. Returns a
/// `fetched` RunRecord; the frontend then drives it via `start_run` with the
/// user's first message as the prompt (which also sets the run title).
#[tauri::command]
pub async fn create_session_run(
    db: State<'_, Db>,
    project_id: String,
    engine_override: Option<String>,
) -> Result<RunRecord, String> {
    let engine = match engine_override.filter(|e| !e.trim().is_empty()) {
        Some(e) => e,
        None => crate::commands::session_defaults::default_engine(db.inner(), &project_id).await,
    };

    let new_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at)
         VALUES (?, ?, 'session', 'fetched', ?, ?)",
    )
    .bind(&new_id)
    .bind(&project_id)
    .bind(&engine)
    .bind(&now)
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(RunRecord {
        id: new_id,
        project_id,
        repo_id: None,
        run_type: "session".to_string(),
        ref_number: None,
        status: "fetched".to_string(),
        engine,
        model: None,
        input_path: None,
        output_path: None,
        session_id: None,
        claude_account_id: None,
        codex_account_id: None,
        started_at: None,
        finished_at: None,
        created_at: now,
        last_activity_at: None,
        title: None,
        pinned: false,
        protected: false,
        role: None,
        conductor_run_id: None,
        style: None, effort: None,
        forked_from_run_id: None, end_reason: None, flag_id: None, worktree_path: None, archived_at: None, unread_at: None,
    })
}

/// Rename a run's title (shown in the History list). An empty/whitespace title
/// clears it back to NULL, letting the UI fall back to its derived label.
#[tauri::command]
pub async fn rename_run(db: State<'_, Db>, run_id: String, title: String) -> Result<(), String> {
    let trimmed = title.trim();
    let value: Option<&str> = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    };
    sqlx::query("UPDATE runs SET title = ?, title_auto = 0 WHERE id = ?")
        .bind(value)
        .bind(&run_id)
        .execute(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn global_claude_transcript_path(project_path: &str, session_id: &str) -> Option<PathBuf> {
    let home = crate::home::home_dir()?;
    Some(
        PathBuf::from(home)
            .join(".claude")
            .join("projects")
            .join(crate::commands::sessions::encode_project_dir(project_path))
            .join(format!("{session_id}.jsonl")),
    )
}

fn claude_transcript_path_for_account(
    config_dir: Option<&str>,
    project_path: &str,
    session_id: &str,
) -> Option<PathBuf> {
    match config_dir.map(str::trim).filter(|v| !v.is_empty()) {
        Some(dir) => Some(
            Path::new(dir)
                .join("projects")
                .join(crate::commands::sessions::encode_project_dir(project_path))
                .join(format!("{session_id}.jsonl")),
        ),
        None => global_claude_transcript_path(project_path, session_id),
    }
}

/// The copy to resume from: the recorded one, unless a copy in another store has a
/// later last entry (CA-54) — a short copy would drop the later turns.
async fn find_existing_claude_transcript(
    db: &Db,
    project_path: &str,
    session_id: &str,
    transcript_path: Option<&str>,
) -> Option<PathBuf> {
    let dirs = crate::commands::sessions::claude_sessions_dirs(db, project_path).await;
    crate::commands::sessions::pick_claude_transcript(&dirs, session_id, transcript_path.map(Path::new), None)
}

/// Ensure a resumed Claude session is present in the target account profile.
/// Claude Code stores transcript history under the active `CLAUDE_CONFIG_DIR`;
/// copying the known transcript lets a finished run continue under another
/// account instead of failing because the new profile has never seen that
/// session id.
pub(crate) async fn mirror_claude_transcript_for_account(
    db: &Db,
    project_path: &str,
    session_id: &str,
    transcript_path: Option<&str>,
    target_config_dir: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    let Some(dest) =
        claude_transcript_path_for_account(target_config_dir, project_path, session_id)
    else {
        return Ok(None);
    };
    // The target profile may already hold an older copy (the run used this
    // account before and continued elsewhere since). Refresh it from the run's
    // recorded transcript only when the copy is that transcript's start —
    // resuming the stale copy would drop the later turns, and overwriting a copy
    // with turns of its own would lose those (CA-54; never judged by mtime).
    if dest.is_file() {
        if let Some(live) = transcript_path.map(PathBuf::from).filter(|p| p.is_file()) {
            if live != dest && super::transcript_copies::should_refresh(&live, &dest) {
                fs::copy(&live, &dest).map_err(|e| {
                    format!(
                        "Failed to refresh Claude transcript from {} to {}: {e}",
                        live.display(),
                        dest.display()
                    )
                })?;
            }
        }
        return Ok(Some(dest));
    }

    let Some(src) =
        find_existing_claude_transcript(db, project_path, session_id, transcript_path).await
    else {
        return Ok(None);
    };
    if src == dest {
        return Ok(Some(dest));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(&src, &dest).map_err(|e| {
        format!(
            "Failed to copy Claude transcript from {} to {}: {e}",
            src.display(),
            dest.display()
        )
    })?;
    Ok(Some(dest))
}

/// The Claude account a run actually executes under. A run-level pick wins;
/// with none (`claude_account_id = NULL`, shown as "Default" in the UI) the run
/// follows project → default account, exactly like a fresh start — only when no
/// managed account exists at all does it fall back to the global `~/.claude`.
async fn effective_run_claude_account(
    db: &Db,
    project_id: &str,
    run_account_id: Option<&str>,
) -> Result<Option<crate::commands::claude_accounts::ClaudeRuntimeAccount>, String> {
    let explicit = run_account_id.map(str::trim).filter(|v| !v.is_empty());
    crate::commands::claude_accounts::resolve_runtime_account(db, Some(project_id), explicit)
        .await
}

/// The Codex account a run executes under, as for Claude: its own pick, else
/// project → default account. Only with no Codex account at all is it the
/// global `~/.codex`. A run that ran there moves to the default account on its
/// next turn; resume mirrors its rollout into that home first.
pub(crate) async fn run_codex_account(
    db: &Db,
    project_id: Option<&str>,
    run_account_id: Option<&str>,
) -> Result<Option<crate::commands::codex_accounts::CodexRuntimeAccount>, String> {
    let explicit = run_account_id.map(str::trim).filter(|v| !v.is_empty());
    crate::commands::codex_accounts::resolve_runtime_account(db, project_id, explicit).await
}

/// Ensure a resumed Codex thread's rollout is in the home it resumes under
/// (`None` = `~/.codex`), copying it from the store of the login it last ran
/// with (see [`crate::commands::codex_sessions::mirror_rollout`]).
pub(crate) async fn mirror_codex_rollout_for_account(
    db: &Db,
    session_id: &str,
    transcript_path: Option<&str>,
    target_home: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    let Some(target) = crate::commands::codex_sessions::sessions_root_for(target_home) else {
        return Ok(None);
    };
    let roots = crate::commands::codex_sessions::codex_sessions_roots(db).await;
    let session_id = session_id.to_string();
    let live = transcript_path.map(PathBuf::from);
    tokio::task::spawn_blocking(move || {
        crate::commands::codex_sessions::mirror_rollout(&session_id, live.as_deref(), &roots, &target)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Pin or unpin a run so it sorts to the top of the History list.
#[tauri::command]
pub async fn set_run_pinned(db: State<'_, Db>, run_id: String, pinned: bool) -> Result<(), String> {
    sqlx::query("UPDATE runs SET pinned = ? WHERE id = ?")
        .bind(if pinned { 1 } else { 0 })
        .bind(&run_id)
        .execute(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Protect or unprotect a run so "Clear all" skips it during a bulk cleanup.
#[tauri::command]
pub async fn set_run_protected(
    db: State<'_, Db>,
    run_id: String,
    protected: bool,
) -> Result<(), String> {
    sqlx::query("UPDATE runs SET protected = ? WHERE id = ?")
        .bind(if protected { 1 } else { 0 })
        .bind(&run_id)
        .execute(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn read_run_input(db: State<'_, Db>, run_id: String) -> Result<String, String> {
    use sqlx::Row;
    let row = sqlx::query("SELECT input_path FROM runs WHERE id = ?")
        .bind(&run_id)
        .fetch_one(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    let path: Option<String> = row.get("input_path");
    // Standalone session runs have no input markdown — return empty so the UI
    // simply shows no Content tab rather than an error.
    let Some(path) = path else {
        return Ok(String::new());
    };
    fs::read_to_string(&path).map_err(|e| format!("read {}: {}", path, e))
}

/// Resume a previously completed Claude or Codex run in a new sidecar, on the
/// session (Claude) or thread (Codex) the original run captured. Only valid for
/// runs whose engine is `claude` or `codex` and that captured a session id (or
/// a fork, which takes its source's).
#[tauri::command]
pub async fn resume_run(
    app: AppHandle,
    webview: tauri::Webview,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    permission_mode_override: Option<String>,
    model_override: Option<String>,
    effort_override: Option<String>,
    style_override: Option<String>,
    override_budget: Option<bool>,
) -> Result<(), String> {
    let permission_mode_override =
        crate::remote::permission_ceiling::resume_mode(&app, &webview, db.inner(), &run_id, permission_mode_override).await?;
    resume_run_with(
        app,
        db,
        registry,
        run_id,
        permission_mode_override,
        model_override,
        effort_override,
        style_override,
        override_budget,
        true,
    )
    .await
}

#[cfg(test)]
mod log_page_tests {
    use super::*;
    use std::io::Write;

    fn temp_log(name: &str, content: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "puppeteer_logpage_{}_{}_{}.log",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        p
    }

    /// Enough lines to force the backward walk across several 64KB chunks.
    fn numbered(n: usize, pad: usize) -> String {
        (0..n)
            .map(|i| format!("{}{}\n", i, "x".repeat(pad)))
            .collect()
    }

    #[test]
    fn reads_the_newest_records_in_order() {
        let p = temp_log("tail", "a\nb\nc\nd\ne\n");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 1 << 20).unwrap();
        assert_eq!(recs, vec!["d".to_string(), "e".to_string()]);
        // "d" starts after "a\nb\nc\n" = 6 bytes.
        assert_eq!(cursor, 6);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn paging_backwards_by_cursor_covers_every_record_exactly_once() {
        let p = temp_log("page", "a\nb\nc\nd\ne\n");
        let mut seen: Vec<String> = Vec::new();
        let mut before = u64::MAX;
        loop {
            let (recs, cursor) = read_records_backwards(&p, before, 2, 1 << 20).unwrap();
            if recs.is_empty() {
                break;
            }
            let mut next = recs;
            next.extend(seen);
            seen = next;
            if cursor == 0 {
                break;
            }
            before = cursor;
        }
        assert_eq!(seen, vec!["a", "b", "c", "d", "e"]);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn never_returns_a_partial_record() {
        // 5000 lines of ~200 bytes forces many chunk reads; every returned record
        // must still be whole.
        let content = numbered(5000, 200);
        let p = temp_log("partial", &content);
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert_eq!(recs.len(), 80);
        assert_eq!(recs[79], format!("4999{}", "x".repeat(200)));
        assert_eq!(recs[0], format!("4920{}", "x".repeat(200)));
        // The cursor must land exactly on a record boundary.
        assert_eq!(content.as_bytes()[cursor as usize - 1], b'\n');
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn stops_at_start_of_file_without_dropping_the_first_record() {
        let p = temp_log("head", "first\nsecond\n");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert_eq!(recs, vec!["first".to_string(), "second".to_string()]);
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn returns_a_newest_record_larger_than_the_byte_cap() {
        // A pasted image arrives as one huge base64 record. When it IS the newest
        // record the cap must not stop the walk early, or the caller would get an
        // empty page and paging could never advance past it.
        let big = "z".repeat(300_000);
        let p = temp_log("big_tail", &format!("small\n{}\n", big));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 64 * 1024).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0], "small");
        assert_eq!(recs[1].len(), big.len());
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn byte_cap_stops_early_rather_than_truncating_a_record() {
        // With a whole record already in hand the cap wins, so the oversized
        // record is left for the next page instead of being cut in half.
        let big = "z".repeat(300_000);
        let p = temp_log("big_mid", &format!("small\n{}\ntail\n", big));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 64 * 1024).unwrap();
        assert_eq!(recs, vec!["tail".to_string()]);
        assert!(cursor > 0);

        // …and the next page picks the big record up whole.
        let (older, _) = read_records_backwards(&p, cursor, 2, 64 * 1024).unwrap();
        assert_eq!(older.last().unwrap().len(), big.len());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn handles_a_file_with_no_trailing_newline() {
        let p = temp_log("nonl", "a\nb\nlast-unterminated");
        let (recs, _) = read_records_backwards(&p, u64::MAX, 2, 1 << 20).unwrap();
        assert_eq!(recs, vec!["b".to_string(), "last-unterminated".to_string()]);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn empty_file_yields_nothing() {
        let p = temp_log("empty", "");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert!(recs.is_empty());
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn preamble_finds_the_system_line_past_leading_noise() {
        let p = temp_log(
            "pre",
            "[stderr] starting\n[log:info] warming up\n{\"type\":\"system\",\"model\":\"claude-x\"}\n{\"type\":\"assistant\"}\n",
        );
        let pre = read_preamble(&p).unwrap();
        assert!(pre.contains("\"type\":\"system\""));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn preamble_falls_back_to_the_first_json_record() {
        let p = temp_log("pre2", "[stderr] noise\n{\"type\":\"assistant\"}\n");
        assert_eq!(read_preamble(&p).unwrap(), "{\"type\":\"assistant\"}");
        let _ = fs::remove_file(&p);
    }

    fn user_line(text: &str) -> String {
        format!("{}\n", serde_json::json!({ "type": "user", "message": { "content": text } }))
    }

    fn assistant_line(text: &str) -> String {
        format!(
            "{}\n",
            serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } })
        )
    }

    /// A long session whose only "needle" sits in turn 3, plus records the
    /// search must skip: tool output, thinking, a non-JSON line.
    fn sample_session() -> (String, u64) {
        let mut log = String::from("{\"type\":\"system\",\"subtype\":\"init\"}\n[stderr] needle\n");
        let mut needle_at = 0;
        for i in 0..500 {
            if i == 2 {
                needle_at = log.len() as u64;
                log.push_str(&user_line("Turn 3 asks about the Needle in the haystack"));
            } else {
                log.push_str(&user_line(&format!("turn {}", i + 1)));
            }
            log.push_str(&format!(
                "{}\n",
                serde_json::json!({ "type": "assistant", "message": { "content": [
                    { "type": "thinking", "thinking": "needle" },
                    { "type": "tool_use", "id": "t", "name": "Read", "input": { "file_path": "needle.rs" } },
                ] } })
            ));
            log.push_str(&format!(
                "{}\n",
                serde_json::json!({ "type": "user", "message": { "content": [
                    { "type": "tool_result", "tool_use_id": "t", "content": "needle" },
                ] } })
            ));
            log.push_str(&assistant_line(&format!("reply {}", i + 1)));
        }
        (log, needle_at)
    }

    #[test]
    fn search_finds_a_turn_far_outside_the_tail_window() {
        let (log, needle_at) = sample_session();
        let p = temp_log("search", &log);
        let found = search_log_file(&p, "needle", false, 100).unwrap();
        assert_eq!(found.hits.len(), 1);
        assert!(!found.truncated);
        assert_eq!(found.hits[0].offset, needle_at);
        // The offset is a record boundary a forward read can start from.
        let (recs, _) = read_records_forward(&p, needle_at, 1, 1 << 20).unwrap();
        assert!(recs[0].contains("Needle in the haystack"));
        assert_eq!(found.hits[0].snippet, "Turn 3 asks about the Needle in the haystack");
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn search_with_no_match_or_empty_query_returns_nothing() {
        let (log, _) = sample_session();
        let p = temp_log("search_none", &log);
        assert_eq!(
            search_log_file(&p, "absent", false, 100).unwrap(),
            RunLogSearch { hits: Vec::new(), truncated: false }
        );
        assert!(search_log_file(&p, "", false, 100).unwrap().hits.is_empty());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn search_follows_case_sensitivity() {
        let (log, _) = sample_session();
        let p = temp_log("search_case", &log);
        assert_eq!(search_log_file(&p, "NEEDLE", false, 100).unwrap().hits.len(), 1);
        assert!(search_log_file(&p, "NEEDLE", true, 100).unwrap().hits.is_empty());
        assert!(search_log_file(&p, "needle", true, 100).unwrap().hits.is_empty());
        assert_eq!(search_log_file(&p, "Needle", true, 100).unwrap().hits.len(), 1);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn search_stops_at_the_hit_limit() {
        let (log, _) = sample_session();
        let p = temp_log("search_limit", &log);
        // "reply" is in all 500 assistant replies.
        let all = search_log_file(&p, "reply", false, 500).unwrap();
        assert_eq!(all.hits.len(), 500);
        assert!(!all.truncated);
        let some = search_log_file(&p, "reply", false, 3).unwrap();
        assert_eq!(some.hits.len(), 3);
        assert!(some.truncated);
        assert_eq!(some.hits[0].snippet, "reply 1");
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn search_keeps_one_hit_per_record() {
        let p = temp_log("search_once", &user_line("abc abc abc"));
        let found = search_log_file(&p, "abc", false, 10).unwrap();
        assert_eq!(found.hits, vec![RunLogHit { offset: 0, snippet: "abc abc abc".into() }]);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn search_skips_what_the_transcript_hides() {
        let meta = |flag: &str, content: serde_json::Value| {
            let mut v = serde_json::json!({ "type": "user", "message": { "content": content } });
            v[flag] = serde_json::Value::Bool(true);
            format!("{v}\n")
        };
        let skill = meta("isMeta", "Base directory for this skill: /s/needle".into());
        let synthetic = meta("isSynthetic", serde_json::json!([{ "type": "text", "text": "needle body" }]));
        let caveat = meta(
            "isMeta",
            "<local-command-caveat>Caveat: needle, DO NOT respond.</local-command-caveat>".into(),
        );
        let command = user_line(
            "<command-name>/compact</command-name>\n<command-message>compact needle</command-message>\n\
             <command-args>keep the needle</command-args>",
        );
        let typed = user_line("the real needle");
        let log = [skill, synthetic, caveat, command, typed].concat();
        let p = temp_log("search_hidden", &log);
        let found = search_log_file(&p, "needle", false, 10).unwrap();
        let snippets: Vec<_> = found.hits.iter().map(|h| h.snippet.as_str()).collect();
        // A slash command shows as its name and args, never its tags.
        assert_eq!(snippets, vec!["/compact keep the needle", "the real needle"]);
        assert!(search_log_file(&p, "command", false, 10).unwrap().hits.is_empty());
        assert!(search_log_file(&p, "caveat", false, 10).unwrap().hits.is_empty());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn case_insensitive_match_keeps_original_byte_range() {
        // `İ` lowercases to two chars, so a lowercased copy would shift every
        // later byte offset.
        let hay = "İİ Đường đi";
        let (s, e) = find_match(hay, "đường", false).unwrap();
        assert_eq!(&hay[s..e], "Đường");
        assert_eq!(find_match(hay, "i\u{307}", false), Some((0, "İ".len())));
        assert_eq!(find_match(hay, "x", false), None);
    }

    #[test]
    fn snippet_cuts_long_text_on_char_boundaries() {
        let text = format!("{}\nđích\n{}", "ă".repeat(100), "ơ".repeat(100));
        let (s, e) = find_match(&text, "đích", true).unwrap();
        let snip = match_snippet(&text, s, e);
        assert_eq!(snip, format!("…{} đích {}…", "ă".repeat(59), "ơ".repeat(59)));
    }
}

// Unix only: asserts the POSIX process group is gone (killpg); Windows has no group here.
#[cfg(all(test, unix))]
mod startup_input_tests {
    use super::*;
    use std::time::{Duration, Instant};

    // Startup path: the sidecar doesn't read its stdin (stuck at startup) and the
    // first prompt is far larger than the pipe buffer (e.g. base64 images). Start
    // must still return at once with the run registered — and Stop must work.
    #[tokio::test]
    async fn large_first_prompt_to_non_reading_sidecar_never_blocks_start() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30").stdin(std::process::Stdio::piped());
        crate::runs::sidecar::detach_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pgid = child.id().unwrap();
        let input = child
            .stdin
            .take()
            .map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        let first_line = Some(format!(
            "{{\"type\":\"prompt\",\"text\":\"{}\"}}\n",
            "x".repeat(8 * 1024 * 1024)
        ));

        // Same sequence as start_run_inner: register, then queue the first turn.
        let registry = crate::runs::new_registry();
        let started = Instant::now();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: Some(pgid),
                child,
                stdin: input.clone(),
                session_id: Arc::new(TokioMutex::new(None)),
                log_buf: Arc::new(TokioMutex::new(LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate::default(),
                generation: 0,
            },
        );
        queue_first_prompt(input.as_ref(), first_line);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "start must not wait on the pipe"
        );
        assert!(registry.lock().await.contains_key("r1"));

        // Stop works while the first prompt is still stuck in the pipe.
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE runs (id TEXT PRIMARY KEY, status TEXT, finished_at TEXT, last_activity_at TEXT, started_at TEXT)")
            .execute(&db)
            .await
            .unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            cancel_run_inner(&registry, &db, "r1", true),
        )
        .await
        .expect("cancel must not block on the stuck write")
        .unwrap();
        assert!(!registry.lock().await.contains_key("r1"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !crate::runs::sidecar::kill_process_group(pgid),
            "the sidecar group was killed"
        );
    }
}

#[cfg(test)]
mod claude_account_resume_tests {
    use super::*;

    async fn db_with_accounts(default_dir: &str) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE projects (id TEXT PRIMARY KEY, claude_account_id TEXT)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE claude_accounts (id TEXT PRIMARY KEY, label TEXT, config_dir TEXT, is_default INTEGER, created_at TEXT)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO projects (id, claude_account_id) VALUES ('p1', NULL)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO claude_accounts VALUES ('acc-default', 'Claude 1', ?, 1, '2026-01-01')",
        )
        .bind(default_dir)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("puppeteer-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn default_tier_run_resumes_under_default_account_not_global() {
        let dir = temp_dir("claude-default");
        let db = db_with_accounts(dir.to_str().unwrap()).await;
        // NULL run account ("Default" in the UI) must resolve to the default
        // profile, so the sidecar gets CLAUDE_CONFIG_DIR instead of ~/.claude.
        let acct = effective_run_claude_account(&db, "p1", None).await.unwrap();
        assert_eq!(acct.map(|a| a.id).as_deref(), Some("acc-default"));
        let acct = effective_run_claude_account(&db, "p1", Some("  ")).await.unwrap();
        assert_eq!(acct.map(|a| a.id).as_deref(), Some("acc-default"));
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mirror_refreshes_a_stale_copy_from_the_live_transcript() {
        let dir = temp_dir("claude-mirror");
        let db = db_with_accounts(dir.to_str().unwrap()).await;
        let project_path = "/tmp/puppeteer-mirror-project";
        let dest = claude_transcript_path_for_account(dir.to_str(), project_path, "s1").unwrap();
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let e = |id: &str| format!(r#"{{"uuid":"{id}","timestamp":"2026-11-26T05:00:0{id}Z"}}"#) + "\n";
        let (old, turn, newest) = (e("1"), e("1") + &e("2"), e("1") + &e("2") + &e("3"));
        fs::write(&dest, &old).unwrap();
        let live = dir.join("live.jsonl");
        fs::write(&live, &turn).unwrap();

        let got = mirror_claude_transcript_for_account(
            &db,
            project_path,
            "s1",
            live.to_str(),
            dir.to_str(),
        )
        .await
        .unwrap();
        assert_eq!(got.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read_to_string(&dest).unwrap(), turn);

        // A copy with turns the recorded transcript lacks is never overwritten, even when
        // the recorded one was written last (metadata appended to an old copy).
        fs::write(&dest, &newest).unwrap();
        fs::write(&live, turn.clone() + "{\"type\":\"cost-state\"}\n").unwrap();
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(&dest).unwrap().set_modified(an_hour_ago).unwrap();
        mirror_claude_transcript_for_account(&db, project_path, "s1", live.to_str(), dir.to_str())
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&dest).unwrap(), newest);
        let _ = fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn switching_account_mid_turn_stores_the_id_and_resume_copies_the_transcript() {
        let dir = temp_dir("claude-switch-running");
        let default_dir = dir.join("default");
        let other_dir = dir.join("other");
        let db = db_with_accounts(default_dir.to_str().unwrap()).await;
        sqlx::query("INSERT INTO claude_accounts VALUES ('acc-other', 'Claude 2', ?, 0, '2026-01-02')")
            .bind(other_dir.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        let project_path = "/tmp/puppeteer-switch-project";
        sqlx::query("ALTER TABLE projects ADD COLUMN path TEXT").execute(&db).await.unwrap();
        sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
            .bind(project_path)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE runs (id TEXT PRIMARY KEY, engine TEXT, status TEXT, session_id TEXT, transcript_path TEXT,
                                project_id TEXT, claude_account_id TEXT, transcript_synced_size INTEGER)",
        )
        .execute(&db)
        .await
        .unwrap();
        let live = dir.join("live.jsonl");
        fs::write(&live, "turn 1\n").unwrap();
        sqlx::query("INSERT INTO runs VALUES ('r1', 'claude', 'running', 's1', ?, 'p1', 'acc-default', 42)")
            .bind(live.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        async fn run_row(db: &Db) -> (Option<String>, Option<String>, Option<i64>) {
            sqlx::query_as(
                "SELECT claude_account_id, transcript_path, transcript_synced_size FROM runs WHERE id = 'r1'",
            )
            .fetch_one(db)
            .await
            .unwrap()
        }

        // Mid-turn: only the id changes; nothing is copied into the new profile.
        set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-other".into())).await.unwrap();
        let (account_id, transcript, synced) = run_row(&db).await;
        assert_eq!(account_id.as_deref(), Some("acc-other"));
        assert_eq!(transcript.as_deref(), live.to_str());
        assert_eq!(synced, Some(42));
        let dest = claude_transcript_path_for_account(other_dir.to_str(), project_path, "s1").unwrap();
        assert!(!dest.exists());

        // The turn ends with more lines; the resume copies the whole transcript.
        fs::write(&live, "turn 1\nturn 2\n").unwrap();
        let account = effective_run_claude_account(&db, "p1", account_id.as_deref()).await.unwrap().unwrap();
        assert_eq!(account.config_dir, other_dir.to_str().unwrap());
        let got = mirror_claude_transcript_for_account(
            &db,
            project_path,
            "s1",
            transcript.as_deref(),
            Some(&account.config_dir),
        )
        .await
        .unwrap();
        assert_eq!(got.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read_to_string(&dest).unwrap(), "turn 1\nturn 2\n");

        // An unknown account is still refused mid-turn.
        assert!(set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("gone".into())).await.is_err());

        // Between turns the switch copies at once, as before.
        sqlx::query("UPDATE runs SET status = 'completed' WHERE id = 'r1'").execute(&db).await.unwrap();
        set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-default".into())).await.unwrap();
        let (account_id, transcript, synced) = run_row(&db).await;
        let default_dest = claude_transcript_path_for_account(default_dir.to_str(), project_path, "s1").unwrap();
        assert_eq!(account_id.as_deref(), Some("acc-default"));
        assert_eq!(transcript.as_deref(), default_dest.to_str());
        assert_eq!(synced, None);
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod prompt_log_tests {
    use super::*;

    #[test]
    fn a_prompt_line_carries_its_rewind_turn_when_one_was_taken() {
        let tagged: serde_json::Value = serde_json::from_str(&prompt_log_line("hi", &[], Some(3))).unwrap();
        assert_eq!(tagged, serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hi" }, "turn": 3 }));
        let plain = prompt_log_line("hi", &[], None);
        assert!(plain.ends_with('\n') && !plain.contains("turn"));
    }

    #[test]
    fn a_steer_line_is_marked_and_never_carries_a_turn() {
        let line = steer_log_line("use tabs", &[]);
        assert!(line.ends_with('\n'));
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, serde_json::json!({ "type": "user", "message": { "role": "user", "content": "use tabs" }, "steer": true }));
    }

    #[test]
    fn a_steer_the_engine_took_is_logged_from_its_echo() {
        let img = serde_json::json!({ "media_type": "image/png", "data": "AAAA" });
        let echo = serde_json::json!({ "type": "_puppeteer_steered", "text": "use tabs", "images": [img] });
        let images = vec![ImageAttachment { media_type: "image/png".into(), data: "AAAA".into() }];
        assert_eq!(steered_log_line(&echo), steer_log_line("use tabs", &images));
        // A sidecar handed no `images` echoes none (undefined is dropped from the JSON).
        let text_only = serde_json::json!({ "type": "_puppeteer_steered", "text": "use tabs" });
        assert_eq!(steered_log_line(&text_only), steer_log_line("use tabs", &[]));
    }
}

#[cfg(test)]
mod turn_gate_tests {
    use super::*;
    use crate::runs::queued_turn::start_queued_prompt;
    use std::time::Duration;
    use crate::runs::stand_in::Echo;

    // A run whose "sidecar" echoes like `cat`: every line handed to it comes back on its
    // stdout, so the test sees exactly what reached the engine and when.
    async fn running(
        busy: bool,
    ) -> (Db, RunRegistry, Echo) {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let dir = std::env::temp_dir().join(format!("puppeteer-gate-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(dir.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('r1', 'p1', 'session', 'running', 'c')")
            .execute(&db)
            .await
            .unwrap();
        let (mut child, stdout) = crate::runs::stand_in::spawn_echo().await;
        let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(TokioMutex::new(None)),
                log_buf: Arc::new(TokioMutex::new(LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate { busy, ..Default::default() },
                generation: 0,
            },
        );
        (db, registry, stdout)
    }

    fn follow_up(text: &str) -> SendUserMessagePayload {
        SendUserMessagePayload {
            run_id: "r1".into(),
            content: text.into(),
            images: Vec::new(),
            override_budget: true,
            quotes: Vec::new(),
            quote_set: None,
        }
    }

    async fn next_line(out: &mut Echo) -> Option<serde_json::Value> {
        let line = tokio::time::timeout(Duration::from_millis(300), out.next_line()).await.ok()?.ok()??;
        serde_json::from_str(&line).ok()
    }

    async fn log_of(registry: &RunRegistry) -> String {
        let buf = registry.lock().await.get("r1").unwrap().log_buf.clone();
        let log = buf.lock().await.pending().to_owned();
        log
    }

    #[tokio::test]
    async fn a_follow_up_sent_during_a_turn_waits_and_starts_as_its_own_turn() {
        let (db, registry, mut out) = running(true).await;

        // Mid-turn: nothing reaches the engine, nothing is logged, no turn yet.
        assert_eq!(send_user_message_inner(&db, &registry, follow_up("second"), false).await.unwrap(), None);
        assert!(next_line(&mut out).await.is_none());
        assert!(log_of(&registry).await.is_empty());

        // The turn ends: it goes out now, logged as a prompt of its own.
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
        let sent = next_line(&mut out).await.expect("the follow-up reached the engine");
        assert_eq!((sent["type"].as_str(), sent["text"].as_str()), (Some("prompt"), Some("second")));
        let logged: serde_json::Value = serde_json::from_str(log_of(&registry).await.trim()).unwrap();
        assert_eq!(logged["message"]["content"], "second");
        assert!(logged.get("steer").is_none());
        assert!(registry.lock().await.get("r1").unwrap().turn_gate.busy);

        // Its own turn ends with nothing waiting: the run is idle again, and a
        // follow-up now goes straight out.
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 0));
        assert!(!registry.lock().await.get("r1").unwrap().turn_gate.busy);
        send_user_message_inner(&db, &registry, follow_up("third"), false).await.unwrap();
        assert_eq!(next_line(&mut out).await.unwrap()["text"], "third");
        assert!(registry.lock().await.get("r1").unwrap().turn_gate.busy);
    }

    // UX-29: the send saves the prompt's quotes and its log record names them,
    // whether it goes out at once or waits for the running turn.
    #[tokio::test]
    async fn a_follow_up_with_quotes_saves_them_and_names_them_on_its_log_record() {
        let quote = |excerpt: &str| crate::runs::quotes::QuoteInput {
            kind: "entry".into(),
            source_entry_id: Some("msg_1".into()),
            start_offset: Some(0),
            end_offset: Some(3),
            excerpt: excerpt.into(),
            ..Default::default()
        };
        let set = "6f1c2a4e-0d3b-4b8e-9a51-2f7d8c9e0a1b";
        let (db, registry, _out) = running(false).await;
        let mut now = follow_up("> abc\n\nwhy?");
        now.quotes = vec![quote("abc")];
        now.quote_set = Some(set.into());
        send_user_message_inner(&db, &registry, now, false).await.unwrap();
        let logged: serde_json::Value = serde_json::from_str(log_of(&registry).await.trim()).unwrap();
        assert_eq!(logged["quote_set"], set);

        // Queued behind the turn just started; a bad id is replaced.
        let mut later = follow_up("> def");
        later.quotes = vec![quote("def")];
        later.quote_set = Some("not-a-uuid".into());
        send_user_message_inner(&db, &registry, later, false).await.unwrap();
        start_queued_prompt(&db, &registry, "r1", 0).await;
        let log = log_of(&registry).await;
        let second: serde_json::Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
        let second_set = second["quote_set"].as_str().unwrap().to_string();
        assert!(Uuid::parse_str(&second_set).is_ok());

        let rows = crate::runs::quotes::of_run(&db, "r1").await.unwrap();
        let sets: Vec<_> = rows.iter().map(|q| (q.quote_set.clone(), q.excerpt.clone())).collect();
        assert_eq!(sets, [(set.to_string(), "abc".to_string()), (second_set, "def".to_string())]);

        // No quotes: the record stays as it was.
        send_user_message_inner(&db, &registry, follow_up("plain"), false).await.ok();
        start_queued_prompt(&db, &registry, "r1", 0).await;
        let last: serde_json::Value = serde_json::from_str(log_of(&registry).await.lines().last().unwrap()).unwrap();
        assert_eq!(last["message"]["content"], "plain");
        assert!(last.get("quote_set").is_none());
    }

    #[tokio::test]
    async fn follow_ups_start_one_per_turn_in_order() {
        let (db, registry, mut out) = running(true).await;
        for text in ["a", "b"] {
            send_user_message_inner(&db, &registry, follow_up(text), false).await.unwrap();
        }
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
        assert_eq!(next_line(&mut out).await.unwrap()["text"], "a");
        assert!(next_line(&mut out).await.is_none(), "b waits for a's turn to end");
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
        assert_eq!(next_line(&mut out).await.unwrap()["text"], "b");
    }

    #[tokio::test]
    async fn a_follow_up_that_can_no_longer_be_handed_over_is_reported_lost() {
        let (db, registry, _out) = running(true).await;
        send_user_message_inner(&db, &registry, follow_up("late"), false).await.unwrap();
        registry.lock().await.get_mut("r1").unwrap().stdin.take();
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 1));
        // Closed input: refused up front, never queued.
        assert_eq!(
            send_user_message_inner(&db, &registry, follow_up("later"), false).await,
            Err(FOLLOW_UP_REFUSED.to_string())
        );
        assert!(registry.lock().await.get("r1").unwrap().turn_gate.queued.is_empty());
    }

    // What the drain does on the turn's `result` while a Stop waits.
    async fn turn_ends(registry: &RunRegistry) {
        let mut reg = registry.lock().await;
        let handles = reg.get_mut("r1").unwrap();
        assert!(handles.turn_gate.stop_turn_ended());
        handles.stdin.take();
    }

    // AC-13: the engine ends the interrupted turn and the sidecar exits by itself.
    #[tokio::test]
    async fn a_stop_interrupts_the_turn_and_kills_nothing_when_it_ends() {
        let (_db, registry, mut out) = running(true).await;
        let stop = tokio::spawn({
            let registry = registry.clone();
            async move { graceful_stop(&registry, "r1", Duration::from_secs(5)).await }
        });
        assert_eq!(next_line(&mut out).await.expect("the interrupt reached the engine")["type"], "interrupt");
        turn_ends(&registry).await;
        let exited = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(status) = registry.lock().await.get_mut("r1").unwrap().child.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the sidecar exits once its input closes");
        assert!(exited.success(), "not killed: {exited:?}");
        // The drain's end.
        registry.lock().await.remove("r1");
        assert_eq!(stop.await.unwrap(), StopOutcome::Ended);
    }

    #[tokio::test]
    async fn a_stop_kills_the_sidecar_when_the_turn_does_not_end_in_time() {
        let (_db, registry, mut out) = running(true).await;
        let started = std::time::Instant::now();
        assert_eq!(graceful_stop(&registry, "r1", Duration::from_millis(300)).await, StopOutcome::Killed);
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(!registry.lock().await.contains_key("r1"));
        assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
    }

    #[tokio::test]
    async fn a_second_stop_kills_at_once() {
        let (_db, registry, mut out) = running(true).await;
        let first = tokio::spawn({
            let registry = registry.clone();
            async move { graceful_stop(&registry, "r1", Duration::from_secs(30)).await }
        });
        assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
        let started = std::time::Instant::now();
        assert_eq!(graceful_stop(&registry, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(!registry.lock().await.contains_key("r1"));
        let first = tokio::time::timeout(Duration::from_secs(1), first).await.expect("the first Stop stops waiting");
        assert_eq!(first.unwrap(), StopOutcome::Ended);
    }

    #[tokio::test]
    async fn nothing_queued_runs_after_a_stop() {
        let (db, registry, mut out) = running(true).await;
        send_user_message_inner(&db, &registry, follow_up("queued"), false).await.unwrap();
        let StopStart::Waiting(_ack) = begin_stop(&registry, "r1").await else {
            panic!("a turn is running: the stop waits for it");
        };
        assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
        // New input is refused while the stop waits.
        for refused in [
            send_user_message_inner(&db, &registry, follow_up("later"), false).await.map(|_| ()),
            steer_run_inner(&db, &registry, follow_up("steer")).await.map(|_| ()),
        ] {
            assert_eq!(refused, Err(STOPPING_REFUSED.to_string()));
        }
        // The turn ends: the follow-up waiting for it never starts.
        turn_ends(&registry).await;
        assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 0));
        assert!(next_line(&mut out).await.is_none());
        assert_eq!(registry.lock().await.get("r1").unwrap().turn_gate.queued.len(), 1);
    }

    #[tokio::test]
    async fn a_stop_kills_at_once_with_no_turn_or_no_input() {
        let (_db, idle, mut out) = running(false).await;
        assert_eq!(graceful_stop(&idle, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
        assert!(next_line(&mut out).await.is_none(), "no interrupt without a turn");

        let (_db, closed, _out) = running(true).await;
        closed.lock().await.get_mut("r1").unwrap().stdin.take();
        let started = std::time::Instant::now();
        assert_eq!(graceful_stop(&closed, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(graceful_stop(&closed, "r1", Duration::from_secs(30)).await, StopOutcome::NotLive);
    }

    // The quota stop and Remote Control: return at once, mark the run
    // cancelled once the turn has ended.
    #[tokio::test]
    async fn a_detached_cancel_does_not_wait_for_the_turn() {
        let (db, registry, mut out) = running(true).await;
        let started = std::time::Instant::now();
        cancel_run_detached(&registry, &db, "r1", true).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(registry.lock().await.get("r1").unwrap().turn_gate.stopping);
        assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
        turn_ends(&registry).await;
        registry.lock().await.remove("r1");
        let status = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = 'r1'")
                    .fetch_one(&db)
                    .await
                    .unwrap();
                if status != "running" {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the run is marked once it ended");
        assert_eq!(status, "cancelled");
    }
}

#[cfg(test)]
mod fallback_model_tests {
    use super::*;

    fn fallback_env(setting: Option<&str>) -> Option<String> {
        let mut cmd = Command::new("x");
        apply_claude_fallback_model(&mut cmd, setting);
        let found = cmd.as_std().get_envs().find(|(k, _)| *k == "PUPPETEER_FALLBACK_MODEL");
        found.and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
    }

    #[test]
    fn the_setting_reaches_the_sidecar_and_an_empty_one_turns_it_off() {
        assert_eq!(fallback_env(None).as_deref(), Some("sonnet"));
        assert_eq!(fallback_env(Some(" claude-sonnet-4-6 ")).as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(fallback_env(Some("sonnet,haiku")).as_deref(), Some("sonnet,haiku"));
        assert_eq!(fallback_env(Some("")), None);
        assert_eq!(fallback_env(Some("  ")), None);
    }

    // start_run and resume_run_with each spawn the Claude sidecar; the spawns need
    // an AppHandle (no mock runtime here), so check both read the setting and
    // hand it over.
    #[test]
    fn start_and_resume_both_pass_the_fallback_model() {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        for (from, to) in [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
            ("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let body = &src[src.find(from).unwrap()..];
            let body = &body[..body.find(to).unwrap()];
            assert!(body.contains(r#""claude_fallback_model" => claude_fallback_model = Some(value),"#), "{from}");
            assert!(body.contains("apply_claude_fallback_model(&mut cmd, claude_fallback_model.as_deref());"), "{from}");
        }
    }
}

// AC-23: the spawns need an AppHandle, so check in the source that a fresh
// start hands both engines the unattended limits only when its payload says
// so, and that a resume hands none.
#[cfg(test)]
mod unattended_limit_tests {
    #[test]
    fn only_an_unattended_start_gets_the_limits() {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/start_wiring.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        let section = |from: &str, to: &str| {
            let body = &src[src.find(from).unwrap()..];
            body[..body.find(to).unwrap()].to_string()
        };
        let start = section("pub(crate) async fn start_run_inner(", "#[tauri::command]");
        assert!(start.contains("crate::runs::unattended::for_run(db, payload.unattended).await"));
        assert_eq!(start.matches("limits.apply_env(&mut cmd);").count(), 2, "Claude and Codex");
        assert_eq!(start.matches("        time_limit,\n").count(), 2, "both drains get the clock");
        let resume = section("pub(crate) async fn resume_run_with(", "\n}\n");
        assert!(!resume.contains("unattended::") && !resume.contains("limits.apply_env"));
    }
}

#[cfg(test)]
mod permission_audit_tests {
    use super::*;
    use crate::runs::broker::audit::{capture, Origin};
    use crate::runs::permission::{self, PermissionRequestEvent};

    fn track(run_id: &str, request_id: &str, input: serde_json::Value) {
        permission::track_pending(PermissionRequestEvent {
            run_id: run_id.to_string(),
            request_id: request_id.to_string(),
            tool_name: "Bash".to_string(),
            tool_input: input,
            ..Default::default()
        }, None);
    }

    fn payload(run_id: &str, request_id: &str, decision: &str, remember: bool) -> RespondPermissionPayload {
        RespondPermissionPayload {
            run_id: run_id.to_string(),
            request_id: request_id.to_string(),
            decision: decision.to_string(),
            reason: None,
            answers: None,
            response: None,
            remember,
            auto_rule: false,
        }
    }

    /// Answer `request_id` through the broker branch (no sidecar needed) and
    /// return its audit records.
    async fn answer(run_id: &str, request_id: &str, decision: &str, remember: bool, origin: Origin) -> Vec<String> {
        let (lines, _guard) = capture::start();
        track(run_id, request_id, serde_json::json!({ "command": "gh pr list" }));
        let approvals = crate::runs::new_broker_approvals();
        let (tx, rx) = tokio::sync::oneshot::channel();
        approvals.lock().await.insert(request_id.to_string(), tx);
        let registry = crate::runs::new_registry();
        respond_permission_inner(&registry, &approvals, payload(run_id, request_id, decision, remember), origin)
            .await
            .unwrap();
        assert_eq!(rx.await.unwrap().allow, decision == "allow");
        lines.tool_records(run_id)
    }

    #[tokio::test]
    async fn each_answer_writes_one_record() {
        let cases = [
            ("audit-allow", "allow", false, Origin::Local, "decision=allow origin=local"),
            ("audit-always", "allow", true, Origin::Local, "decision=allow_always origin=local"),
            ("audit-deny", "deny", false, Origin::Local, "decision=deny origin=local"),
            ("audit-rule", "allow", true, Origin::AutoRule, "decision=allow origin=auto_rule"),
            ("audit-rule-deny", "deny", false, Origin::AutoRule, "decision=deny origin=auto_rule"),
            ("audit-remote", "allow", true, Origin::Remote, "decision=allow_always origin=remote"),
        ];
        for (run, decision, remember, origin, want) in cases {
            let records = answer(run, "req-1", decision, remember, origin).await;
            assert_eq!(records.len(), 1, "{run}: {records:?}");
            let r = &records[0];
            assert!(r.contains(want), "{run}: {r}");
            for field in ["request=req-1", "engine=claude", "tool=\"Bash\"", "at=", "input=\"gh pr list\""] {
                assert!(r.contains(field), "{run} lacks {field}: {r}");
            }
        }
    }

    #[tokio::test]
    async fn a_lost_race_or_a_failed_delivery_writes_nothing() {
        let (lines, _guard) = capture::start();
        let approvals = crate::runs::new_broker_approvals();
        let registry = crate::runs::new_registry();
        // Already answered elsewhere: nothing is pending.
        let err = respond_permission_inner(&registry, &approvals, payload("audit-lost", "r", "allow", false), Origin::Remote)
            .await
            .unwrap_err();
        assert_eq!(err, PERMISSION_ALREADY_HANDLED);
        // The sidecar is gone: the request is put back for a retry, unanswered.
        track("audit-undelivered", "r", serde_json::Value::Null);
        assert!(respond_permission_inner(&registry, &approvals, payload("audit-undelivered", "r", "allow", false), Origin::Local)
            .await
            .is_err());
        assert!(permission::peek_pending("audit-undelivered", "r").is_some());
        permission::clear_pending("audit-undelivered", 0);
        assert!(lines.tool_records("audit-lost").is_empty());
        assert!(lines.tool_records("audit-undelivered").is_empty());
    }

    #[test]
    fn the_sidecar_line_says_where_the_answer_came_from() {
        let cases = [
            (Origin::Local, "local"),
            (Origin::AutoRule, "local"),
            (Origin::Remote, "remote"),
        ];
        for (origin, want) in cases {
            let line = permission_response_line(&payload("run", "req-1", "deny", false), origin);
            assert!(line.ends_with('\n'), "{line:?}");
            let v: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
            assert_eq!(v["type"], "permission_response");
            assert_eq!(v["requestId"], "req-1");
            assert_eq!(v["decision"], "deny");
            assert_eq!(v["origin"], want, "{origin:?}");
        }
    }

    #[test]
    fn a_withdrawn_request_is_audited_as_a_cancel_once() {
        let (lines, _guard) = capture::start();
        track("audit-cancel", "codex-n-3", serde_json::json!({ "command": "rm -rf build" }));
        assert!(permission::resolve_pending("audit-cancel", "codex-n-3"));
        // Already gone (answered, or withdrawn twice): no second record.
        assert!(!permission::resolve_pending("audit-cancel", "codex-n-3"));
        let records = lines.tool_records("audit-cancel");
        assert_eq!(records.len(), 1, "{records:?}");
        for field in ["engine=codex", "decision=cancel", "origin=engine", "input=\"rm -rf build\""] {
            assert!(records[0].contains(field), "lacks {field}: {}", records[0]);
        }
    }
}

#[cfg(test)]
mod codex_account_resume_tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn add_account(db: &Db, id: &str, home: &Path, is_default: bool) {
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES (?, ?, ?, ?, 'c')")
            .bind(id)
            .bind(id)
            .bind(home.to_string_lossy().as_ref())
            .bind(is_default)
            .execute(db)
            .await
            .unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("puppeteer-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn a_run_without_an_account_follows_the_default() {
        let db = db().await;
        // No Codex account at all: the global ~/.codex.
        assert!(run_codex_account(&db, None, None).await.unwrap().is_none());
        let home = temp_dir("codex-default");
        add_account(&db, "def", &home, true).await;
        for none in [None, Some("  ")] {
            let acct = run_codex_account(&db, None, none).await.unwrap().unwrap();
            assert_eq!(acct.id, "def");
        }
        let acct = run_codex_account(&db, None, Some("def")).await.unwrap().unwrap();
        assert_eq!(acct.home_dir, home.to_string_lossy());
        assert!(run_codex_account(&db, None, Some("gone")).await.is_err());
        let _ = fs::remove_dir_all(home);
    }

    #[tokio::test]
    async fn switching_account_copies_the_rollout_once_the_turn_has_ended() {
        let db = db().await;
        let (a, b) = (temp_dir("codex-a"), temp_dir("codex-b"));
        add_account(&db, "a", &a, false).await;
        add_account(&db, "b", &b, false).await;
        let sid = uuid::Uuid::new_v4().to_string();
        let name = format!("rollout-2026-11-10T10-00-00-{sid}.jsonl");
        // One component per join: a "sessions/2026/11/10" segment keeps its `/`
        // on Windows, where the code builds the same path with `\`.
        let day = ["sessions", "2026", "11", "10"].iter().collect::<PathBuf>();
        let src = a.join(&day).join(&name);
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "turns").unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, codex_account_id, created_at)
             VALUES ('r1', 'p1', 'session', 'running', 'codex', ?, ?, 'a', 'c')",
        )
        .bind(&sid)
        .bind(src.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
        let row = |db: Db| async move {
            sqlx::query_as::<_, (Option<String>, Option<String>)>(
                "SELECT codex_account_id, transcript_path FROM runs WHERE id = 'r1'",
            )
            .fetch_one(&db)
            .await
            .unwrap()
        };
        let copy = b.join(&day).join(&name);

        // Mid-turn: only the id; the rollout is still being written under `a`.
        set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("b".into())).await.unwrap();
        assert_eq!(row(db.clone()).await, (Some("b".into()), Some(src.to_string_lossy().into_owned())));
        assert!(!copy.exists());

        // Turn over: the next resume finds the thread in b's home.
        sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&db).await.unwrap();
        let got = mirror_codex_rollout_for_account(&db, &sid, Some(src.to_str().unwrap()), Some(b.to_str().unwrap()))
            .await
            .unwrap();
        assert_eq!(got.as_deref(), Some(copy.as_path()));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "turns");

        // Switching back while idle copies at once and points the run at it.
        fs::write(&copy, "turns+more").unwrap();
        sqlx::query("UPDATE runs SET transcript_path = ? WHERE id = 'r1'")
            .bind(copy.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options().write(true).open(&copy).unwrap().set_modified(later).unwrap();
        set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("a".into())).await.unwrap();
        assert_eq!(row(db.clone()).await, (Some("a".into()), Some(src.to_string_lossy().into_owned())));
        assert_eq!(fs::read_to_string(&src).unwrap(), "turns+more");

        // Unknown account, or a run of another engine: refused, nothing changes.
        assert!(set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("gone".into())).await.is_err());
        sqlx::query("UPDATE runs SET engine = 'claude' WHERE id = 'r1'").execute(&db).await.unwrap();
        assert!(set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), None).await.is_err());
        assert_eq!(row(db.clone()).await.0.as_deref(), Some("a"));
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    // Like the fallback-model check: both spawn paths need an AppHandle, so
    // check that each hands the resolved home to the Codex sidecar.
    #[test]
    fn start_and_resume_both_run_codex_under_the_account_home() {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        for (from, to) in [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
            ("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let body = &src[src.find(from).unwrap()..];
            let body = &body[..body.find(to).unwrap()];
            assert!(
                body.contains("apply_codex_home(&mut cmd, codex_account.as_ref().map(|a| a.home_dir.as_str()));"),
                "{from}"
            );
        }
    }
}
