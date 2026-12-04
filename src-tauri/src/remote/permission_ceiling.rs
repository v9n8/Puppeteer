//! The permission modes a paired device may not launch a run in.
//!
//! A run that skips every prompt (`bypassPermissions`, `dontAsk`) could read the
//! on-disk credentials no remote file read returns ([`crate::remote::guard`]),
//! so a run started or resumed from a phone / web Controller or a remote desktop
//! is refused in those modes — with a coded error and an audit row, never
//! clamped silently. The check runs on the mode the launch would really get
//! (pick, else the project's default, else the global one — unknown picks fall
//! through like the launch does), and the checked mode is then passed to the
//! launch, so nothing can resolve differently in between. The person at this
//! machine can still use every mode.

use tauri::{AppHandle, Manager, Webview};

use crate::commands::runs::{resolve_permission_mode, StartRunPayload};
use crate::db::Db;
use crate::remote::audit;
use crate::remote::command::RejectReason;
use crate::remote::handler::{command_ack, reject, HandlerCtx};
use crate::remote::protocol::CmdPayload;

/// Code of every refusal: the error prefix, the audit reason and the ack reason.
pub const REASON: &str = "permission_mode_not_allowed";
const REFUSED: &[&str] = &["bypassPermissions", "dontAsk"];

/// Whether a paired device may not use `mode` (trimmed, as the defaults are read).
pub fn refused(mode: &str) -> bool {
    REFUSED.contains(&mode.trim())
}

/// The coded error of a launch refused in `mode` (the code spelled out:
/// `backendError.test.mjs` finds it in the source).
pub fn refusal_error(mode: &str) -> String {
    format!(
        "permission_mode_not_allowed: '{}' cannot be used for a session started or resumed from a paired device; pick auto, acceptEdits, plan or default",
        mode.trim()
    )
}

/// The coded error of a default permission mode a paired device may not set.
pub fn default_refusal_error(mode: &str) -> String {
    format!(
        "permission_mode_not_allowed: '{}' cannot be set as a default permission mode from a paired device; pick auto, acceptEdits, plan or default",
        mode.trim()
    )
}

/// What a launch starts from: an existing run, or a new session in a project.
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    Run(&'a str),
    Project(&'a str),
}

/// The mode a launch in `scope` with `pick` gets — the launch's own rule.
pub async fn effective(db: &Db, scope: Scope<'_>, pick: Option<&str>) -> Result<String, String> {
    let project_id = match scope {
        Scope::Project(p) => p.to_string(),
        Scope::Run(r) => sqlx::query_scalar::<_, String>("SELECT project_id FROM runs WHERE id = ?")
            .bind(r)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "run not found".to_string())?,
    };
    let project = crate::commands::session_defaults::load(db, &project_id).await.permission_mode;
    let global = crate::remote::get_setting(db, "default_permission_mode").await.unwrap_or_default();
    Ok(resolve_permission_mode(pick, project.as_deref(), &global))
}

/// The bridge's check, testable without a webview. Not from the bridge: `pick`
/// back untouched, nothing read. From the bridge: the effective mode to launch
/// with, or an audited coded error.
pub async fn gate(
    db: &Db,
    room_id: Option<&str>,
    from_bridge: bool,
    scope: Scope<'_>,
    pick: Option<String>,
    action: &str,
) -> Result<Option<String>, String> {
    if !from_bridge {
        return Ok(pick);
    }
    let run_id = match scope {
        Scope::Run(r) => Some(r),
        Scope::Project(_) => None,
    };
    let mode = effective(db, scope, pick.as_deref()).await?;
    if refused(&mode) {
        audit::audit(db, None, room_id, run_id, action, audit::RESULT_REJECTED, Some(REASON)).await;
        return Err(refusal_error(&mode));
    }
    Ok(Some(mode))
}

/// The room of the remote desktop driving this machine, for the audit row.
pub fn bridge_room(app: &AppHandle) -> Option<String> {
    app.try_state::<crate::remote::RemoteState>()?.ipc.room_id()
}

/// [`gate`] for a command: the origin from the calling webview's label.
pub async fn gate_bridge(
    app: &AppHandle,
    webview: &Webview,
    db: &Db,
    scope: Scope<'_>,
    pick: Option<String>,
    action: &str,
) -> Result<Option<String>, String> {
    let from_bridge = crate::remote::guard::from_remote_bridge(webview);
    let room = if from_bridge { bridge_room(app) } else { None };
    gate(db, room.as_deref(), from_bridge, scope, pick, action).await
}

/// `start_run`'s payload with its mode checked (and pinned) when the bridge calls.
pub async fn start_payload(
    app: &AppHandle,
    webview: &Webview,
    db: &Db,
    mut payload: StartRunPayload,
) -> Result<StartRunPayload, String> {
    let pick = payload.permission_mode_override.take();
    payload.permission_mode_override =
        gate_bridge(app, webview, db, Scope::Run(&payload.run_id), pick, "ipc:start_run").await?;
    Ok(payload)
}

/// `resume_run`'s mode, checked (and pinned) when the bridge calls.
pub async fn resume_mode(
    app: &AppHandle,
    webview: &Webview,
    db: &Db,
    run_id: &str,
    pick: Option<String>,
) -> Result<Option<String>, String> {
    gate_bridge(app, webview, db, Scope::Run(run_id), pick, "ipc:resume_run").await
}

/// Whether the bridge's `set_run_meta` must be refused: it would put a refused
/// mode into the shared selection, which the next launch from either side sends.
pub fn meta_refused(from_bridge: bool, mode: Option<&str>) -> bool {
    from_bridge && mode.is_some_and(refused)
}

/// Audit the bridge's refused `set_run_meta` and give its coded error.
pub async fn refuse_meta(app: &AppHandle, db: &Db, run_id: &str, mode: &str) -> String {
    let room = bridge_room(app);
    audit::audit(db, None, room.as_deref(), Some(run_id), "ipc:set_run_meta", audit::RESULT_REJECTED, Some(REASON)).await;
    refusal_error(mode)
}

/// Which default permission mode a save writes.
#[derive(Clone, Copy)]
pub enum DefaultOf<'a> {
    Global,
    Project(&'a str),
}

/// The stored default `of` (blank or missing = none).
async fn stored_default(db: &Db, of: DefaultOf<'_>) -> Option<String> {
    match of {
        DefaultOf::Global => crate::remote::get_setting(db, "default_permission_mode").await,
        DefaultOf::Project(p) => crate::commands::session_defaults::load(db, p).await.permission_mode,
    }
}

/// A default permission mode the bridge sets (global setting or a project's):
/// refused like a launch, since the next start here would use it. Only a change
/// is refused: a save that keeps the stored mode passes (the project page sends
/// every default when one of the others changes).
pub async fn default_gate(
    db: &Db,
    room_id: Option<&str>,
    from_bridge: bool,
    of: DefaultOf<'_>,
    mode: Option<&str>,
    action: &str,
) -> Result<(), String> {
    let Some(m) = mode.filter(|m| from_bridge && refused(m)) else {
        return Ok(());
    };
    if stored_default(db, of).await.is_some_and(|s| s.trim() == m.trim()) {
        return Ok(());
    }
    audit::audit(db, None, room_id, None, action, audit::RESULT_REJECTED, Some(REASON)).await;
    Err(default_refusal_error(m))
}

/// Whether a settings backup must leave out the default permission mode `mode`
/// (global or a project's): never `bypassPermissions` (a backup from someone
/// else must not widen what runs may do), and from a paired device no refused
/// mode either — it would raise a default the device may not set directly
/// ([`default_gate`]).
pub fn import_refused(from_remote: bool, mode: &str) -> bool {
    mode == "bypassPermissions" || (from_remote && refused(mode))
}

/// [`default_gate`] for a command: the origin from the calling webview's label.
pub async fn default_gate_bridge(
    app: &AppHandle,
    webview: &Webview,
    db: &Db,
    of: DefaultOf<'_>,
    mode: Option<&str>,
    action: &str,
) -> Result<(), String> {
    let from_bridge = crate::remote::guard::from_remote_bridge(webview);
    let room = if from_bridge { bridge_room(app) } else { None };
    default_gate(db, room.as_deref(), from_bridge, of, mode, action).await
}

/// Audit + notice + `ack ok:false` for a refused Controller command.
async fn refuse(ctx: &HandlerCtx, cmd: &CmdPayload, action: &str, run_id: Option<&str>, reason: RejectReason) {
    reject(ctx, action, run_id, reason).await;
    command_ack(ctx, cmd, false, Some(reason.as_str())).await;
}

/// The phone / web Controller's launch: the mode to launch with, or `None`
/// after refusing the command (a lookup failure is refused as malformed, like
/// the launch failing on it today).
pub(super) async fn pin_for_controller(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    action: &str,
    scope: Scope<'_>,
) -> Option<String> {
    let pick = cmd.permission_mode.as_deref().filter(|m| !m.trim().is_empty());
    let run_id = match scope {
        Scope::Run(r) => Some(r),
        Scope::Project(_) => None,
    };
    let reason = match effective(&ctx.db, scope, pick).await {
        Ok(mode) if !refused(&mode) => return Some(mode),
        Ok(_) => RejectReason::PermissionModeNotAllowed,
        Err(e) => {
            tracing::debug!(event = "remote_permission_mode_lookup_failed", error = %e);
            RejectReason::Malformed
        }
    };
    refuse(ctx, cmd, action, run_id, reason).await;
    None
}

/// The Controller's launch in an existing run: `Some(mode)` to launch with,
/// `Some(None)` for a live run (it launches nothing, so nothing is checked),
/// `None` after refusing.
pub(super) async fn launch_mode(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    action: &str,
    run_id: &str,
    is_running: bool,
) -> Option<Option<String>> {
    if is_running {
        return Some(None);
    }
    pin_for_controller(ctx, cmd, action, Scope::Run(run_id)).await.map(Some)
}

/// The Controller's `set_run_meta`: `false` after refusing a refused mode.
pub(super) async fn meta_allowed(ctx: &HandlerCtx, cmd: &CmdPayload, action: &str, run_id: &str) -> bool {
    if !meta_refused(true, cmd.permission_mode.as_deref()) {
        return true;
    }
    refuse(ctx, cmd, action, Some(run_id), RejectReason::PermissionModeNotAllowed).await;
    false
}

#[cfg(test)]
#[path = "permission_ceiling_tests.rs"]
mod tests;
