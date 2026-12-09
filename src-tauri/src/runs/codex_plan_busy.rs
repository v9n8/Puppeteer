//! RV-09: an approved Codex plan counts as a running turn from the Approve.
//!
//! The sidecar starts the implementing turn by itself, and the drain marks the
//! gate busy only at that turn's first event. A message sent in between found
//! the gate idle and went out as a new prompt: the implementing turn's `result`
//! then closed the session's input, and the message ran with every approval
//! declined. So the answer path marks the gate the way a send does
//! ([`approved`]) and tells the webview at once; the message then waits in
//! `TurnGate::queued` for the implementing turn to end.
//!
//! The sidecar may withdraw the review instead (AU-54: it read a message, a
//! steer or a Stop before the Approve), and then no implementing turn comes.
//! Whichever of the two the host handles first, the Approve leaves no busy of
//! its own behind ([`withdrawn`]).

use std::time::Instant;

use tauri::Emitter;

use crate::runs::generation::RegistryGen;
use crate::runs::queued_turn::QueuedStarts;
use crate::runs::{bg_tasks, RunHandles, RunRegistry};

/// The Approve's hold on its run's gate (`TurnGate::plan_busy`). Dies with the
/// spawn's handles, so nothing of an older spawn is ever read.
#[derive(Default, Debug)]
pub struct PlanBusy {
    /// The plan review whose Approve set the gate busy.
    own: Option<String>,
    /// A review the sidecar withdrew after an answer claimed it, for an
    /// [`approved`] still to run.
    withdrawn: Option<String>,
    /// A snapshot went to the webview outside the drain, so the drain's memo
    /// of the last one it sent is stale (`bg_tasks::publish`).
    emitted: bool,
}

impl PlanBusy {
    /// Whether a snapshot went out outside the drain since the last call.
    pub fn take_emitted(&mut self) -> bool {
        std::mem::take(&mut self.emitted)
    }
}

/// Approve was delivered for plan review `request_id` of spawn `generation`:
/// the implementing turn is the run's turn from now, so mark the gate and tell
/// the webview (the drain does both only at that turn's first event).
pub async fn approved(registry: &RunRegistry, run_id: &str, generation: u64, request_id: &str) {
    let mut reg = registry.lock().await;
    let Some(h) = reg.own_mut(run_id, generation) else {
        return;
    };
    if !mark(h, request_id) {
        return;
    }
    let snap = bg_tasks::snapshot(run_id, h);
    // Under the lock: a drain publish of a later change (a withdraw that frees
    // the gate) is read after this mark, so it reaches the webview after it.
    if let Some(app) = crate::runs::codex_plan_approve::app() {
        let _ = app.emit(&format!("run:bg_tasks:{run_id}"), &snap);
    }
}

/// Marks an idle gate busy for the Approve of `request_id`. A gate already
/// busy (a message, or the implementing turn's first event came first) keeps
/// that turn's busy and timing; a Stop or a closed input waits for no turn.
fn mark(h: &mut RunHandles, request_id: &str) -> bool {
    let input_open = h.stdin.is_some();
    let gate = &mut h.turn_gate;
    let withdrawn = gate.plan_busy.withdrawn.take().as_deref() == Some(request_id);
    if withdrawn || gate.busy || gate.stopping || !input_open {
        return false;
    }
    gate.busy = true;
    gate.prompt_at = Some(Instant::now());
    gate.plan_busy.own = Some(request_id.to_string());
    gate.plan_busy.emitted = true;
    true
}

/// The drain read the withdraw of `request_id`, which an answer had claimed.
/// When its Approve holds the gate and no turn marked it since
/// (`gate_marked`), the busy is settled as a refused prompt's: what is queued
/// starts, else the gate is free; the session stays open (the user acted).
/// True when the gate changed and the drain must publish it.
pub(crate) async fn withdrawn(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    request_id: &str,
    gate_marked: bool,
    queued_starts: &mut QueuedStarts,
) -> bool {
    let owned = {
        let mut reg = registry.lock().await;
        let Some(h) = reg.own_mut(run_id, generation) else {
            return false;
        };
        let plan_busy = &mut h.turn_gate.plan_busy;
        if plan_busy.own.as_deref() == Some(request_id) {
            plan_busy.own = None;
            true
        } else {
            // Its Approve may still be on its way: it marks nothing then.
            plan_busy.withdrawn = Some(request_id.to_string());
            false
        }
    };
    if !owned || gate_marked {
        return false;
    }
    if !queued_starts.start_queued_turn(db, registry, run_id, generation).await {
        // Nothing started: no turn is timed from the Approve any more.
        if let Some(h) = registry.lock().await.own_mut(run_id, generation) {
            if !h.turn_gate.busy {
                h.turn_gate.prompt_at = None;
            }
        }
    }
    true
}

#[cfg(test)]
#[path = "codex_plan_busy_tests.rs"]
mod tests;
