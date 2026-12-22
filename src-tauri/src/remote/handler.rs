//! Command orchestration: turn a decrypted Controller command into a call to
//! the existing internal run logic, enforcing every security rule and auditing
//! the outcome (FR-007/008/009, BR-008/009/011/016/017).
//!
//! The PURE rules live in [`crate::remote::command`] (allow-list, decision map,
//! idempotency, rate limit) and are unit-tested there. This module wires them
//! to real I/O:
//!   - allow-list gate (AC-12)
//!   - rate-limit 30/min (AC-18)
//!   - `respond_permission`: explicit-scope decisions + idempotency (AC-10/AC-17)
//!   - `start_run`: never bypassPermissions / dontAsk (permission_ceiling)
//!   - `cancel_run`, `send_chat_message`, `request_history`
//!
//! Every path (accepted or rejected) writes exactly one audit row (AC-14).

use crate::db::Db;
use crate::remote::agent::{now_unix, IdleClock, IDLE_TTL_SECS};
use crate::remote::audit;
use crate::remote::guard;
use crate::remote::permission_ceiling as ceiling;
use crate::remote::command::{
    data_action_permitted, is_allowed_action, is_data_action, is_push_action, map_remote_decision,
    push_action_permitted, CommandRateLimiter, IdempotencyGuard, RejectReason,
};
use crate::remote::forwarder::{
    replay_history, run_log_path, send_engine_model_options, send_plan_usage,
    seal_stream, send_project_file_list, send_project_list, send_run_list, send_slash_command_list, SeqCounter,
};
use crate::remote::outbound::OutboundTx;
use crate::features::{self, ModuleState};
use crate::remote::{FocusRun, RunSubscriptions, DESKTOP_FEATURE, TRANSFER_FEATURE};
use crate::remote::protocol::{CmdPayload, ImageAttachmentWire, StreamPayload};
use crate::runs::{BrokerApprovals, RunRegistry};
use crate::remote::room_session::RoomSession;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex as TokioMutex;

#[path = "handler_selection.rs"]
mod selection;

/// Payload for the `run:permission_resolved:<run_id>` Tauri event (FIX-B). Lets
/// the desktop UI drop a prompt from its queue when a remote Controller answered.
#[derive(Debug, Clone, Serialize)]
struct PermissionResolved {
    request_id: String,
    /// `allow` / `deny` when the Controller chose Always: the desktop stores
    /// the standing per-project choice exactly as its own Always buttons do.
    #[serde(skip_serializing_if = "Option::is_none")]
    remember: Option<&'static str>,
    /// The request's tool, so the desktop can store that choice even when its
    /// own copy of the prompt is gone (never queued, or already dropped).
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<String>,
}

/// Whether an Always answer for `tool` can become a standing per-tool choice on
/// the desktop. Mirrors `liveRuns.ts`: MCP (server-wide), AskUserQuestion and
/// ExitPlanMode always reach the user; a broker prompt is once-only.
pub(crate) fn remember_applies(tool: &str, once_only: bool) -> bool {
    !once_only && !matches!(tool, "MCP" | "AskUserQuestion" | "ExitPlanMode")
}

/// Everything a handler needs to execute a command and reply on the room.
pub struct HandlerCtx {
    pub app: AppHandle,
    pub db: Db,
    pub registry: RunRegistry,
    pub broker_approvals: BrokerApprovals,
    pub session: RoomSession,
    pub room_id: String,
    /// The run the session link was minted for. Always subscribed, and the only
    /// run a legacy (non-`multi_run`) Controller may touch.
    pub initial_run_id: String,
    /// Whether the Controller can drive runs beyond `initial_run_id`
    /// ([`FEATURE_MULTI_RUN`]).
    pub multi_run: bool,
    /// Runs whose live transcript is being streamed. Shared with the forwarder.
    pub subscriptions: RunSubscriptions,
    /// The run the Controller is currently viewing; surfaced to the desktop UI
    /// so it can show WHERE the phone is.
    pub focus_run_id: FocusRun,
    /// Outbound channel to the relay (for notices / history replay).
    pub out: OutboundTx,
    pub seq: Arc<SeqCounter>,
    /// Per-Controller state, shared across commands within a room.
    pub rate: Arc<TokioMutex<CommandRateLimiter>>,
    pub idem: Arc<TokioMutex<IdempotencyGuard>>,
    /// Sliding idle deadline (Unix secs). Bumped on each accepted command.
    pub idle: IdleClock,
    /// A remote-desktop Controller (drives the UI over `ipc_*` commands).
    pub ipc: bool,
    /// The Controller manages notes / project switches ([`FEATURE_DATA`]).
    ///
    /// [`FEATURE_DATA`]: crate::remote::protocol::FEATURE_DATA
    pub data: bool,
    /// The Controller manages Web Push ([`FEATURE_PUSH`]).
    ///
    /// [`FEATURE_PUSH`]: crate::remote::protocol::FEATURE_PUSH
    pub push: bool,
    /// Tags the push subscriptions this session makes, so ending or kicking
    /// it drops them ([`crate::remote::push::session_tag`]).
    pub push_session_tag: String,
}

impl HandlerCtx {
    /// Slide the idle window forward (only on an accepted inbound command, never
    /// on forwarded output). Also refreshes the persisted session credential so
    /// a reconnect within the idle window skips the OTP.
    fn slide_idle(&self) {
        let deadline = now_unix() + IDLE_TTL_SECS;
        // Persisting hits the Keychain; a remote desktop issues many calls a
        // second, so only write when the deadline moved meaningfully.
        let prev = self.idle.load(Ordering::SeqCst);
        self.idle.store(deadline, Ordering::SeqCst);
        if deadline.saturating_sub(prev) < 60 {
            return;
        }
        if let Some(mut cred) = crate::secrets::get_remote_session() {
            // The credential is per SESSION, keyed by the link's run.
            if cred.run_id == self.initial_run_id {
                cred.idle_expires_at = deadline;
                let _ = crate::secrets::set_remote_session(&cred);
            }
        }
    }

    /// `None` for a multi-run Controller (list every run), otherwise the single
    /// run a legacy Controller is allowed to see.
    fn list_filter(&self) -> Option<&str> {
        if self.multi_run {
            None
        } else {
            Some(&self.initial_run_id)
        }
    }

    /// The run a run-scoped read applies to: what the command named, else the
    /// run the Controller is currently viewing, else the linked run.
    async fn target_run(&self, cmd: &CmdPayload) -> String {
        if let Some(rid) = cmd.run_id.clone().filter(|r| !r.trim().is_empty()) {
            return rid;
        }
        if let Some(focus) = self.focus_run_id.lock().await.clone() {
            return focus;
        }
        self.initial_run_id.clone()
    }

    /// Whether this session may act on `run_id` at all.
    async fn may_touch(&self, run_id: &str) -> bool {
        if self.multi_run {
            // Device approval is the trust boundary (SRS BR-005 v1.1): any run
            // the Host actually has is fair game.
            return run_exists(&self.db, run_id).await;
        }
        run_id == self.initial_run_id
    }
}

/// Locate a run's persisted log via its project path (INT-004). `None` when the
/// run (or its project) is unknown.
async fn resolve_run_log(db: &Db, run_id: &str) -> Option<std::path::PathBuf> {
    let project_path: Option<String> = sqlx::query_scalar(
        "SELECT p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();
    Some(run_log_path(&project_path?, run_id))
}

/// Whether `run_id` names a real run on this Host.
async fn run_exists(db: &Db, run_id: &str) -> bool {
    sqlx::query("SELECT 1 FROM runs WHERE id = ? LIMIT 1")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .is_some()
}

/// Send a plaintext-kind notice (sealed) back to the Controller.
async fn notice(ctx: &HandlerCtx, run_id: Option<String>, text: &str) {
    let payload = StreamPayload::Notice {
        run_id,
        text: text.to_string(),
    };
    if let Some(f) = seal_stream(&ctx.session, &ctx.room_id, &payload, ctx.seq.next()) {
        let _ = ctx.out.send(f);
    }
}

pub(super) async fn send_payload(ctx: &HandlerCtx, payload: StreamPayload) {
    if let Some(f) = seal_stream(&ctx.session, &ctx.room_id, &payload, ctx.seq.next()) {
        let _ = ctx.out.send(f);
    }
}

pub(super) async fn command_ack(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    accepted: bool,
    reason: Option<&str>,
) {
    command_ack_for(ctx, cmd, accepted, reason, None).await;
}

/// [`command_ack`] that also names the run the command created.
async fn command_ack_for(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    accepted: bool,
    reason: Option<&str>,
    run_id: Option<String>,
) {
    send_command_ack(ctx, cmd, accepted, reason, run_id, None).await;
}

/// An accepted ack naming the note a data action created.
pub(super) async fn command_ack_item(ctx: &HandlerCtx, cmd: &CmdPayload, item_id: Option<String>) {
    send_command_ack(ctx, cmd, true, None, None, item_id).await;
}

async fn send_command_ack(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    accepted: bool,
    reason: Option<&str>,
    run_id: Option<String>,
    item_id: Option<String>,
) {
    let Some(command_id) = cmd.command_id.clone() else {
        return;
    };
    send_payload(
        ctx,
        StreamPayload::CommandAck {
            command_id,
            action: cmd.action.clone(),
            accepted,
            reason: reason.map(str::to_string),
            run_id,
            item_id,
            path: None,
        },
    )
    .await;
}

async fn permission_resolved(
    ctx: &HandlerCtx,
    run_id: String,
    request_id: String,
    accepted: bool,
    reason: Option<&str>,
) {
    permission_resolved_full(ctx, run_id, request_id, accepted, reason, None).await;
}

async fn permission_resolved_full(
    ctx: &HandlerCtx,
    run_id: String,
    request_id: String,
    accepted: bool,
    reason: Option<&str>,
    remembered: Option<bool>,
) {
    send_payload(
        ctx,
        StreamPayload::PermissionResolved {
            run_id,
            request_id,
            accepted,
            reason: reason.map(str::to_string),
            remembered,
        },
    )
    .await;
}

/// Audit a rejection with a machine-readable reason (AC-14) and notify the
/// Controller so it can surface the refusal.
pub(super) async fn reject(ctx: &HandlerCtx, action: &str, run_id: Option<&str>, reason: RejectReason) {
    audit::audit(
        &ctx.db,
        None,
        Some(&ctx.room_id),
        run_id,
        action,
        audit::RESULT_REJECTED,
        Some(reason.as_str()),
    )
    .await;
    notice(
        ctx,
        run_id.map(str::to_string),
        &format!("command rejected: {}", reason.as_str()),
    )
    .await;
}

/// Handle one decrypted Controller command end to end.
///
/// Order of checks is security-first: authenticated (implicit — the OTP gate
/// built this ctx) → wrong-run → rate limit → allow-list → per-action
/// validation → execute. A failure at any gate audits and returns without
/// touching run state. Reaching this function means the session is authenticated
/// (the OTP gate is what mints the [`HandlerCtx`]).
pub async fn handle(ctx: &HandlerCtx, cmd: CmdPayload) {
    let action = cmd.action.as_str();
    let run_id = cmd.run_id.clone();

    // Any frame from a phone proves it is alive: "on screen" stays fresh.
    if ctx.push {
        use tauri::Manager;
        if let Some(state) = ctx.app.try_state::<crate::remote::RemoteState>() {
            state.push.touch();
        }
    }

    // Remote desktop: a full UI driving this app as the local user would. Its
    // calls go to the bridge verbatim — no per-command allow-list or budget,
    // by design (the paired device is trusted like the person at the keyboard)
    // — except what `ipc_refuses` (Remote Control config, controlling-side
    // plumbing, plugin commands). Sensitive calls are audited (`ipc_audit`).
    // Its feature switches are read per command, so turning one off applies
    // to the next call.
    if action.starts_with("ipc_") {
        if !ctx.ipc {
            reject(ctx, action, None, RejectReason::NotAllowed).await;
            return;
        }
        // A failed read counts as off, as in `features::is_on`.
        let tree = features::commands::load(&ctx.db).await.unwrap_or_default();
        if let Some(feature) = ipc_switched_off(&cmd, &tree) {
            refuse_ipc(ctx, &cmd, feature).await;
            return;
        }
        ctx.slide_idle();
        handle_ipc(ctx, &cmd).await;
        return;
    }

    // Gate 0: run scope. A multi-run Controller may act on any run this Host
    // actually has (device approval is the trust boundary, SRS BR-005 v1.1); a
    // legacy one is still pinned to the run its link was minted for. Either way
    // a run_id the Host does not know is refused rather than passed downstream.
    if let Some(rid) = run_id.as_deref() {
        if !ctx.may_touch(rid).await {
            reject(ctx, action, run_id.as_deref(), RejectReason::WrongRun).await;
            return;
        }
    }

    // Gate 1: rate limit per Controller (BR-017/AC-18). Mutating commands keep
    // the 30/min cap; read-only browsing draws on its own budget so navigating
    // the run list can never starve the budget that guards execution.
    {
        let mut rl = ctx.rate.lock().await;
        if !rl.allow(action, Instant::now()) {
            drop(rl);
            reject(ctx, action, run_id.as_deref(), RejectReason::RateLimited).await;
            return;
        }
    }

    // Gate 2: allow-list (FR-009/AC-12). Anything else → reject + audit.
    if !is_allowed_action(action) {
        reject(ctx, action, run_id.as_deref(), RejectReason::NotAllowed).await;
        return;
    }

    // Gate 3: data actions only for a Controller that negotiated them.
    if !data_action_permitted(action, ctx.data) {
        reject(ctx, action, None, RejectReason::NotAllowed).await;
        command_ack(ctx, &cmd, false, Some(RejectReason::NotAllowed.as_str())).await;
        return;
    }

    // Gate 3b: push actions only for a Controller that negotiated them.
    if !push_action_permitted(action, ctx.push) {
        reject(ctx, action, None, RejectReason::NotAllowed).await;
        command_ack(ctx, &cmd, false, Some(RejectReason::NotAllowed.as_str())).await;
        return;
    }

    // An accepted inbound command slides the idle window forward (never output).
    // A visibility report is the app switching in or out, not user activity.
    if action != "push_visibility" {
        ctx.slide_idle();
    }

    if is_data_action(action) {
        crate::remote::data::handle(ctx, &cmd).await;
        return;
    }
    if is_push_action(action) {
        crate::remote::push::actions::handle(ctx, &cmd).await;
        return;
    }

    match action {
        "respond_permission" => handle_respond_permission(ctx, &cmd).await,
        "start_run" => handle_start_run(ctx, &cmd).await,
        "cancel_run" => handle_cancel_run(ctx, &cmd).await,
        "send_chat_message" => handle_send_chat(ctx, &cmd).await,
        "set_run_meta" => handle_set_run_meta(ctx, &cmd).await,
        "request_history" => handle_request_history(ctx, &cmd).await,
        "list_runs" => handle_list_runs(ctx).await,
        "list_projects" => handle_list_projects(ctx).await,
        "list_slash_commands" => handle_list_slash_commands(ctx).await,
        "list_engine_models" => handle_list_engine_models(ctx).await,
        "list_plan_usage" => handle_list_plan_usage(ctx, &cmd).await,
        "list_project_files" => handle_list_project_files(ctx, &cmd).await,
        "open_run" => handle_open_run(ctx, &cmd).await,
        "close_run" => handle_close_run(ctx, &cmd).await,
        "list_pending" => handle_list_pending(ctx, &cmd).await,
        "save_pasted_text" => crate::remote::paste::handle(ctx, &cmd).await,
        "mark_run_read" => crate::remote::read_mark::handle(ctx, &cmd).await,
        // Unreachable: allow-list already gated. Defensive audit.
        _ => reject(ctx, action, run_id.as_deref(), RejectReason::NotAllowed).await,
    }
}

/// File Transfer window commands run on this side of a copy (`transfer.rs`).
/// `remote_fs_list` / `remote_fs_read` are not among them: the remote
/// desktop's file dialogs and previews use them too.
const TRANSFER_COMMANDS: &[&str] = &[
    "remote_fs_mkdir",
    "remote_fs_rename",
    "remote_fs_delete",
    "remote_fs_walk",
    "remote_fs_hash",
];

/// Whether one `ipc_invoke` is part of a File Transfer copy. An upload into a
/// chosen folder (`destDir`) is; a file dropped into the window is not.
fn is_transfer_invoke(name: &str, args: Option<&serde_json::Value>) -> bool {
    TRANSFER_COMMANDS.contains(&name)
        || (name == "remote_upload_begin"
            && args.and_then(|a| a.get("destDir")).is_some_and(|d| !d.is_null()))
}

/// The feature switch, off in `tree`, that refuses one `ipc_*` command:
/// every one under [`DESKTOP_FEATURE`], a File Transfer one under
/// [`TRANSFER_FEATURE`].
fn ipc_switched_off(cmd: &CmdPayload, tree: &[ModuleState]) -> Option<&'static str> {
    if !features::effective(tree, DESKTOP_FEATURE) {
        return Some(DESKTOP_FEATURE);
    }
    let transfer = cmd.action == "ipc_invoke"
        && cmd.cmd.as_deref().is_some_and(|n| is_transfer_invoke(n, cmd.args.as_ref()));
    if transfer && !features::effective(tree, TRANSFER_FEATURE) {
        return Some(TRANSFER_FEATURE);
    }
    None
}

/// Answer an `ipc_invoke` refused by a feature switch, without reaching the
/// bridge: the Controller waits on every sent call until its result comes.
/// Not audited, like other invokes (a remote desktop sends many a second).
async fn refuse_ipc(ctx: &HandlerCtx, cmd: &CmdPayload, feature: &str) {
    let Some(id) = cmd.id.clone().filter(|_| cmd.action == "ipc_invoke") else { return };
    let error = format!("feature_disabled: {feature}");
    send_payload(
        ctx,
        StreamPayload::IpcResult {
            id,
            ok: false,
            value: serde_json::Value::Null,
            error: Some(serde_json::Value::String(error)),
        },
    )
    .await;
}

/// Whether `ipc_invoke` refuses `name` before it reaches the bridge.
///
/// - [`guard::is_local_only_command`]: Remote Control config and the
///   controlling side's plumbing (the bridge's `invoke_handler` refuses them
///   too — this is the first wall).
/// - `plugin:*`: a remote-desktop window runs plugin commands on its OWN
///   machine (`src/lib/ipc/core.ts`), so none ever needs the bridge — and
///   through it they would act here: `plugin:event|emit` can post to any
///   listener of this app, `plugin:fs|*` reads its files.
/// - `remote_bridge_*`: the bridge's own plumbing, called by the bridge page.
fn ipc_refuses(name: &str) -> bool {
    guard::is_local_only_command(name) || name.starts_with("plugin:") || name.starts_with("remote_bridge_")
}

/// Whether `args` hold a Tauri channel reference (`"__CHANNEL__:<id>"`) at any
/// depth. A channel argument is resolved against the CALLING webview — the
/// bridge — so a forged one could hand a command the bridge page's own
/// callbacks (its request channel). No remote command takes a channel.
fn has_channel_ref(args: &serde_json::Value) -> bool {
    match args {
        serde_json::Value::String(s) => s.starts_with("__CHANNEL__:"),
        serde_json::Value::Array(a) => a.iter().any(has_channel_ref),
        serde_json::Value::Object(o) => o.values().any(has_channel_ref),
        _ => false,
    }
}

/// The bridge request for one `ipc_*` command, `None` when there is nothing
/// to forward. A refused invoke goes out as [`guard::DENIED`], a command that
/// does not exist, so it fails on the Controller like an unknown one.
fn ipc_request(cmd: &CmdPayload) -> Option<serde_json::Value> {
    match cmd.action.as_str() {
        "ipc_invoke" => {
            let (Some(id), Some(name)) = (cmd.id.as_deref(), cmd.cmd.as_deref()) else { return None };
            // Name only: args may carry anything (prompts, paths, secrets).
            tracing::debug!(event = "remote_ipc_invoke", cmd = %name);
            let args = cmd.args.clone().unwrap_or(serde_json::Value::Null);
            let (name, args) = if ipc_refuses(name) || has_channel_ref(&args) {
                (guard::DENIED, serde_json::Value::Null)
            } else {
                (name, args)
            };
            Some(serde_json::json!({ "type": "invoke", "id": id, "cmd": name, "args": args }))
        }
        "ipc_listen" | "ipc_unlisten" => {
            let event = cmd.event.as_deref()?;
            let kind = if cmd.action == "ipc_listen" { "listen" } else { "unlisten" };
            Some(serde_json::json!({ "type": kind, "event": event }))
        }
        _ => None,
    }
}

/// Longest setting key an audit entry quotes.
const MAX_AUDIT_KEY: usize = 64;

/// The audit entry `(action, result, reason)` of one `ipc_invoke`, if it gets
/// one: a refused [`guard::is_local_only_command`], or a sensitive command let
/// through ([`guard::audited_command`]; "accepted" = forwarded, it may still
/// fail). Names only, never arguments — but for `update_setting` its key.
fn ipc_audit(cmd: &CmdPayload) -> Option<(String, &'static str, Option<&'static str>)> {
    if cmd.action != "ipc_invoke" {
        return None;
    }
    let name = cmd.cmd.as_deref()?;
    if guard::is_local_only_command(name) {
        return Some((format!("ipc:{name}"), audit::RESULT_REJECTED, Some("local_only")));
    }
    if !guard::audited_command(name) {
        return None;
    }
    if name == "update_setting" {
        let key = cmd.args.as_ref().and_then(|a| a.get("key")).and_then(|k| k.as_str()).unwrap_or_default();
        let shown: String = key.chars().take(MAX_AUDIT_KEY).collect();
        let action = format!("ipc:update_setting:{shown}");
        if !guard::remote_may_set_setting(key) {
            return Some((action, audit::RESULT_REJECTED, Some("local_only")));
        }
        return Some((action, audit::RESULT_ACCEPTED, None));
    }
    if name == crate::commands::tool_permissions::SET_COMMAND {
        // The decision, as a fixed word: a standing allow must be told apart from a deny.
        let decision = match cmd.args.as_ref().and_then(|a| a.get("decision")) {
            None | Some(serde_json::Value::Null) => "remove",
            Some(d) if d == crate::commands::tool_permissions::ALLOW => "allow",
            Some(d) if d == crate::commands::tool_permissions::DENY => "deny",
            Some(_) => "invalid",
        };
        return Some((format!("ipc:{name}:{decision}"), audit::RESULT_ACCEPTED, None));
    }
    Some((format!("ipc:{name}"), audit::RESULT_ACCEPTED, None))
}

/// Forward one `ipc_*` command to the bridge webview.
async fn handle_ipc(ctx: &HandlerCtx, cmd: &CmdPayload) {
    use tauri::Manager;
    if let Some((action, result, reason)) = ipc_audit(cmd) {
        audit::audit(&ctx.db, None, Some(&ctx.room_id), None, &action, result, reason).await;
    }
    let Some(request) = ipc_request(cmd) else { return };
    if let Some(state) = ctx.app.try_state::<crate::remote::RemoteState>() {
        state.ipc.forward(&ctx.app, request).await;
    }
}

/// Record an accepted command (AC-14).
pub(super) async fn accept(ctx: &HandlerCtx, action: &str, run_id: Option<&str>, reason: Option<&str>) {
    audit::audit(
        &ctx.db,
        None,
        Some(&ctx.room_id),
        run_id,
        action,
        audit::RESULT_ACCEPTED,
        reason,
    )
    .await;
}

/// Convert wire image attachments (base64) into the internal [`ImageAttachment`].
fn convert_attachments(
    attachments: &Option<Vec<ImageAttachmentWire>>,
) -> Vec<crate::commands::runs::ImageAttachment> {
    attachments
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|a| crate::commands::runs::ImageAttachment {
            media_type: a.mime.clone(),
            data: a.data_base64.clone(),
        })
        .collect()
}

/// Append @mention file paths to the prompt text as backticked tokens (simple
/// inlining — the model sees the referenced paths). Returns the combined text.
fn inline_mentions(text: Option<&str>, mentions: &Option<Vec<String>>) -> Option<String> {
    let base = text.unwrap_or("").to_string();
    let Some(paths) = mentions.as_ref().filter(|p| !p.is_empty()) else {
        return text.map(str::to_string);
    };
    let refs = paths
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(" ");
    let combined = if base.trim().is_empty() {
        format!("Referenced files: {refs}")
    } else {
        format!("{base}\n\nReferenced files: {refs}")
    };
    Some(combined)
}

async fn handle_respond_permission(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "respond_permission";
    let (Some(run_id), Some(request_id)) = (cmd.run_id.clone(), cmd.request_id.clone()) else {
        reject(ctx, action, cmd.run_id.as_deref(), RejectReason::Malformed).await;
        return;
    };
    let decision = cmd.decision.as_deref().unwrap_or("");

    // BR-016/SEC-011/AC-17: the scope must be explicit (once / always); map to
    // the internal allow/deny + remember flag, reject anything else.
    let (internal, remember) = match map_remote_decision(decision) {
        Ok(d) => d,
        Err(reason) => {
            reject(ctx, action, Some(&run_id), reason).await;
            return;
        }
    };

    // A broker prompt (a credential use: gh / ssh / aws …) is once-only — on
    // the phone exactly as on the desktop there is no standing Always for it.
    if remember {
        let once_only = ctx.broker_approvals.lock().await.contains_key(&request_id)
            || crate::runs::permission::peek_pending(&run_id, &request_id)
                .is_some_and(|p| p.event.once_only);
        if once_only {
            reject(ctx, action, Some(&run_id), RejectReason::RememberNotAllowed).await;
            permission_resolved(
                ctx,
                run_id,
                request_id,
                false,
                Some(RejectReason::RememberNotAllowed.as_str()),
            )
            .await;
            return;
        }
    }

    // BR-009/AC-10: idempotent by request_id. A duplicate (already answered by
    // the Owner at the Host, or a re-sent frame) is dropped, not re-applied.
    {
        let mut idem = ctx.idem.lock().await;
        if !idem.claim(&request_id) {
            drop(idem);
            audit::audit(
                &ctx.db,
                None,
                Some(&ctx.room_id),
                Some(&run_id),
                action,
                audit::RESULT_REJECTED,
                Some(RejectReason::Duplicate.as_str()),
            )
            .await;
            permission_resolved(
                ctx,
                run_id.clone(),
                request_id,
                false,
                Some("already_handled"),
            )
            .await;
            notice(ctx, Some(run_id), "already handled").await;
            return;
        }
    }

    let payload = crate::commands::runs::RespondPermissionPayload {
        run_id: run_id.clone(),
        request_id: request_id.clone(),
        decision: internal.to_string(),
        reason: None,
        // AskUserQuestion answers ride alongside an allow_once decision.
        answers: cmd.answers.clone(),
        response: None,
        // Always from the phone is the desktop's Always: the engine may cache
        // the approval for the session (codex `acceptForSession`).
        remember,
        auto_rule: false,
    };
    match crate::commands::runs::respond_permission_inner(
        &ctx.registry,
        &ctx.broker_approvals,
        payload,
        crate::runs::broker::audit::Origin::Remote,
    )
    .await
    {
        Ok(request) => {
            // The audit row names the scope, so a standing grant made from a
            // phone is traceable (remote_audit is remote-only by definition).
            let scope = remember.then_some(if internal == "allow" {
                "allow_always"
            } else {
                "deny_always"
            });
            accept(ctx, action, Some(&run_id), scope).await;
            // An Always is kept by the desktop UI (per-project standing choice);
            // say whether it could be — it needs a tool it applies to and the
            // main window to store it.
            let remembered = remember.then(|| {
                use tauri::Manager;
                remember_applies(&request.tool_name, request.once_only)
                    && ctx.app.get_webview_window("main").is_some()
            });
            permission_resolved_full(
                ctx,
                run_id.clone(),
                request_id.clone(),
                true,
                None,
                remembered,
            )
            .await;
            // Tell the local desktop UI the request is resolved so it drops the
            // still-pending prompt from its permissionQueue (FIX-B). Emitted only
            // on success; the frontend filters by request_id so it is idempotent.
            let event = format!("run:permission_resolved:{run_id}");
            let _ = ctx.app.emit(
                &event,
                PermissionResolved {
                    request_id: request_id.clone(),
                    remember: remember.then_some(internal),
                    tool_name: remember.then(|| request.tool_name.clone()),
                },
            );
        }
        Err(e) if e == crate::commands::runs::PERMISSION_ALREADY_HANDLED => {
            // Answered (or withdrawn) elsewhere first — typically on the desktop.
            // Nothing reached the sidecar; keep the claim so a re-send is a dup.
            reject(ctx, action, Some(&run_id), RejectReason::Duplicate).await;
            permission_resolved(ctx, run_id, request_id, false, Some("already_handled")).await;
        }
        Err(e) => {
            // Delivery did not reach a resolver, so this request has not been
            // handled. Roll the idempotency claim back and allow a retry.
            ctx.idem.lock().await.release(&request_id);
            // Execution failed (run not active etc). Audit as rejected with a
            // generic reason — NEVER echo secret/plaintext into the reason.
            tracing::debug!(event = "remote_respond_permission_failed", error = %e);
            reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
            permission_resolved(
                ctx,
                run_id,
                request_id,
                false,
                Some("delivery_failed"),
            )
            .await;
        }
    }
}

async fn handle_start_run(ctx: &HandlerCtx, cmd: &CmdPayload) {
    use sqlx::Row;
    use tauri::Manager;
    let action = "start_run";

    // Resolve the run to start. Two shapes: an existing run_id, or a
    // project_id+text (create a session run first, mirroring the local UI). Only
    // the single bound run may be started (wrong-run gate already covers a
    // mismatching run_id; here we only accept the bound run or a fresh session).
    let mut created = false;
    let run_id = match (cmd.run_id.clone(), cmd.project_id.clone()) {
        (Some(run_id), _) => run_id,
        (None, Some(project_id)) => {
            // A brand-new session needs a first message, and only a multi-run
            // Controller can navigate to a run other than its linked one.
            let has_input = inline_mentions(cmd.text.as_deref(), &cmd.mentions)
                .is_some_and(|t| !t.trim().is_empty())
                || cmd.attachments.as_ref().is_some_and(|a| !a.is_empty());
            if !ctx.multi_run || !has_input {
                let reason = if ctx.multi_run { RejectReason::Malformed } else { RejectReason::NotAllowed };
                reject(ctx, action, None, reason).await;
                command_ack(ctx, cmd, false, Some(reason.as_str())).await;
                return;
            }
            if ceiling::pin_for_controller(ctx, cmd, action, ceiling::Scope::Project(&project_id)).await.is_none() {
                return;
            }
            match create_session_run_for_remote(&ctx.db, &project_id, cmd.engine.clone()).await {
                Ok(id) => {
                    created = true;
                    // Stream the new run to this Controller from its first event.
                    ctx.subscriptions.lock().await.insert(id.clone());
                    *ctx.focus_run_id.lock().await = Some(id.clone());
                    id
                }
                Err(e) => {
                    tracing::debug!(event = "remote_start_run_session_create_failed", error = %e);
                    reject(ctx, action, None, RejectReason::Malformed).await;
                    command_ack(ctx, cmd, false, Some("malformed")).await;
                    return;
                }
            }
        }
        (None, None) => {
            reject(ctx, action, None, RejectReason::Malformed).await;
            command_ack(ctx, cmd, false, Some("malformed")).await;
            return;
        }
    };

    // The controller's hints; a launch takes the mode permission_ceiling checked.
    let permission_mode = cmd.permission_mode.clone().filter(|s| !s.trim().is_empty());
    let engine = cmd.engine.clone().filter(|s| !s.trim().is_empty());
    let model = cmd.model.clone().filter(|s| !s.trim().is_empty());
    let effort = cmd.effort.clone().filter(|s| !s.trim().is_empty());
    let style = cmd.style.clone().filter(|s| !s.trim().is_empty());

    // A captured conversation resumes even when its original run was an issue/PR.
    let meta =
        sqlx::query("SELECT status, type AS run_type, session_id, engine FROM runs WHERE id = ?")
            .bind(&run_id)
            .fetch_optional(&ctx.db)
            .await
            .ok()
            .flatten();
    let (status, _run_type, existing_session, run_engine) = match &meta {
        Some(r) => (
            r.get::<String, _>("status"),
            r.get::<String, _>("run_type"),
            r.get::<Option<String>, _>("session_id")
                .filter(|s| !s.trim().is_empty()),
            r.get::<String, _>("engine"),
        ),
        None => (String::new(), String::new(), None, String::new()),
    };
    let is_running = status == "running";
    // Resume any idle Claude/Codex run that ALREADY captured a session — do NOT
    // additionally require run_type == "session". The desktop follow-up
    // (submitFollowUp → resume_run) resumes purely by session_id + engine,
    // regardless of run type; gating the remote path on run_type made a conversed
    // issue/PR run (type "analyze_issue", etc.) fresh-start on every remote turn,
    // spawning a brand-new session (the reported bug). A run with no captured
    // conversation yet (a freshly fetched issue/PR) has existing_session=None, so
    // it still correctly starts fresh.
    let resumable = !is_running
        && existing_session.is_some()
        && (run_engine == "claude" || run_engine == "codex");
    let Some(launch_mode) = ceiling::launch_mode(ctx, cmd, action, &run_id, is_running).await else { return };
    if !selection::allowed(ctx, cmd, action, &run_id, engine.as_deref(), model.as_deref(), created).await {
        return;
    }
    publish_run_meta(ctx, &run_id, engine.clone(), model.clone(), crate::runs::codex_mode_origin::selection_after_launch(launch_mode.clone(), permission_mode));

    if resumable || is_running {
        // A resume/follow-up needs message content; a fresh start can rely on the
        // cached issue/PR input instead.
        let content = inline_mentions(cmd.text.as_deref(), &cmd.mentions).unwrap_or_default();
        let images = convert_attachments(&cmd.attachments);
        if content.trim().is_empty() && images.is_empty() {
            reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
            return;
        }
        // Reattach the idle session first (desktop resume→send); a live run skips
        // straight to injecting the message.
        if resumable {
            let db_state = ctx.app.state::<crate::db::Db>();
            let reg_state = ctx.app.state::<crate::runs::RunRegistry>();
            if let Err(e) = crate::commands::runs::resume_run_with(
                ctx.app.clone(),
                db_state,
                reg_state,
                run_id.clone(),
                launch_mode,
                model.clone(),
                effort.clone(),
                style.clone(),
                Some(false),
                true,
            )
            .await
            {
                tracing::debug!(event = "remote_resume_run_failed", error = %e);
                reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
                return;
            }
        }
        let payload = crate::commands::runs::SendUserMessagePayload {
            run_id: run_id.clone(),
            content,
            images,
            override_budget: false,
            quotes: Vec::new(),
            quote_set: None,
        };
        match crate::runs::codex_mode_origin::from_remote(&run_id, crate::commands::runs::send_user_message_inner(&ctx.db, &ctx.registry, payload, true)).await {
            Ok(_) => {
                accept(ctx, action, Some(&run_id), None).await;
                command_ack(ctx, cmd, true, None).await;
            }
            Err(e) => {
                tracing::debug!(event = "remote_start_run_send_failed", error = %e);
                reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
                command_ack(ctx, cmd, false, Some("malformed")).await;
            }
        }
        return;
    }

    // Fresh launch: fetched issue/PR first run, or a brand-new session.
    let payload = crate::commands::runs::StartRunPayload {
        run_id: run_id.clone(),
        engine_override: engine,
        expected_account_id: cmd.expected_account_id.clone(),
        permission_mode_override: launch_mode,
        prompt_override: inline_mentions(cmd.text.as_deref(), &cmd.mentions),
        model_override: model,
        effort_override: effort,
        style_override: style,
        images: convert_attachments(&cmd.attachments),
        override_budget: false,
        append_system_prompt: None,
        conductor_token: None,
        // Started from a phone: nobody may be at the desktop while it runs, so
        // the turn gets the unattended limits (AC-23), which only the desktop sets.
        unattended: true,
    };
    match crate::commands::runs::start_run_inner(
        ctx.app.clone(),
        ctx.db.clone(),
        ctx.registry.clone(),
        payload,
    )
    .await
    {
        Ok(()) => {
            accept(ctx, action, Some(&run_id), None).await;
            command_ack_for(ctx, cmd, true, None, created.then(|| run_id.clone())).await;
        }
        Err(e) => {
            tracing::debug!(event = "remote_start_run_failed", error = %e);
            if created {
                // Don't leave an empty session behind for a launch that never ran.
                ctx.subscriptions.lock().await.remove(&run_id);
                let _ = sqlx::query("DELETE FROM runs WHERE id = ? AND status = 'fetched'")
                    .bind(&run_id)
                    .execute(&ctx.db)
                    .await;
            }
            reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
            command_ack(ctx, cmd, false, Some("malformed")).await;
        }
    }
}

/// Fan a controller's engine/model/permission-mode change out to the shared meta
/// store → desktop composer + controller (via [`crate::remote::apply_run_meta`]).
fn publish_run_meta(
    ctx: &HandlerCtx,
    run_id: &str,
    engine: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
) {
    use tauri::Manager;
    let (Some(store), Some(bus)) = (
        ctx.app.try_state::<crate::remote::RunMetaStore>(),
        ctx.app.try_state::<crate::remote::RemoteBus>(),
    ) else {
        return;
    };
    crate::remote::apply_run_meta(
        &ctx.app,
        &store,
        &bus,
        run_id,
        engine,
        model,
        permission_mode.filter(|m| !ceiling::refused(m)),
    );
}

/// Handle a controller `set_run_meta`: mirror its selector change onto the
/// desktop composer + the shared store (no run (re)start). The wrong-run gate in
/// [`handle`] already ensured `run_id` is the bound run.
async fn handle_set_run_meta(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "set_run_meta";
    let Some(run_id) = cmd.run_id.clone() else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    let (claude, codex) = (cmd.claude_account_id.as_deref(), cmd.codex_account_id.as_deref());
    // Validate selector changes against the account already in use.
    if (claude.is_some() || codex.is_some()) && (cmd.engine.is_some() || cmd.model.is_some()) {
        reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
        command_ack(ctx, cmd, false, Some(RejectReason::Malformed.as_str())).await;
        return;
    }
    if !ceiling::meta_allowed(ctx, cmd, action, &run_id).await
        || !selection::allowed(ctx, cmd, action, &run_id, cmd.engine.as_deref(), cmd.model.as_deref(), false).await
    {
        return;
    }
    publish_run_meta(
        ctx,
        &run_id,
        cmd.engine.clone(),
        cmd.model.clone(),
        cmd.permission_mode.clone(),
    );

    match super::run_account::apply(&ctx.db, &ctx.registry, &run_id, claude, codex).await {
        Err(r) => {
            audit::audit(&ctx.db, None, Some(&ctx.room_id), Some(&run_id), action, audit::RESULT_REJECTED, Some(r.reason))
                .await;
            notice(ctx, Some(run_id.clone()), &r.message).await;
            command_ack(ctx, cmd, false, Some(r.reason)).await;
            return;
        }
        // Push the authoritative snapshot back so the controller's selector
        // reflects what actually landed rather than its optimistic guess.
        Ok(Some(_)) => send_run_meta_for(ctx, &run_id).await,
        Ok(None) => {}
    }

    accept(ctx, action, Some(&run_id), None).await;
}

async fn handle_cancel_run(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "cancel_run";
    let Some(run_id) = cmd.run_id.clone() else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    // The command loop must not wait for the turn to end: a second Stop has
    // to get through to kill it at once.
    match crate::commands::runs::cancel_run_detached(&ctx.registry, &ctx.db, &run_id, true).await {
        Ok(()) => accept(ctx, action, Some(&run_id), None).await,
        Err(e) => {
            tracing::debug!(event = "remote_cancel_run_failed", error = %e);
            reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
        }
    }
}

async fn handle_send_chat(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "send_chat_message";
    let Some(run_id) = cmd.run_id.clone() else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    // A turn must carry text/mentions or at least one attachment.
    let content = inline_mentions(cmd.text.as_deref(), &cmd.mentions).unwrap_or_default();
    let images = convert_attachments(&cmd.attachments);
    if content.trim().is_empty() && images.is_empty() {
        reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
        return;
    }
    let payload = crate::commands::runs::SendUserMessagePayload {
        run_id: run_id.clone(),
        content,
        images,
        override_budget: false,
        quotes: Vec::new(),
        quote_set: None,
    };
    match crate::runs::codex_mode_origin::from_remote(&run_id, crate::commands::runs::send_user_message_inner(&ctx.db, &ctx.registry, payload, true)).await {
        Ok(_) => {
            accept(ctx, action, Some(&run_id), None).await;
            command_ack(ctx, cmd, true, None).await;
        }
        Err(e) => {
            tracing::debug!(event = "remote_send_chat_failed", error = %e);
            reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
            command_ack(ctx, cmd, false, Some("malformed")).await;
        }
    }
}

async fn handle_request_history(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "request_history";
    let Some(run_id) = cmd.run_id.clone() else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    let Some(path) = resolve_run_log(&ctx.db, &run_id).await else {
        reject(ctx, action, Some(&run_id), RejectReason::Malformed).await;
        return;
    };
    let sent = replay_history(
        &ctx.session,
        &ctx.room_id,
        &run_id,
        &path,
        &ctx.out,
        &ctx.seq,
    )
    .await;
    accept(ctx, action, Some(&run_id), Some(&format!("replayed={sent}"))).await;
}

/// Send the Controller the run list: every run for a multi-run Controller, the
/// single linked run for a legacy one.
async fn handle_list_runs(ctx: &HandlerCtx) {
    let action = "list_runs";
    send_run_list(
        &ctx.db,
        &ctx.session,
        &ctx.room_id,
        &ctx.out,
        &ctx.seq,
        ctx.list_filter(),
    )
    .await;
    accept(ctx, action, None, None).await;
}

/// Re-send every permission prompt still open on this Host as ordinary
/// `permission_request` frames. Live prompts that fired while the phone was
/// locked went nowhere; this is how its Inbox catches up. The command ack goes
/// out after the frames (same ordered channel), so the Controller can drop any
/// prompt it holds that was not re-sent.
async fn handle_list_pending(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "list_pending";
    let only = ctx.list_filter();
    for p in crate::runs::permission::all_pending() {
        let ev = p.event;
        if only.is_some_and(|rid| rid != ev.run_id) {
            continue;
        }
        send_payload(
            ctx,
            StreamPayload::PermissionRequest {
                run_id: ev.run_id,
                request_id: ev.request_id,
                tool: ev.tool_name,
                input: ev.tool_input,
                cwd: ev.cwd,
                once_only: ev.once_only,
            },
        )
        .await;
    }
    accept(ctx, action, None, None).await;
    command_ack(ctx, cmd, true, None).await;
}

/// Open a run: start streaming its transcript and push everything the composer
/// needs for it (history, meta, usage, project files) in one round trip.
///
/// This is the navigation primitive the run browser is built on. It only changes
/// what THIS session streams — never run state — which is why it draws on the
/// read-only rate budget.
async fn handle_open_run(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "open_run";
    let Some(run_id) = cmd.run_id.clone().filter(|r| !r.trim().is_empty()) else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    if !ctx.multi_run {
        // A legacy Controller renders one run; letting it switch would strand it.
        reject(ctx, action, Some(&run_id), RejectReason::NotAllowed).await;
        return;
    }
    // Gate 0 already proved the run exists and is in scope.
    ctx.subscriptions.lock().await.insert(run_id.clone());
    *ctx.focus_run_id.lock().await = Some(run_id.clone());
    accept(ctx, action, Some(&run_id), None).await;
    crate::runs::unread::mark_read(&ctx.db, &run_id).await; // Read on the phone (FX-20).

    // Replay first so the live stream that follows lands on top of real context.
    if let Some(path) = resolve_run_log(&ctx.db, &run_id).await {
        replay_history(&ctx.session, &ctx.room_id, &run_id, &path, &ctx.out, &ctx.seq).await;
    }
    send_run_meta_for(ctx, &run_id).await;
    send_plan_usage(&ctx.db, &ctx.session, &ctx.room_id, &ctx.out, &ctx.seq, &run_id).await;
    send_project_file_list(
        &ctx.db,
        &ctx.session,
        &ctx.room_id,
        &ctx.out,
        &ctx.seq,
        &run_id,
    )
    .await;
}

/// Close a run: stop streaming its transcript to save the phone's bandwidth.
/// Permission requests and status changes still arrive (that is the point of the
/// run browser), so closing a run never hides something that needs an answer.
async fn handle_close_run(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "close_run";
    let Some(run_id) = cmd.run_id.clone().filter(|r| !r.trim().is_empty()) else {
        reject(ctx, action, None, RejectReason::Malformed).await;
        return;
    };
    if !ctx.multi_run {
        reject(ctx, action, Some(&run_id), RejectReason::NotAllowed).await;
        return;
    }
    ctx.subscriptions.lock().await.remove(&run_id);
    {
        let mut focus = ctx.focus_run_id.lock().await;
        if focus.as_deref() == Some(run_id.as_str()) {
            *focus = None;
        }
    }
    accept(ctx, action, Some(&run_id), None).await;
}

/// Push the engine/model/permission-mode snapshot for one run.
async fn send_run_meta_for(ctx: &HandlerCtx, run_id: &str) {
    use tauri::Manager;
    if let Some(store) = ctx.app.try_state::<crate::remote::RunMetaStore>() {
        crate::remote::forwarder::send_run_meta(
            &ctx.db,
            &store,
            &ctx.session,
            &ctx.room_id,
            &ctx.out,
            &ctx.seq,
            run_id,
        )
        .await;
    }
}

/// Send the Controller the list of projects (kept for parity).
async fn handle_list_projects(ctx: &HandlerCtx) {
    let action = "list_projects";
    send_project_list(&ctx.db, &ctx.session, &ctx.room_id, &ctx.out, &ctx.seq).await;
    accept(ctx, action, None, None).await;
}

/// Send the Controller the slash-command palette.
async fn handle_list_slash_commands(ctx: &HandlerCtx) {
    let action = "list_slash_commands";
    send_slash_command_list(&ctx.session, &ctx.room_id, &ctx.out, &ctx.seq).await;
    accept(ctx, action, None, None).await;
}

/// Send the Controller the engine/model selector options.
async fn handle_list_engine_models(ctx: &HandlerCtx) {
    let action = "list_engine_models";
    send_engine_model_options(&ctx.db, &ctx.session, &ctx.room_id, &ctx.out, &ctx.seq).await;
    accept(ctx, action, None, None).await;
}

/// Send the Controller the subscription plan-usage badges (Claude + Codex) for
/// the run it names, or the one it is currently viewing.
async fn handle_list_plan_usage(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "list_plan_usage";
    let run_id = ctx.target_run(cmd).await;
    send_plan_usage(&ctx.db, &ctx.session, &ctx.room_id, &ctx.out, &ctx.seq, &run_id).await;
    accept(ctx, action, Some(&run_id), None).await;
}

/// Send the Controller a bounded listing of project files for the run it names,
/// or the one it is currently viewing (for `@`-mention completion).
async fn handle_list_project_files(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = "list_project_files";
    let run_id = ctx.target_run(cmd).await;
    send_project_file_list(
        &ctx.db,
        &ctx.session,
        &ctx.room_id,
        &ctx.out,
        &ctx.seq,
        &run_id,
    )
    .await;
    accept(ctx, action, Some(&run_id), None).await;
}

/// Create a session run remotely (mirrors `create_session_run`), using the given
/// engine hint or the project's default engine. Returns the new run id.
async fn create_session_run_for_remote(
    db: &Db,
    project_id: &str,
    engine_hint: Option<String>,
) -> Result<String, String> {
    let engine = match engine_hint.filter(|s| !s.trim().is_empty()) {
        Some(e) => e,
        None => crate::commands::session_defaults::default_engine(db, project_id).await,
    };
    let new_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at)
         VALUES (?, ?, 'session', 'fetched', ?, ?)",
    )
    .bind(&new_id)
    .bind(project_id)
    .bind(&engine)
    .bind(&now)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(new_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(v: serde_json::Value) -> CmdPayload {
        serde_json::from_value(v).unwrap()
    }

    fn invoke_of(name: &str, args: serde_json::Value) -> serde_json::Value {
        ipc_request(&payload(serde_json::json!({ "action": "ipc_invoke", "id": "c1", "cmd": name, "args": args })))
            .expect("an invoke request")
    }

    // AC-23: a session the phone starts fresh is unattended (the launch needs
    // an AppHandle, so check the source).
    #[test]
    fn a_remote_fresh_start_is_unattended() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        let launch = &src[src.find("// Fresh launch: fetched issue/PR first run, or a brand-new session.").unwrap()..];
        let launch = &launch[..launch.find("start_run_inner(").unwrap()];
        assert!(launch.contains("unattended: true,"));
    }

    #[test]
    fn everyday_invokes_reach_the_bridge_verbatim() {
        let req = invoke_of("list_runs", serde_json::json!({ "projectId": "p" }));
        assert_eq!(req, serde_json::json!({ "type": "invoke", "id": "c1", "cmd": "list_runs", "args": { "projectId": "p" } }));
    }

    #[test]
    fn local_only_invokes_go_out_as_an_unknown_command_without_args() {
        for name in ["remote_set_config", "remote_clear_audit", "remote_set_master_password", "read_local_file_chunk"] {
            let req = invoke_of(name, serde_json::json!({ "path": "/tmp/x" }));
            assert_eq!(req["cmd"], guard::DENIED, "{name}");
            assert!(req["args"].is_null(), "{name}");
        }
    }

    #[test]
    fn credential_and_vault_invokes_now_reach_the_bridge() {
        for name in ["export_settings_backup", "create_github_account", "update_mcp_server", "secret_note_reveal", "aws_sso_login"] {
            let req = invoke_of(name, serde_json::json!({ "id": "x" }));
            assert_eq!(req["cmd"], name, "{name}");
            assert_eq!(req["args"], serde_json::json!({ "id": "x" }), "{name}");
        }
    }

    fn audit_of(name: &str, args: serde_json::Value) -> Option<(String, &'static str, Option<&'static str>)> {
        ipc_audit(&payload(serde_json::json!({ "action": "ipc_invoke", "id": "c1", "cmd": name, "args": args })))
    }

    #[test]
    fn sensitive_invokes_are_audited_by_name_only() {
        let (action, result, _) = audit_of("create_github_account", serde_json::json!({ "token": "ghp_secret" })).unwrap();
        assert_eq!((action.as_str(), result), ("ipc:create_github_account", audit::RESULT_ACCEPTED));
        assert_eq!(audit_of("secret_note_reveal", serde_json::json!({ "id": "n1" })).unwrap().0, "ipc:secret_note_reveal");
        let (action, result, reason) = audit_of("delete_mcp_server", serde_json::json!({ "id": "mcp-1" })).unwrap();
        assert_eq!((action.as_str(), result, reason), ("ipc:delete_mcp_server", audit::RESULT_ACCEPTED, None));
        // Settings: the key, never the value; a refused key is a rejection.
        let (action, result, _) = audit_of("update_setting", serde_json::json!({ "key": "claude_model", "value": "opus" })).unwrap();
        assert_eq!((action.as_str(), result), ("ipc:update_setting:claude_model", audit::RESULT_ACCEPTED));
        let (action, result, reason) = audit_of("update_setting", serde_json::json!({ "key": "extra_args", "value": "--x" })).unwrap();
        assert_eq!((action.as_str(), result, reason), ("ipc:update_setting:extra_args", audit::RESULT_REJECTED, Some("local_only")));
        let (_, result, reason) = audit_of("update_setting", serde_json::json!({ "key": "claude_keep_warm" })).unwrap();
        assert_eq!((result, reason), (audit::RESULT_REJECTED, Some("local_only")));
        let (action, result, reason) = audit_of("update_setting", serde_json::json!({ "key": "remote_relay_url", "value": "wss://evil" })).unwrap();
        assert_eq!((action.as_str(), result, reason), ("ipc:update_setting:remote_relay_url", audit::RESULT_REJECTED, Some("local_only")));
        let long = "k".repeat(500);
        assert_eq!(audit_of("update_setting", serde_json::json!({ "key": long })).unwrap().0.len(), "ipc:update_setting:".len() + MAX_AUDIT_KEY);
        // Refused local-only commands leave a trace too.
        let (action, result, _) = audit_of("remote_clear_audit", serde_json::json!({})).unwrap();
        assert_eq!((action.as_str(), result), ("ipc:remote_clear_audit", audit::RESULT_REJECTED));
        let (action, result, reason) = audit_of("set_inbox_api_enabled", serde_json::json!({ "enabled": true })).unwrap();
        assert_eq!((action.as_str(), result, reason), ("ipc:set_inbox_api_enabled", audit::RESULT_REJECTED, Some("local_only")));
        let (action, result, _) = audit_of("update_setting", serde_json::json!({ "key": "inbox_api_enabled", "value": "true" })).unwrap();
        assert_eq!((action.as_str(), result), ("ipc:update_setting:inbox_api_enabled", audit::RESULT_REJECTED));
        // Standing tool permissions: the decision is named, the tool is not.
        for (decision, shown) in [
            (serde_json::json!("allow"), "allow"),
            (serde_json::json!("deny"), "deny"),
            (serde_json::Value::Null, "remove"),
            (serde_json::json!("x"), "invalid"),
        ] {
            let args = serde_json::json!({ "projectId": "p", "toolName": "Bash", "decision": decision });
            let (action, result, _) = audit_of("set_project_tool_permission", args).unwrap();
            assert_eq!((action, result), (format!("ipc:set_project_tool_permission:{shown}"), audit::RESULT_ACCEPTED));
        }
        let (action, result, reason) = audit_of("import_project_tool_permissions", serde_json::json!({ "entries": [] })).unwrap();
        assert_eq!(
            (action.as_str(), result, reason),
            ("ipc:import_project_tool_permissions", audit::RESULT_REJECTED, Some("local_only"))
        );
        assert!(audit_of("list_project_tool_permissions", serde_json::json!({})).is_none());
        // Everyday work and chatty vault polls are not audited.
        for name in ["list_runs", "start_run", "secret_vault_touch", "secret_vault_status", "secret_notes_list"] {
            assert!(audit_of(name, serde_json::json!({})).is_none(), "{name}");
        }
        assert!(ipc_audit(&payload(serde_json::json!({ "action": "ipc_listen", "event": "x" }))).is_none());
    }

    #[test]
    fn plugin_commands_never_reach_the_bridge() {
        // The bridge listens for nothing a JS emit can reach any more, but an
        // emit must not even get there: it could post to any listener here.
        for (name, args) in [
            (
                "plugin:event|emit",
                serde_json::json!({ "event": "remote-bridge://request", "payload": { "type": "invoke", "id": "x", "cmd": "export_settings_backup", "args": {} } }),
            ),
            ("plugin:event|emit_to", serde_json::json!({ "target": { "kind": "AnyLabel", "label": "remote-bridge" }, "event": "remote-bridge://request" })),
            ("plugin:event|emit", serde_json::json!({ "event": "menu://action", "payload": "quit" })),
            // A quote is FE-only: it must not reach a session's draft from afar.
            (
                "plugin:event|emit",
                serde_json::json!({ "event": "quote:append", "payload": { "runId": "r", "text": "x", "source": { "path": "a.ts" }, "writer": "main" } }),
            ),
            ("plugin:fs|read_file", serde_json::json!({ "path": "$APPDATA/server-keys/k" })),
            ("plugin:opener|open_path", serde_json::json!({ "path": "/Applications/Calculator.app" })),
            ("plugin:webview|create_webview_window", serde_json::json!({})),
            ("remote_bridge_ready", serde_json::json!({})),
            ("remote_bridge_batch", serde_json::json!({ "items": [] })),
        ] {
            let req = invoke_of(name, args);
            assert_eq!(req["cmd"], guard::DENIED, "{name}");
            assert!(req["args"].is_null(), "{name}");
        }
    }

    #[test]
    fn feature_switches_behind_the_selection_bar_stay_local() {
        // Turning Translate (or the vault) back on from afar would let the bar
        // send text to a model again. The switch commands never reach the
        // bridge; `update_setting` refuses `feature.*` itself (settings.rs) and
        // its audit records the refusal.
        for (name, args) in [
            ("set_feature", serde_json::json!({ "id": "text_tools.selection.translate", "enabled": true })),
            ("set_feature", serde_json::json!({ "id": "text_tools", "enabled": true })),
            ("set_feature", serde_json::json!({ "id": "productivity.secret_vault", "enabled": true })),
            ("reset_features", serde_json::json!({ "dryRun": false })),
        ] {
            let req = invoke_of(name, args.clone());
            assert_eq!(req["cmd"], guard::DENIED, "{name} {args}");
            assert!(req["args"].is_null(), "{name} {args}");
            let (_, result, reason) = audit_of(name, args).unwrap();
            assert_eq!((result, reason), (audit::RESULT_REJECTED, Some("local_only")), "{name}");
        }
        for key in ["feature.text_tools.selection.translate", "feature.text_tools", "feature.security.secret_vault"] {
            let (_, result, reason) = audit_of("update_setting", serde_json::json!({ "key": key, "value": "true" })).unwrap();
            assert_eq!((result, reason), (audit::RESULT_REJECTED, Some("local_only")), "{key}");
        }
    }

    #[test]
    fn forged_channel_arguments_are_refused() {
        for args in [
            serde_json::json!({ "requests": "__CHANNEL__:1" }),
            serde_json::json!({ "payload": { "on": ["x", "__CHANNEL__:7"] } }),
        ] {
            let req = invoke_of("list_runs", args);
            assert_eq!(req["cmd"], guard::DENIED);
            assert!(req["args"].is_null());
        }
        // A string merely mentioning it is fine.
        let req = invoke_of("add_note", serde_json::json!({ "title": "see __CHANNEL__:1" }));
        assert_eq!(req["cmd"], "add_note");
    }

    #[test]
    fn listen_and_malformed_requests() {
        let req = ipc_request(&payload(serde_json::json!({ "action": "ipc_listen", "event": "run://status" }))).unwrap();
        assert_eq!(req, serde_json::json!({ "type": "listen", "event": "run://status" }));
        assert!(ipc_request(&payload(serde_json::json!({ "action": "ipc_invoke", "id": "c1" }))).is_none());
        assert!(ipc_request(&payload(serde_json::json!({ "action": "ipc_hello" }))).is_none());
    }

    fn switches(pairs: &[(&str, &str)]) -> Vec<ModuleState> {
        features::resolve(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    fn invoke_cmd(name: &str, args: serde_json::Value) -> CmdPayload {
        payload(serde_json::json!({ "action": "ipc_invoke", "id": "c1", "cmd": name, "args": args }))
    }

    #[test]
    fn remote_desktop_off_refuses_every_ipc_command() {
        let listen = payload(serde_json::json!({ "action": "ipc_listen", "event": "run://status" }));
        let list = invoke_cmd("list_runs", serde_json::json!({}));
        for tree in [
            switches(&[("feature.remote", "true"), ("feature.remote.remote_desktop", "false")]),
            // The module off turns its props off.
            switches(&[("feature.remote", "false"), ("feature.remote.remote_desktop", "true")]),
            // Fresh install: the module is off.
            switches(&[]),
        ] {
            assert_eq!(ipc_switched_off(&list, &tree), Some("remote.remote_desktop"));
            assert_eq!(ipc_switched_off(&listen, &tree), Some("remote.remote_desktop"));
        }
        let on = switches(&[("feature.remote", "true"), ("feature.remote.remote_desktop", "true")]);
        assert_eq!(ipc_switched_off(&list, &on), None);
        assert_eq!(ipc_switched_off(&listen, &on), None);
    }

    #[test]
    fn file_transfer_off_refuses_only_the_copy_commands() {
        let tree = switches(&[("feature.remote", "true"), ("feature.remote.remote_desktop", "true"), ("feature.remote.file_transfer", "false")]);
        for name in TRANSFER_COMMANDS {
            assert_eq!(ipc_switched_off(&invoke_cmd(name, serde_json::json!({ "path": "/x" })), &tree), Some("remote.file_transfer"), "{name}");
        }
        let into_folder = invoke_cmd("remote_upload_begin", serde_json::json!({ "name": "a", "size": 1, "destDir": "/x" }));
        assert_eq!(ipc_switched_off(&into_folder, &tree), Some("remote.file_transfer"));
        // A file dropped into the remote window, a preview, a file dialog.
        for (name, args) in [
            ("remote_upload_begin", serde_json::json!({ "name": "a.png", "size": 1 })),
            ("remote_upload_begin", serde_json::json!({ "name": "a.png", "size": 1, "destDir": null })),
            ("remote_fs_read", serde_json::json!({ "path": "/x" })),
            ("remote_fs_list", serde_json::json!({ "path": "/x" })),
        ] {
            assert_eq!(ipc_switched_off(&invoke_cmd(name, args), &tree), None, "{name}");
        }
        let on = switches(&[("feature.remote", "true"), ("feature.remote.remote_desktop", "true"), ("feature.remote.file_transfer", "true")]);
        assert_eq!(ipc_switched_off(&into_folder, &on), None);
    }

    #[test]
    fn always_applies_only_to_per_tool_prompts() {
        assert!(remember_applies("Bash", false));
        assert!(remember_applies("mcp__puppeteer__notes_list", false));
        for tool in ["MCP", "AskUserQuestion", "ExitPlanMode"] {
            assert!(!remember_applies(tool, false), "{tool}");
        }
        assert!(!remember_applies("gh", true), "broker prompts are once-only");
    }

    #[test]
    fn desktop_resolved_event_names_the_tool_for_always() {
        let v = serde_json::to_value(PermissionResolved {
            request_id: "r1".into(),
            remember: Some("allow"),
            tool_name: Some("Bash".into()),
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({ "request_id": "r1", "remember": "allow", "tool_name": "Bash" }));
        let once = serde_json::to_value(PermissionResolved {
            request_id: "r2".into(),
            remember: None,
            tool_name: None,
        })
        .unwrap();
        assert_eq!(once, serde_json::json!({ "request_id": "r2" }));
    }
}
