//! Steers no one waits for any more (RUN-4, RV-08 residual).
//!
//! A steer whose verdict does not come within `steer_outcome`'s backstop reads
//! as `Refused`: the window holds the message for the user. If the engine takes
//! it later anyway, it runs, and sending the held copy again would deliver it
//! twice. So a steer whose waiter is still registered when the backstop runs
//! out is remembered here by id ([`gave_up`]); a late `_puppeteer_steered` for
//! it is reported once — a run-log line ([`DELIVERED_LATE`]) and a
//! `run:steer_late:{run_id}` event ([`emit_late`]) that has the window withdraw
//! the held copy. A late refusal changes nothing: the held copy is right.
//!
//! The unattended wrap-up steer (`unattended::send_wrap_up`) has no sender to
//! answer; it is kept here as in flight until its verdict, so the at-`result`
//! guard (`steer_turns::hold_at_result`) sees it. A timed-out steer is not in
//! flight: it never holds a `result`.
//!
//! Lives in the run's `TurnGate`, so it dies with the run's handles; a report
//! from another generation finds nothing.

use std::collections::HashSet;

use tauri::Emitter;

use crate::runs::generation::RegistryGen;
use crate::runs::{RunRegistry, TurnGate};

/// The run-log line of a timed-out steer the engine took after all. Written
/// before any window acts, so it claims only what is true in every case: a
/// copy returned to the composer is left alone.
pub const DELIVERED_LATE: &str =
    "A steer that got no answer in time was delivered late: the agent took it after all. A copy held in the Queue was withdrawn; if your composer still holds it, don't send it again.";

#[derive(Default, Debug)]
pub struct SteerUnwaited {
    /// Steers whose backstop ran out with no verdict.
    timed_out: HashSet<String>,
    /// Wrap-up steers written, verdict not read yet.
    wrap_up: HashSet<String>,
}

impl SteerUnwaited {
    /// The wrap-up steer `id` was handed to the session.
    pub fn wrap_up_sent(&mut self, id: String) {
        self.wrap_up.insert(id);
    }

    /// A wrap-up steer is written and its verdict not read yet.
    pub fn wrap_up_in_flight(&self) -> bool {
        !self.wrap_up.is_empty()
    }
}

/// The backstop of steer `id` ran out. Under the registry lock: its waiter, if
/// still there (no verdict raced in), is dropped and the id remembered.
pub async fn gave_up(registry: &RunRegistry, run_id: &str, generation: u64, id: &str) {
    let mut reg = registry.lock().await;
    let Some(handle) = reg.own_mut(run_id, generation) else { return };
    let gate = &mut handle.turn_gate;
    if gate.steer_waiters.remove(id).is_some() {
        gate.steer_unwaited.timed_out.insert(id.to_string());
    }
}

/// A verdict on steer `id`, which has no waiter. Settles it at most once;
/// Some(id) when it is a timed-out steer the engine took.
pub fn settle(gate: &mut TurnGate, id: &str, taken: bool) -> Option<String> {
    let unwaited = &mut gate.steer_unwaited;
    unwaited.wrap_up.remove(id);
    (unwaited.timed_out.remove(id) && taken).then(|| id.to_string())
}

/// Tells the windows that `run_id`'s steer `steer_id` was delivered late.
pub fn emit_late(app: &tauri::AppHandle, run_id: &str, steer_id: &str) {
    let _ = app.emit(
        &format!("run:steer_late:{run_id}"),
        serde_json::json!({ "run_id": run_id, "steer_id": steer_id }),
    );
}

#[cfg(test)]
#[path = "steer_unwaited_tests.rs"]
mod tests;
