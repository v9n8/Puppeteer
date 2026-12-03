//! A prompt that never became a turn (`_puppeteer_turn_failed`: Codex refused
//! `turn/start`, or the request timed out). No `result` follows, so the drain
//! settles the turn here, as it would at a failed turn's `result`: a Stop
//! waiting for it ends the session, else the next follow-up queued starts.
//!
//! With nothing queued the session ends too (CO-37). A Codex session stays
//! up until the broker closes its input (`PUPPETEER_CODEX_KEEP_OPEN`), and
//! only a `result` closed it: after a refused prompt the run stayed `running`
//! with no turn, and a conductor's worker never reached its conductor, whose
//! slot it kept. It exits `failed` now (the sidecar sent `_puppeteer_error`
//! first), like a turn that failed; a follow-up resumes it.

use std::future::Future;

use crate::runs::generation::RegistryGen;
use crate::runs::RunRegistry;

/// Settles `run_id`'s refused prompt. `start_next` starts the follow-up
/// queued behind it, if any (true when one started); it does not run when a
/// Stop was waiting. Returns whether that Stop was. Only the entry of the
/// drain's own `generation` is touched.
pub async fn settle(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    live_bg_tasks: usize,
    start_next: impl Future<Output = bool>,
) -> bool {
    let stopping = registry.lock().await.own_mut(run_id, generation).is_some_and(|h| {
        let stopping = h.turn_gate.stop_turn_ended();
        if stopping {
            h.stdin.take();
        }
        stopping
    });
    if stopping {
        return true;
    }
    // Background tasks still running keep the session up, as after a `result`.
    if !start_next.await && live_bg_tasks == 0 {
        if let Some(h) = registry.lock().await.own_mut(run_id, generation) {
            h.stdin.take();
        }
    }
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::runs::bg_tasks::stop_tests::insert_live;
    use crate::runs::TurnGate;

    async fn input_open(registry: &RunRegistry, run_id: &str) -> bool {
        registry.lock().await.get(run_id).is_some_and(|h| h.stdin.is_some())
    }

    /// The refused prompt was the last one: the session ends, so the run
    /// exits (a worker's conductor hears of it then) instead of staying up
    /// with no turn.
    #[tokio::test]
    async fn a_refused_prompt_with_nothing_queued_ends_the_session() {
        let registry = crate::runs::new_registry();
        let _live = insert_live(&registry, "tr-last", TurnGate::default()).await;
        assert!(!settle(&registry, "tr-last", 0, 0, async { false }).await);
        assert!(!input_open(&registry, "tr-last").await);
    }

    /// A follow-up queued behind it started: that turn runs, the session stays.
    /// Background tasks still running keep it up as well.
    #[tokio::test]
    async fn a_queued_follow_up_or_a_live_task_keeps_the_session() {
        let registry = crate::runs::new_registry();
        let _next = insert_live(&registry, "tr-next", TurnGate::default()).await;
        assert!(!settle(&registry, "tr-next", 0, 0, async { true }).await);
        assert!(input_open(&registry, "tr-next").await);
        let _task = insert_live(&registry, "tr-task", TurnGate::default()).await;
        settle(&registry, "tr-task", 0, 1, async { false }).await;
        assert!(input_open(&registry, "tr-task").await);
    }

    /// A Stop waiting for that turn ends the session and starts nothing queued.
    #[tokio::test]
    async fn a_stop_waiting_ends_the_session_and_starts_nothing() {
        let registry = crate::runs::new_registry();
        let _live = insert_live(&registry, "tr-stop", TurnGate { stopping: true, ..Default::default() }).await;
        let started = std::sync::atomic::AtomicBool::new(false);
        let next = async {
            started.store(true, std::sync::atomic::Ordering::SeqCst);
            true
        };
        assert!(settle(&registry, "tr-stop", 0, 0, next).await);
        assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!input_open(&registry, "tr-stop").await);
    }

    /// An older drain's refused prompt leaves the next session alone: its
    /// input stays open and its waiting Stop is not told.
    #[tokio::test]
    async fn another_generation_is_left_alone() {
        let registry = crate::runs::new_registry();
        let (ack, mut acked) = tokio::sync::oneshot::channel();
        let gate = TurnGate { busy: true, stopping: true, stop_ack: Some(ack), ..Default::default() };
        let _live = insert_live(&registry, "tr-gen", gate).await;
        registry.lock().await.get_mut("tr-gen").unwrap().generation = 41;
        assert!(!settle(&registry, "tr-gen", 40, 0, async { false }).await);
        assert!(input_open(&registry, "tr-gen").await);
        let reg = registry.lock().await;
        let gate = &reg.get("tr-gen").unwrap().turn_gate;
        assert!(gate.busy && gate.stopping && gate.stop_ack.is_some());
        assert!(acked.try_recv().is_err(), "its Stop is still waiting");
    }
}
