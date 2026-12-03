//! D4-15: the follow-up a turn's end hands to the sidecar (`TurnGate::queued`).
//! Only the drain of the process that ran the turn starts it: another
//! generation's entry reads as absent (`generation`), so an older drain still
//! reading its process' last lines never sends the next session's prompt.

use crate::commands::runs::send_prompt;
use crate::runs::generation::RegistryGen;
use crate::runs::RunRegistry;

/// A turn of `run_id` just ended (its `result`, or a Codex turn that never
/// started): start the next follow-up waiting for it, if any. Returns whether
/// one started, in which case the session must stay open for it (otherwise
/// the run has no turn in flight any more), and how many could not be handed
/// over (the session's input closed first).
pub(crate) async fn start_queued_prompt(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
) -> (bool, usize) {
    let mut lost = 0;
    loop {
        let next = {
            let mut reg = registry.lock().await;
            let Some(handle) = reg.own_mut(run_id, generation) else {
                return (false, lost);
            };
            // A stopped session starts nothing more; the drain reports what
            // still waits as lost when the session ends.
            if handle.turn_gate.stopping {
                return (false, lost);
            }
            let next = handle.turn_gate.queued.pop_front();
            handle.turn_gate.busy = next.is_some();
            next
        };
        let Some(prompt) = next else {
            return (false, lost);
        };
        match send_prompt(db, registry, run_id, &prompt.text, &prompt.images, prompt.quote_set.as_deref()).await {
            Ok(_) => return (true, lost),
            Err(e) => {
                tracing::warn!(event = "queued_prompt_failed", run_id = %run_id, error = %e);
                lost += 1;
            }
        }
    }
}

/// The run log's warning for follow-ups that waited for a turn but never
/// reached the engine.
pub(crate) fn queued_prompts_lost_notice(count: usize) -> String {
    format!(
        "⚠ {count} message(s) sent while the agent was working never reached it: the session ended first. Send again to continue."
    )
}

// The stand-in sidecar is `cat`, which Windows does not ship.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::runs::bg_tasks::stop_tests::insert_live;
    use crate::runs::{QueuedPrompt, TurnGate};

    /// An older drain's turn end does not start the next session's follow-up.
    #[tokio::test]
    async fn another_generation_starts_nothing_queued() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        let registry = crate::runs::new_registry();
        let mut gate = TurnGate { busy: true, ..Default::default() };
        for text in ["a", "b"] {
            gate.queued.push_back(QueuedPrompt { text: text.into(), images: Vec::new(), quote_set: None });
        }
        let _out = insert_live(&registry, "qt-gen", gate).await;
        registry.lock().await.get_mut("qt-gen").unwrap().generation = 31;

        assert_eq!(start_queued_prompt(&db, &registry, "qt-gen", 30).await, (false, 0));
        let reg = registry.lock().await;
        let next = reg.get("qt-gen").unwrap();
        assert_eq!(next.turn_gate.queued.len(), 2);
        assert!(next.turn_gate.busy);
    }
}
