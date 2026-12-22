use super::*;

#[tauri::command]
pub async fn cancel_run(
    registry: State<'_, RunRegistry>,
    db: State<'_, Db>,
    run_id: String,
) -> Result<(), String> {
    cancel_run_inner(registry.inner(), db.inner(), &run_id, true).await
}

/// Remove a run from the registry and kill its sidecar; false when it was not
/// live here. Writes nothing: the drain sees the missing entry as a cancel.
pub(crate) async fn stop_local_sidecar(registry: &RunRegistry, run_id: &str, generation: u64) -> bool {
    let handle = crate::runs::queued_lost::remove(&mut *registry.lock().await, run_id, generation);
    let Some(mut handles) = handle else { return false };
    // Kill the whole process group (node sidecar + claude/codex CLI), then
    // reap the node handle. Group kill prevents an orphaned CLI lingering.
    // The stored group id, not `child.id()`: once the drain has reaped the
    // sidecar, `id()` is None while its CLI/MCP descendants may live on.
    if let Some(pgid) = handles.pgid {
        kill_process_group(pgid);
    }
    let _ = handles.child.kill().await;
    true
}

const INTERRUPT_LINE: &str = "{\"type\":\"interrupt\"}\n";

#[derive(Debug, PartialEq)]
pub(crate) enum StopOutcome {
    /// Not live in this process.
    NotLive,
    /// It ended without being killed (the turn was interrupted, or another
    /// Stop finished it).
    Ended,
    Killed,
}

pub(crate) enum StopStart {
    Done(StopOutcome),
    /// The engine was asked to interrupt its turn: wait with [`finish_stop`].
    Waiting(StopWait),
}

/// Stop a live run the way the engine can record (AC-13): ask it to interrupt
/// its turn, so the transcript gets the turn's end instead of a dangling tool
/// call, and kill the sidecar only when that does not finish within `grace`.
pub(crate) async fn graceful_stop(registry: &RunRegistry, run_id: &str, grace: std::time::Duration) -> StopOutcome {
    match begin_stop(registry, run_id).await {
        StopStart::Done(outcome) => outcome,
        StopStart::Waiting(wait) => finish_stop(registry, run_id, wait, grace).await,
    }
}

/// First half of [`graceful_stop`], which never waits. Kills at once when
/// there is no turn to interrupt, no input left to ask on, or a Stop is
/// already waiting (pressing Stop again means "now").
pub(crate) async fn begin_stop(registry: &RunRegistry, run_id: &str) -> StopStart {
    let mut reg = registry.lock().await;
    let Some(handles) = reg.get_mut(run_id) else {
        // A launch between its claim and its registry insert would otherwise
        // start the run this Stop just cancelled; it checks the flag under
        // this same lock (`launch_cancel::register`).
        crate::runs::claim::cancel_launch(&reg, run_id);
        return StopStart::Done(StopOutcome::NotLive);
    };
    let generation = handles.generation;
    let asked = !handles.turn_gate.stopping
        && handles.turn_gate.busy
        && handles.stdin.as_ref().is_some_and(|input| input.queue(INTERRUPT_LINE.to_string()).is_ok());
    if !asked {
        drop(reg);
        stop_local_sidecar(registry, run_id, generation).await;
        return StopStart::Done(StopOutcome::Killed);
    }
    let (ack, waiting) = tokio::sync::oneshot::channel();
    handles.turn_gate.stopping = true;
    handles.turn_gate.stop_ack = Some(ack);
    StopStart::Waiting(StopWait { ack: waiting, generation })
}

/// Second half of [`graceful_stop`]: wait for the turn's `result` (the drain
/// then closes the session's input), then for the sidecar to exit, each up to
/// `grace`; kill it when either does not come.
pub(crate) async fn finish_stop(
    registry: &RunRegistry,
    run_id: &str,
    wait: StopWait,
    grace: std::time::Duration,
) -> StopOutcome {
    match tokio::time::timeout(grace, wait.ack).await {
        Ok(Ok(())) => {
            let deadline = tokio::time::Instant::now() + grace;
            while tokio::time::Instant::now() < deadline {
                if registry.lock().await.own(run_id, wait.generation).is_none() {
                    return StopOutcome::Ended;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        // The waiting entry is gone: the run ended, or another Stop killed it.
        Ok(Err(_)) => return StopOutcome::Ended,
        Err(_) => {}
    }
    if stop_local_sidecar(registry, run_id, wait.generation).await {
        StopOutcome::Killed
    } else {
        StopOutcome::Ended
    }
}

/// [`cancel_run`] over concrete refs, for Remote Control (FR-009). Returns once
/// the run is no longer live (up to twice [`STOP_GRACE`]).
/// `stamp_activity`: counts as user activity (floats the run in History); false
/// when the Conductor cancels its own worker.
pub(crate) async fn cancel_run_inner(
    registry: &RunRegistry,
    db: &sqlx::SqlitePool,
    run_id: &str,
    stamp_activity: bool,
) -> Result<(), String> {
    let since = chrono::Utc::now().to_rfc3339();
    crate::runs::turn_cut::on_cancel(registry, run_id, stamp_activity).await;
    graceful_stop(registry, run_id, STOP_GRACE).await;
    crate::runs::cancel_row::mark_cancelled(db, run_id, stamp_activity, &since).await
}

/// [`cancel_run_inner`] for a caller that must not wait for the engine (a run's
/// own drain, Remote Control); the wait runs in its own task.
pub(crate) async fn cancel_run_detached(
    registry: &RunRegistry,
    db: &sqlx::SqlitePool,
    run_id: &str,
    stamp_activity: bool,
) -> Result<(), String> {
    let since = chrono::Utc::now().to_rfc3339();
    crate::runs::turn_cut::on_cancel(registry, run_id, stamp_activity).await;
    let StopStart::Waiting(wait) = begin_stop(registry, run_id).await else {
        return crate::runs::cancel_row::mark_cancelled(db, run_id, stamp_activity, &since).await;
    };
    let (registry, db, run_id) = (registry.clone(), db.clone(), run_id.to_string());
    tokio::spawn(async move {
        finish_stop(&registry, &run_id, wait, STOP_GRACE).await;
        if let Err(e) = crate::runs::cancel_row::mark_cancelled(&db, &run_id, stamp_activity, &since).await {
            tracing::warn!(event = "run_cancel_failed", run_id = %run_id, error = %e);
        }
    });
    Ok(())
}
