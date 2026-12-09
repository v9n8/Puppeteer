//! The drain's side of a `result` held open for a steer's turn
//! (`runs::steer_turns`): its timer `steer_hold` ran out.

use super::*;

/// Settles the hold: a running turn is left to its own `result`, a waiting
/// Stop is told. With no turn, a follow-up sent during the hold starts now;
/// with none, the gate is freed and the session closes as the held `result`
/// would have. That `result` closed with no background task left, and none
/// starts without a turn, so nothing else can keep the session open here.
/// Nothing for the webview: the session was not taking input before (busy)
/// and is not after (busy again, or closing).
pub(super) async fn on_expired(
    steer_hold: &mut Option<tokio::time::Instant>,
    db_pool: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    turn_active: bool,
    queued_starts: &mut queued_turn::QueuedStarts,
) {
    *steer_hold = None;
    let idle = crate::runs::steer_turns::release(registry, run_id, generation, turn_active).await
        == crate::runs::steer_turns::Release::Idle;
    if idle && !queued_starts.start_queued_turn(db_pool, registry, run_id, generation).await {
        if let Some(handles) = registry.lock().await.own_mut(run_id, generation) {
            handles.stdin.take();
        }
    }
}
