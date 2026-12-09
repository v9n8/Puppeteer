//! Claude steers taken but not yet run (RV-08).
//!
//! The sidecar reports `_puppeteer_steered` as soon as it pushes a steer into
//! the CLI's input with priority `next`. When the turn reaches its `result`
//! before the CLI folds the steer in, the CLI runs it as a turn of its own —
//! and if that `result` closed the session's input, the turn runs with a dead
//! permission channel ("session can no longer receive answers"). So a
//! `result` that would close the session is held open while a steer may still
//! be coming as a turn.
//!
//! The CLI tells us nothing we can trust when it consumes a steer, so a taken
//! steer is spent at the closing `result` it holds open, one per held result.
//! The hold ends at the next turn's first main-thread activity (its
//! `system/init` comes at once) or after [`STEER_TURN_GRACE`]; a steer that
//! was folded into the running turn then just closes the session that much
//! later. Errors go the safe way: a wrong guess costs one grace of extra busy,
//! never a dead permission channel.
//!
//! A steer written while the `result` already sits in the sidecar's output is
//! reported after it: its waiter (`steer_outcome`, registered before the
//! write) counts as pending at the `result` too, and so does an unattended
//! wrap-up steer until its verdict (`steer_unwaited`). A steer whose backstop
//! ran out does not: only its late report counts (`on_taken`).
//!
//! Claude only: Codex refuses a steer on an ended turn (`turn/steer`).

use std::time::Duration;

use crate::runs::generation::RegistryGen;
use crate::runs::RunRegistry;

/// How long a held `result` waits for the steer's turn to show itself before
/// it is taken as folded in and the session closes as it would have.
pub const STEER_TURN_GRACE: Duration = Duration::from_secs(5);

/// Steers taken and not yet spent, and whether a `result` is held open for
/// one. Lives in the run's `TurnGate`, so it dies with the run's handles.
#[derive(Default, Debug)]
pub struct SteerTurns {
    /// Steers reported taken and not yet spent at a held `result`.
    taken: u32,
    held: bool,
}

impl SteerTurns {
    /// A `result` is held open for a steer's turn.
    pub fn is_held(&self) -> bool {
        self.held
    }

    fn take(&mut self) {
        self.taken = self.taken.saturating_add(1);
    }

    /// Holds the closing `result` when a steer is pending or one is in flight
    /// (written, verdict not read yet), spending one.
    fn hold(&mut self, in_flight: bool) -> bool {
        self.held = self.taken > 0 || in_flight;
        self.taken = self.taken.saturating_sub(1);
        self.held
    }

    /// Ends the hold and drops what is left. True when one was open.
    fn release(&mut self) -> bool {
        std::mem::take(self).held
    }
}

/// How a hold ended when its timer ran out.
#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    /// No hold was open (a later `result` already settled it).
    NotHeld,
    /// The steer's turn is running: its own `result` decides.
    TurnRunning,
    /// A Stop waits: it was told, and the session's input is closed.
    Stopped,
    /// No turn came: the steer was folded in. The caller starts a follow-up
    /// queued meanwhile, or frees the gate and closes as the `result` would have.
    Idle,
}

/// `_puppeteer_steered` of a Claude run, from the drain of `generation`:
/// counts it. True when a `result` is held open (the caller re-arms its timer).
pub(crate) async fn on_taken(registry: &RunRegistry, run_id: &str, generation: u64) -> bool {
    let mut reg = registry.lock().await;
    let Some(handles) = reg.own_mut(run_id, generation) else {
        return false;
    };
    let steers = &mut handles.turn_gate.steer_turns;
    steers.take();
    steers.is_held()
}

/// A Claude turn-ending `result` that would close the session when `closing`.
/// A waiting Stop wins: the count is dropped, nothing is held. A `result`
/// that keeps the session open anyway ends an open hold (a turn ran) and
/// keeps the count for a later closing one. Otherwise, with a steer pending
/// or in flight, one is spent and the session is held: the gate stays busy.
pub(crate) async fn hold_at_result(registry: &RunRegistry, run_id: &str, generation: u64, closing: bool) -> bool {
    let mut reg = registry.lock().await;
    let Some(handles) = reg.own_mut(run_id, generation) else {
        return false;
    };
    let gate = &mut handles.turn_gate;
    if gate.stopping {
        gate.steer_turns.release();
        return false;
    }
    if !closing {
        gate.steer_turns.held = false;
        return false;
    }
    let in_flight = !gate.steer_waiters.is_empty() || gate.steer_unwaited.wrap_up_in_flight();
    let held = gate.steer_turns.hold(in_flight);
    if held {
        gate.busy = true;
    }
    held
}

/// The hold timer ran out; `turn_active` is whether a main-thread turn has
/// streamed since the held `result`. Never snapshots and never closes for a
/// running turn; the gate is left busy for the caller on `Idle`.
pub(crate) async fn release(registry: &RunRegistry, run_id: &str, generation: u64, turn_active: bool) -> Release {
    let mut reg = registry.lock().await;
    let Some(handles) = reg.own_mut(run_id, generation).filter(|h| h.turn_gate.steer_turns.held) else {
        return Release::NotHeld;
    };
    let gate = &mut handles.turn_gate;
    if turn_active {
        gate.steer_turns.held = false;
        return Release::TurnRunning;
    }
    gate.steer_turns.release();
    if gate.stop_turn_ended() {
        handles.stdin.take();
        return Release::Stopped;
    }
    Release::Idle
}

#[cfg(test)]
#[path = "steer_turns_tests.rs"]
mod tests;
