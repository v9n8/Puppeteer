//! A controller's engine / model pick is checked before it is published or
//! launched (`commands::runs::session_selection`), so a refusal changes nothing:
//! no run_meta broadcast, no account snapshot, no start.

use super::*;

/// True when the pick may go on. Otherwise the controller is told why, and a
/// session created for this very command is removed again.
pub(super) async fn allowed(
    ctx: &HandlerCtx,
    cmd: &CmdPayload,
    action: &str,
    run_id: &str,
    engine: Option<&str>,
    model: Option<&str>,
    created: bool,
) -> bool {
    let Err(message) = crate::commands::runs::session_selection::check_patch(&ctx.db, run_id, engine, model).await else {
        return true;
    };
    if created {
        ctx.subscriptions.lock().await.remove(run_id);
        let _ = sqlx::query("DELETE FROM runs WHERE id = ? AND status = 'fetched'").bind(run_id).execute(&ctx.db).await;
    }
    audit::audit(&ctx.db, None, Some(&ctx.room_id), Some(run_id), action, audit::RESULT_REJECTED, Some("session_selection")).await;
    notice(ctx, Some(run_id.to_string()), &message).await;
    command_ack(ctx, cmd, false, Some("session_selection")).await;
    false
}
