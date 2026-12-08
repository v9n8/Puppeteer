//! The engine's verdict on one steer, for the window that sent it.
//!
//! A steer can reach the sidecar just as the turn ends, and Codex then refuses
//! it with only a warning in the log: the message the user typed would be gone.
//! So `steer_run` names each steer with an id, waits here for the sidecar's
//! answer on that id (`_puppeteer_steered` or `_puppeteer_steer_refused`) and
//! returns it, and the sender gets a refused message back. The waiter lives in
//! the run's `TurnGate`, so it goes away with the run's handles.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{oneshot, Mutex};

use crate::runs::generation::RegistryGen;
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
    }
}

/// The verdict on a steer. No answer — the run's handles were dropped (session
/// ended, killed) or the backstop ran out — reads as `Refused`: the message
/// then goes back to the user, held, and nothing is sent on their behalf.
/// Assuming `Taken` could lose it silently.
pub async fn wait(rx: oneshot::Receiver<SteerVerdict>) -> SteerVerdict {
    wait_for(rx, STEER_VERDICT_WAIT).await
}

async fn wait_for(rx: oneshot::Receiver<SteerVerdict>, limit: Duration) -> SteerVerdict {
    match tokio::time::timeout(limit, rx).await {
        Ok(Ok(verdict)) => verdict,
        _ => SteerVerdict::Refused,
    }
}

/// A sidecar's verdict line, from the drain of run generation `generation`. A
/// taken steer is logged now, not when sent, so a refused one never reads as
/// delivered. Its waiter, if any, is told; a report with no id (the unattended
/// wrap-up steer) or no waiter settles nothing.
pub async fn on_report(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    log_buf: &Arc<Mutex<LogBuf>>,
    taken: bool,
    report: &Value,
) {
    if taken {
        log_buf.lock().await.push_str(&crate::commands::runs::steered_log_line(report));
    }
    let Some(id) = report.get("id").and_then(|i| i.as_str()) else { return };
    let waiter = registry
        .lock()
        .await
        .own_mut(run_id, generation)
        .and_then(|h| h.turn_gate.steer_waiters.remove(id));
    if let Some(tx) = waiter {
        let _ = tx.send(if taken { SteerVerdict::Taken } else { SteerVerdict::Refused });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_answer_in_time_reads_as_refused() {
        let (_tx, rx) = oneshot::channel();
        assert_eq!(wait_for(rx, Duration::from_millis(10)).await, SteerVerdict::Refused);
    }

    #[tokio::test]
    async fn a_dropped_waiter_reads_as_refused() {
        let mut gate = TurnGate::default();
        let rx = expect(&mut gate, "s1");
        drop(gate);
        assert_eq!(wait(rx).await, SteerVerdict::Refused);
    }

    #[tokio::test]
    async fn an_answer_is_passed_on() {
        let mut gate = TurnGate::default();
        let rx = expect(&mut gate, "s1");
        let _ = gate.steer_waiters.remove("s1").unwrap().send(SteerVerdict::Taken);
        assert_eq!(wait(rx).await, SteerVerdict::Taken);
    }
}
