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
mod records_backwards;
pub(crate) use records_backwards::read_records_backwards;
mod resume;
mod send;
pub(crate) mod preflight;
pub(crate) mod session_selection;
mod slash_refresh;
mod start;
pub(crate) mod start_mark;
mod start_payload;
pub use start_payload::StartRunPayload;
mod start_wiring;
mod trash_ops;
use super::{claude_project_dir::account_project_dir, sessions, skill_proposals, transcript_lines};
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
pub use trash_ops::{purge_run, restore_run, trash_run};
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
/// it), with the Rewind `turn` recorded just before it, if any.
fn prompt_log_line(text: &str, images: &[ImageAttachment], turn: Option<i64>) -> String {
    quoted_prompt_log_line(text, images, turn, None)
}

/// [`prompt_log_line`] of a prompt that carried structured quotes: the record
/// names them (`quote_set`, see `runs::quotes`) so the history view shows them
/// as cards on the message.
pub(crate) fn quoted_prompt_log_line(text: &str, images: &[ImageAttachment], turn: Option<i64>, quote_set: Option<&str>) -> String {
    let mut line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": log_user_content(text, images) }, "at": crate::runs::turn_marks::now_ms() });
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
    let line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": log_user_content(text, images) }, "steer": true, "at": crate::runs::turn_marks::now_ms() });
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
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    payload: StartRunPayload,
) -> Result<(), String> {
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
    /// A multi-select's picked labels (question text -> labels), from the
    /// desktop card: `answers` joins them with ", ", which a label may hold too.
    /// Passed through as is; the sidecar checks them against the form's labels.
    #[serde(default)]
    pub picks: Option<serde_json::Value>,
    /// Optional freeform text the user typed instead of a structured option.
    #[serde(default)]
    pub response: Option<String>,
    /// The user picked "always" (or the decision came from a standing
    /// allow-list). Forwarded to the sidecar so an engine with its own
    /// session-scoped approval cache (codex `acceptForSession`) can stop
    /// re-asking. Remote decisions are once-only and never set it.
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
    registry: State<'_, RunRegistry>,
    broker_approvals: State<'_, crate::runs::BrokerApprovals>,
    payload: RespondPermissionPayload,
) -> Result<(), String> {
    let (run_id, request_id) = (payload.run_id.clone(), payload.request_id.clone());
    let origin = if payload.auto_rule {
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
/// Remote Control host agent) can reuse the exact same permission-answer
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
    // A broker-side `Ask` (gh/glab) registers its request_id here. If this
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
            "picks": payload.picks,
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

/// Load a run and resolve its original input markdown so it can be re-run
/// without re-fetching from GitHub.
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
        forked_from_run_id: None, end_reason: None, flag_id: None, worktree_path: None, archived_at: None, unread_at: None, mirrored: false,
    })
}

/// Create a standalone `session` run not tied to any GitHub issue/PR, on the
/// project's default engine (the composer picks another before the first send).
/// Returns a `fetched` RunRecord; the frontend then drives it via `start_run`
/// with the user's first message as the prompt (which also sets the run title).
#[tauri::command]
pub async fn create_session_run(db: State<'_, Db>, project_id: String) -> Result<RunRecord, String> {
    let engine = crate::commands::session_defaults::default_engine(db.inner(), &project_id).await;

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
        forked_from_run_id: None, end_reason: None, flag_id: None, worktree_path: None, archived_at: None, unread_at: None, mirrored: false,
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

/// A Claude profile's transcript store: `<config>/projects`, or `~/.claude/projects` without one.
fn claude_projects_store(config_dir: Option<&str>) -> Option<PathBuf> {
    match config_dir.map(str::trim).filter(|v| !v.is_empty()) {
        Some(dir) => Some(Path::new(dir).join("projects")),
        None => Some(crate::home::home_dir()?.join(".claude").join("projects")),
    }
}

/// `None` also for a project whose folder name the CLI cuts while the profile has no such folder yet.
fn claude_transcript_path_for_account(
    config_dir: Option<&str>,
    project_path: &str,
    session_id: &str,
) -> Option<PathBuf> {
    let dir = account_project_dir(&claude_projects_store(config_dir)?, project_path)?;
    Some(dir.join(format!("{session_id}.jsonl")))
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
    Ok(mirror_claude_transcript(db, project_path, session_id, transcript_path, target_config_dir).await?.path)
}

/// What [`mirror_claude_transcript`] did. `too_long`: a transcript exists but was not copied, as
/// the CLI cuts the project's folder name (adding a hash a copy cannot guess) and the profile has
/// no such folder yet. A transcript that is gone (e.g. storage cleanup) is not that.
pub(crate) struct ClaudeMirror {
    pub(crate) path: Option<PathBuf>,
    pub(crate) too_long: bool,
}

/// [`mirror_claude_transcript_for_account`], also saying why nothing was copied. The account
/// folder is looked up once: for a cut name that reads every session file of the same-prefix folders.
pub(crate) async fn mirror_claude_transcript(
    db: &Db,
    project_path: &str,
    session_id: &str,
    transcript_path: Option<&str>,
    target_config_dir: Option<&str>,
) -> Result<ClaudeMirror, String> {
    let Some(dest) =
        claude_transcript_path_for_account(target_config_dir, project_path, session_id)
    else {
        // Without a store (no home folder) there is nothing to blame on the path.
        let too_long = claude_projects_store(target_config_dir).is_some()
            && find_existing_claude_transcript(db, project_path, session_id, transcript_path).await.is_some();
        if too_long {
            // An account switch has no run log; a resume also says so in its log.
            tracing::warn!(event = "claude_transcript_not_copied", reason = "project_path_too_long");
        }
        return Ok(ClaudeMirror { path: None, too_long });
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
        return Ok(ClaudeMirror { path: Some(dest), too_long: false });
    }

    let Some(src) =
        find_existing_claude_transcript(db, project_path, session_id, transcript_path).await
    else {
        return Ok(ClaudeMirror { path: None, too_long: false });
    };
    if src == dest {
        return Ok(ClaudeMirror { path: Some(dest), too_long: false });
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
    Ok(ClaudeMirror { path: Some(dest), too_long: false })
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
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    permission_mode_override: Option<String>,
    model_override: Option<String>,
    effort_override: Option<String>,
    style_override: Option<String>,
    override_budget: Option<bool>,
) -> Result<(), String> {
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
mod log_page_tests;

// Unix only: asserts the POSIX process group is gone (killpg); Windows has no group here.
#[cfg(all(test, unix))]
mod startup_input_tests;

#[cfg(test)]
mod claude_account_resume_tests;

#[cfg(test)]
mod prompt_log_tests;

#[cfg(test)]
mod turn_gate_tests;

#[cfg(test)]
mod fallback_model_tests;

// AC-23: the spawns need an AppHandle, so check in the source that a fresh
// start hands both engines the unattended limits only when its payload says
// so, and that a resume hands none.
#[cfg(test)]
mod unattended_limit_tests;

#[cfg(test)]
mod permission_audit_tests;

#[cfg(test)]
mod codex_account_resume_tests;

#[cfg(test)]
mod resume_transcript_read_tests;
