//! Follow-ups still queued for a turn (`TurnGate::queued`) when a Stop kills
//! the sidecar. The kill takes the run's registry entry, and its queue with
//! it, before the drain gets to count what never ran, so the "never reached
//! the agent" notice went missing after a second Stop (or a Stop whose turn
//! did not end in time). The count is parked here until that drain reads it.

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, OnceLock};

use crate::runs::RunHandles;

fn lost() -> &'static StdMutex<HashMap<String, usize>> {
    static LOST: OnceLock<StdMutex<HashMap<String, usize>>> = OnceLock::new();
    LOST.get_or_init(Default::default)
}

pub(crate) fn record(run_id: &str, count: usize) {
    if count > 0 {
        lost().lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), count);
    }
}

/// The parked count for `run_id` (0 when none), removed so it is told once.
pub(crate) fn take(run_id: &str) -> usize {
    lost().lock().unwrap_or_else(|e| e.into_inner()).remove(run_id).unwrap_or(0)
}

/// A new session of the run starts: nothing from an earlier one carries over.
pub(crate) fn clear(run_id: &str) {
    take(run_id);
}

/// `reg.remove(run_id)` for a kill, recording the follow-ups it drops.
pub(crate) fn remove(reg: &mut HashMap<String, RunHandles>, run_id: &str) -> Option<RunHandles> {
    let handles = reg.remove(run_id)?;
    record(run_id, handles.turn_gate.queued.len());
    Some(handles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_take_and_clear() {
        assert_eq!(take("ql-a"), 0);
        record("ql-a", 2);
        assert_eq!(take("ql-a"), 2);
        assert_eq!(take("ql-a"), 0, "told once");

        record("ql-b", 0);
        assert_eq!(take("ql-b"), 0, "nothing parked for an empty queue");

        record("ql-c", 3);
        clear("ql-c");
        assert_eq!(take("ql-c"), 0, "a new session starts from nothing");
    }

    #[test]
    fn the_drain_counts_parked_prompts_and_a_new_session_clears_them() {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let drain = &src[src.find("pub async fn drain_sidecar(").expect("drain_sidecar")..];
        let body = &drain[drain.find(") {\n").expect("drain body")..];
        let first = body.lines().nth(1).unwrap_or_default().trim();
        assert_eq!(first, "crate::runs::queued_lost::clear(&run_id);");
        let notice = body.find("let lost = registry").expect("the drain's lost count");
        let count = &body[notice..notice + body[notice..].find(';').unwrap()];
        assert!(count.contains("+ crate::runs::queued_lost::take(&run_id)"), "{count}");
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
                    log_buf: Arc::new(Mutex::new(String::new())),
                    broker_run: None,
                    ssh_access: None,
                    claude_account_id: None,
                    codex_account_id: None,
                    turn_gate,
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
            assert_eq!(super::take("ql-stop2"), 2);
        }

        // One Stop leaves the queue in the registry for the drain to count, as
        // before: nothing is parked, so the notice is not told twice.
        #[tokio::test]
        async fn a_single_stop_parks_nothing() {
            let registry = busy_with_queue("ql-stop1", 2).await;
            assert!(matches!(begin_stop(&registry, "ql-stop1").await, StopStart::Waiting(_)));
            assert_eq!(registry.lock().await.get("ql-stop1").unwrap().turn_gate.queued.len(), 2);
            assert_eq!(super::take("ql-stop1"), 0);
        }
    }
}
