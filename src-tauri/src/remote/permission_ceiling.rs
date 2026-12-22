//! The permission modes a paired device may not launch a run in.
//!
//! A run that skips every prompt (`bypassPermissions`, `dontAsk`) could read the
//! on-disk credentials of this machine, so a run started or resumed from a
//! phone / web Controller is refused in those modes — with a coded error and an
//! audit row, never clamped silently. The check runs on the mode the launch would really get
//! (pick, else the project's default, else the global one — unknown picks fall
//! through like the launch does), and the checked mode is then passed to the
//! launch, so nothing can resolve differently in between. The person at this
//! machine can still use every mode.

use crate::commands::runs::resolve_permission_mode;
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

/// The check of a launch a paired device asked for outside the Controller's
/// own commands (the Conductor's turn from the phone, `conductor::relay_origin`):
/// the effective mode to launch with, or an audited coded error.
pub async fn gate(db: &Db, scope: Scope<'_>, pick: Option<String>, action: &str) -> Result<String, String> {
    let run_id = match scope {
        Scope::Run(r) => Some(r),
        Scope::Project(_) => None,
    };
    let mode = effective(db, scope, pick.as_deref()).await?;
    if refused(&mode) {
        audit::audit(db, None, None, run_id, action, audit::RESULT_REJECTED, Some(REASON)).await;
        return Err(refusal_error(&mode));
    }
    Ok(mode)
}

/// Whether a settings backup must leave out the default permission mode `mode`
/// (global or a project's): never `bypassPermissions`, since a backup from
/// someone else must not widen what runs may do.
pub fn import_refused(mode: &str) -> bool {
    mode == "bypassPermissions"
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
    if !cmd.permission_mode.as_deref().is_some_and(refused) {
        return true;
    }
    refuse(ctx, cmd, action, Some(run_id), RejectReason::PermissionModeNotAllowed).await;
    false
}

#[cfg(test)]
#[path = "permission_ceiling_tests.rs"]
mod tests;
