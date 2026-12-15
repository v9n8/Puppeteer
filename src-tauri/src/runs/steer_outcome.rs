//! The engine's verdict on one steer, for the window that sent it.
//!
//! A steer can reach the sidecar just as the turn ends, and Codex then refuses
//! it with only a warning in the log: the message the user typed would be gone.
//! So `steer_run` names each steer with an id, waits here for the sidecar's
//! answer on that id (`_puppeteer_steered` or `_puppeteer_steer_refused`) and
//! returns it, and the sender gets a refused message back. The waiter lives in
//! the run's `TurnGate`, so it goes away with the run's handles. A steer whose
//! answer comes after the backstop gave up is reported late (`steer_unwaited`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{oneshot, Mutex};

use crate::runs::generation::RegistryGen;
use crate::runs::steer_quotes::{self, Logged};
use crate::runs::{LogBuf, RunRegistry, TurnGate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteerVerdict {
    Taken,
    Refused,
}

/// Steers waiting for their verdict, by id.
pub type SteerWaiters = HashMap<String, oneshot::Sender<SteerVerdict>>;

/// Backstop past the sidecars' own bounds: Claude answers on reading the line,
/// Codex after one `turn/steer` round trip, whose RPC timeouts fire first.
pub const STEER_VERDICT_WAIT: Duration = Duration::from_secs(75);

/// Registers a waiter for steer `id`. Done before the line is written, so a
/// quick answer cannot arrive with no one to take it.
pub fn expect(gate: &mut TurnGate, id: &str) -> oneshot::Receiver<SteerVerdict> {
    let (tx, rx) = oneshot::channel();
    gate.steer_waiters.insert(id.to_string(), tx);
    rx
}

/// Drops the waiter of a steer that will get no answer (never written, or no
/// longer waited for).
pub async fn forget(registry: &RunRegistry, run_id: &str, id: &str) {
    if let Some(handle) = registry.lock().await.get_mut(run_id) {
        handle.turn_gate.steer_waiters.remove(id);
        crate::runs::steer_quotes::forget(&mut handle.turn_gate, id);
    }
}

/// The verdict on steer `id` of run generation `generation`. No answer — the
/// run's handles were dropped (session ended, killed) or the backstop ran out
/// — reads as `Refused`: the message then goes back to the user, held, and
/// nothing is sent on their behalf. Assuming `Taken` could lose it silently.
/// A backstop that ran out hands the steer to `steer_unwaited`, so a late
/// answer is still told; one that raced in meanwhile is returned instead.
pub async fn wait(registry: &RunRegistry, run_id: &str, generation: u64, id: &str, rx: oneshot::Receiver<SteerVerdict>) -> SteerVerdict {
    wait_within(registry, run_id, generation, id, rx, STEER_VERDICT_WAIT).await
}

/// [`wait`] with a backstop of `limit`.
pub(crate) async fn wait_within(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    id: &str,
    mut rx: oneshot::Receiver<SteerVerdict>,
    limit: Duration,
) -> SteerVerdict {
    if let Some(verdict) = wait_for(&mut rx, limit).await {
        return verdict;
    }
    crate::runs::steer_unwaited::gave_up(registry, run_id, generation, id).await;
    rx.try_recv().unwrap_or(SteerVerdict::Refused)
}

/// The verdict within `limit` (a dropped waiter reads as `Refused`), else None.
async fn wait_for(rx: &mut oneshot::Receiver<SteerVerdict>, limit: Duration) -> Option<SteerVerdict> {
    match tokio::time::timeout(limit, rx).await {
        Ok(Ok(verdict)) => Some(verdict),
        Ok(Err(_)) => Some(SteerVerdict::Refused),
        Err(_) => None,
    }
}

/// A sidecar's verdict line, from the drain of run generation `generation`. A
/// taken steer is logged now, not when sent, so a refused one never reads as
/// delivered; its quotes are saved first and named on the record
/// (`steer_quotes`), and a repeated report for its id logs nothing. Its
/// waiter, if any, is told; else the steer no one waits for is settled
/// (`steer_unwaited`). Returns the id of a timed-out steer the engine took
/// after all, for the drain to report as delivered late.
pub async fn on_report(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    log_buf: &Arc<Mutex<LogBuf>>,
    taken: bool,
    report: &Value,
) -> Option<String> {
    let id = report.get("id").and_then(|i| i.as_str());
    let named = if taken {
        match steer_quotes::log_taken(registry, run_id, generation, log_buf, id, report).await {
            Logged::Repeat => return None,
            Logged::Line(set) => set,
        }
    } else {
        None
    };
    let id = id?;
    let mut reg = registry.lock().await;
    let gate = &mut reg.own_mut(run_id, generation)?.turn_gate;
    if taken {
        steer_quotes::note_named(gate, id, named);
    } else {
        steer_quotes::forget(gate, id);
    }
    match gate.steer_waiters.remove(id) {
        Some(tx) => {
            let _ = tx.send(if taken { SteerVerdict::Taken } else { SteerVerdict::Refused });
            None
        }
        None => crate::runs::steer_unwaited::settle(gate, id, taken),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_answer_in_time_reads_as_refused() {
        let (_tx, mut rx) = oneshot::channel();
        assert_eq!(wait_for(&mut rx, Duration::from_millis(10)).await, None, "the backstop ran out");
        assert!(rx.try_recv().is_err(), "nothing raced in: `wait` reads it as `Refused`");
    }

    #[tokio::test]
    async fn a_dropped_waiter_reads_as_refused() {
        let mut gate = TurnGate::default();
        let rx = expect(&mut gate, "s1");
        drop(gate);
        assert_eq!(wait(&crate::runs::new_registry(), "so-none", 0, "s1", rx).await, SteerVerdict::Refused);
    }

    #[tokio::test]
    async fn an_answer_is_passed_on() {
        let mut gate = TurnGate::default();
        let rx = expect(&mut gate, "s1");
        let _ = gate.steer_waiters.remove("s1").unwrap().send(SteerVerdict::Taken);
        assert_eq!(wait(&crate::runs::new_registry(), "so-none", 0, "s1", rx).await, SteerVerdict::Taken);
    }
}
