//! Follow-ups still queued for a turn (`TurnGate::queued`) when a Stop kills
//! the sidecar. The kill takes the run's registry entry, and its queue with
//! it, before the drain gets to count what never ran, so the "never reached
//! the agent" notice went missing after a second Stop (or a Stop whose turn
//! did not end in time). The count is parked here until that drain reads it.
//!
//! Keyed by the sidecar generation too (`generation`): a count parked for one
//! process is told by that process' drain only, and the next process
//! starting cannot erase it before then.

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, OnceLock};

use crate::runs::generation::RegistryGen;
use crate::runs::RunHandles;

type Key = (String, u64);

fn lost() -> &'static StdMutex<HashMap<Key, usize>> {
    static LOST: OnceLock<StdMutex<HashMap<Key, usize>>> = OnceLock::new();
    LOST.get_or_init(Default::default)
}

pub(crate) fn record(run_id: &str, generation: u64, count: usize) {
    if count > 0 {
        lost().lock().unwrap_or_else(|e| e.into_inner()).insert((run_id.to_string(), generation), count);
    }
}

/// The count parked for `run_id`'s `generation` (0 when none), removed so it is told once.
pub(crate) fn take(run_id: &str, generation: u64) -> usize {
    lost().lock().unwrap_or_else(|e| e.into_inner()).remove(&(run_id.to_string(), generation)).unwrap_or(0)
}

/// `reg.remove(run_id)` of `generation` for a kill, recording the follow-ups it drops.
pub(crate) fn remove(reg: &mut HashMap<String, RunHandles>, run_id: &str, generation: u64) -> Option<RunHandles> {
    let handles = reg.remove_own(run_id, generation)?;
    record(run_id, generation, handles.turn_gate.queued.len());
    Some(handles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_and_take_per_generation() {
        assert_eq!(take("ql-a", 1), 0);
        record("ql-a", 1, 2);
        assert_eq!(take("ql-a", 1), 2);
        assert_eq!(take("ql-a", 1), 0, "told once");

        record("ql-b", 1, 0);
        assert_eq!(take("ql-b", 1), 0, "nothing parked for an empty queue");

        // A Stop of generation 3 parked 3; generation 4 started and had 1
        // parked: each drain tells its own count, neither erases the other.
        record("ql-c", 3, 3);
        record("ql-c", 4, 1);
        assert_eq!(take("ql-c", 3), 3);
        assert_eq!(take("ql-c", 4), 1);
    }

    /// The drain counts its own generation's parked prompts, and no longer
    /// clears the run's counts when it starts.
    #[test]
    fn the_drain_counts_its_own_parked_prompts() {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let drain = &src[src.find("pub async fn drain_sidecar(").expect("drain_sidecar")..];
        assert!(!drain.contains("queued_lost::clear("));
        assert!(drain.contains("super::drain_end::lost_follow_ups(&mut *registry.lock().await, &run_id, generation);"));
        let end = include_str!("drain_end.rs").replace("\r\n", "\n");
        assert!(end.contains("+ crate::runs::queued_lost::take(run_id, generation)"));
    }

    // The stand-in sidecar is `cat`, which Windows does not ship.
    #[cfg(unix)]
    mod stop {
        use crate::commands::runs::{begin_stop, StopOutcome, StopStart};
        use crate::runs::stdin_writer::SidecarInput;
        use crate::runs::{QueuedPrompt, RunHandles, RunRegistry, TurnGate};
        use std::sync::Arc;
        use tokio::sync::Mutex;

        // A busy run whose "sidecar" is `cat`, with `queued` follow-ups waiting.
        async fn busy_with_queue(run_id: &str, queued: usize) -> RunRegistry {
            let mut child = tokio::process::Command::new("cat")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
            let mut turn_gate = TurnGate { busy: true, ..Default::default() };
            for i in 0..queued {
                turn_gate.queued.push_back(QueuedPrompt { text: format!("follow-up {i}"), images: Vec::new(), quote_set: None });
            }
            let registry = crate::runs::new_registry();
            registry.lock().await.insert(
                run_id.to_string(),
                RunHandles {
                    proc: None,
                    pgid: None,
                    child,
                    stdin: input,
                    session_id: Arc::new(Mutex::new(None)),
                    log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
                    broker_run: None,
                    ssh_access: None,
                    claude_account_id: None,
                    codex_account_id: None,
                    turn_gate,
                    generation: 0,
                },
            );
            registry
        }

        #[tokio::test]
        async fn a_second_stop_keeps_the_count_of_queued_follow_ups() {
            let registry = busy_with_queue("ql-stop2", 2).await;
            assert!(matches!(begin_stop(&registry, "ql-stop2").await, StopStart::Waiting(_)));
            assert!(matches!(begin_stop(&registry, "ql-stop2").await, StopStart::Done(StopOutcome::Killed)));
            assert!(registry.lock().await.is_empty());
            assert_eq!(super::take("ql-stop2", 0), 2);
        }

        // One Stop leaves the queue in the registry for the drain to count, as
        // before: nothing is parked, so the notice is not told twice.
        #[tokio::test]
        async fn a_single_stop_parks_nothing() {
            let registry = busy_with_queue("ql-stop1", 2).await;
            assert!(matches!(begin_stop(&registry, "ql-stop1").await, StopStart::Waiting(_)));
            assert_eq!(registry.lock().await.get("ql-stop1").unwrap().turn_gate.queued.len(), 2);
            assert_eq!(super::take("ql-stop1", 0), 0);
        }
    }
}
