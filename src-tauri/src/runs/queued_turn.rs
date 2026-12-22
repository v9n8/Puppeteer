//! D4-15: the follow-up a turn's end hands to the sidecar (`TurnGate::queued`).
//! Only the drain of the process that ran the turn starts it: another
//! generation's entry reads as absent (`generation`), so an older drain still
//! reading its process' last lines never sends the next session's prompt.
//!
//! The drain only takes the follow-up (one registry lock); a task delivers it
//! (turn number, write, log; the line from `codex_turn_state::prompt_line`, as in
//! `send_prompt`). The drain must keep reading stdout meanwhile: a
//! sidecar blocked on a full stdout pipe stops reading its stdin, so a drain
//! waiting for the write's ack would wait on the sidecar waiting on it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::task::JoinHandle;

use crate::commands::runs::{images_payload, quoted_prompt_log_line, FOLLOW_UP_REFUSED};
use crate::runs::generation::RegistryGen;
use crate::runs::stdin_writer::SendOutcome;
use crate::runs::{QueuedPrompt, RunRegistry};

/// The follow-up starts one drain handed off, delivered one after another in
/// the order they were taken. Owned by `drain_sidecar`, one per generation.
#[derive(Default)]
pub(crate) struct QueuedStarts {
    /// The latest start handed off, and whether its prompt went to the
    /// session's input yet (`hand_over`, before the write).
    pending: Option<(JoinHandle<usize>, Arc<AtomicBool>)>,
}

impl QueuedStarts {
    /// A turn of `run_id` just ended (its `result`, or a Codex turn that never
    /// started): take the next follow-up waiting for it, if any, and hand it
    /// to a task. True when one was taken, in which case the session must stay
    /// open for it (otherwise the run has no turn in flight any more). Never
    /// waits for the turn number or the write.
    pub(crate) async fn start_queued_turn(
        &mut self,
        db: &sqlx::SqlitePool,
        registry: &RunRegistry,
        run_id: &str,
        generation: u64,
    ) -> bool {
        // A start whose prompt is not in the input yet still brings a turn, and
        // a turn end read now cannot be its own (a wake turn's `result`): it
        // must neither close the session nor free the gate. Once the prompt is
        // written, the turn end may be its own, so it takes the normal path.
        let in_flight = self
            .pending
            .as_ref()
            .is_some_and(|(h, handed)| !handed.load(Ordering::Acquire) && !h.is_finished());
        let prompt = match take_next(registry, run_id, generation, in_flight).await {
            Ok(prompt) => prompt,
            Err(coming) => return coming,
        };
        let earlier = self.pending.take().map(|(handle, _)| handle);
        let handed = Arc::new(AtomicBool::new(false));
        let (db, registry, run_id, flag) = (db.clone(), registry.clone(), run_id.to_string(), handed.clone());
        let task = tokio::spawn(async move {
            // In order: a start waits for the one handed off before it.
            let lost = match earlier {
                Some(handle) => joined(handle).await,
                None => 0,
            };
            lost + usize::from(!deliver(&db, &registry, &run_id, generation, prompt, &flag).await)
        });
        self.pending = Some((task, handed));
        true
    }

    /// Waits for the starts still in flight. Returns how many never reached
    /// the engine (the session ended first).
    pub(crate) async fn finish(&mut self) -> usize {
        match self.pending.take() {
            Some((handle, _)) => joined(handle).await,
            None => 0,
        }
    }
}

/// The follow-up to start now, marking the gate busy for it. Err when none
/// waits: whether a turn is still coming from the start `in_flight` (the gate
/// stays busy for it, else it is freed). A stopped session, or another
/// generation's entry, starts nothing and is left as it is (Err(false)); the
/// drain reports what still waits as lost when the session ends.
async fn take_next(registry: &RunRegistry, run_id: &str, generation: u64, in_flight: bool) -> Result<QueuedPrompt, bool> {
    let mut reg = registry.lock().await;
    let Some(handle) = reg.own_mut(run_id, generation) else {
        return Err(false);
    };
    if handle.turn_gate.stopping {
        return Err(false);
    }
    let next = handle.turn_gate.queued.pop_front();
    handle.turn_gate.busy = next.is_some() || in_flight;
    next.ok_or(in_flight)
}

/// Hands `prompt` to the session. False when it never got there: the session
/// is ending, so no turn runs and the gate is freed.
async fn deliver(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    prompt: QueuedPrompt,
    handed: &AtomicBool,
) -> bool {
    let Err(e) = hand_over(db, registry, run_id, generation, &prompt, handed).await else {
        return true;
    };
    tracing::warn!(event = "queued_prompt_failed", run_id = %run_id, error = %e);
    if let Some(handle) = registry.lock().await.own_mut(run_id, generation) {
        handle.turn_gate.busy = false;
        handle.turn_gate.prompt_at = None;
    }
    false
}

/// What `send_prompt` does, but only on the drain's own generation: a newer
/// session registered meanwhile never gets an older drain's prompt.
async fn hand_over(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    prompt: &QueuedPrompt,
    handed: &AtomicBool,
) -> Result<(), String> {
    const NOT_ACTIVE: &str = "run not active";
    if registry.lock().await.own(run_id, generation).is_none() {
        return Err(NOT_ACTIVE.into());
    }
    // Before the write: the turn number the prompt's log line carries.
    let turn = crate::runs::turns::before_turn(db, run_id).await;
    // Codex: this moment's `<current_state>`; before the turn's mark (git may take a while).
    // Built as a queued start: no refused mode while a paired device's message may be the one waiting.
    let line = crate::runs::codex_mode_origin::queued(async {
        crate::runs::codex_turn_state::prompt_line(run_id, generation, &prompt.text, images_payload(&prompt.images)).await
    })
    .await;
    let (input, log_buf) = {
        let mut reg = registry.lock().await;
        let handle = reg.own_mut(run_id, generation).ok_or(NOT_ACTIVE)?;
        // A Stop came while the turn number was recorded: settled like a refused prompt
        // (`turn_refused`), so the Stop ends the session and nothing goes out.
        if handle.turn_gate.stopping {
            handle.turn_gate.stop_turn_ended();
            handle.stdin.take();
            return Err("stopped before the follow-up went out".into());
        }
        let input = handle.stdin.clone().ok_or(FOLLOW_UP_REFUSED)?;
        // Marked before the write: the engine cannot end a turn whose prompt
        // it has not got, so the drain never takes the mark before it is set,
        // and a turn end it read while `handed` was false is not this one's.
        handle.turn_gate.prompt_at = Some(std::time::Instant::now());
        handed.store(true, Ordering::Release);
        (input, handle.log_buf.clone())
    };
    let log_line = quoted_prompt_log_line(&prompt.text, &prompt.images, turn, prompt.quote_set.as_deref());
    crate::runs::codex_plan_mode::tighten_broker_before_prompt(registry, run_id, &line).await;
    let outcome = input.send(line).await?;
    if outcome == SendOutcome::Queued {
        tracing::warn!(event = "stdin_ack_timeout", run_id = %run_id);
    }
    drop(input);
    // Its sender's turn now: the Conductor origin follows (`turn_sender`).
    crate::runs::turn_sender::started(run_id, prompt.sender, outcome).await;
    // Before the log line, so a nudge's cards land ahead of it.
    crate::conductor::nudge_delivery::prompt_written(run_id, &prompt.text);
    log_buf.lock().await.push_str(&log_line);
    // Every window following the run shows it.
    crate::runs::live_records::push_prompt(run_id, &log_line);
    Ok(())
}

async fn joined(handle: JoinHandle<usize>) -> usize {
    handle.await.unwrap_or_else(|e| {
        tracing::warn!(event = "queued_start_panicked", error = %e);
        1
    })
}

/// The drain's start awaited end to end: whether the follow-up reached the
/// engine, and how many could not be handed over.
#[cfg(test)]
pub(crate) async fn start_queued_prompt(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
) -> (bool, usize) {
    let mut starts = QueuedStarts::default();
    let taken = starts.start_queued_turn(db, registry, run_id, generation).await;
    let lost = starts.finish().await;
    (taken && lost == 0, lost)
}

/// The run log's warning for follow-ups that waited for a turn but never
/// reached the engine.
pub(crate) fn queued_prompts_lost_notice(count: usize) -> String {
    format!(
        "⚠ {count} message(s) sent while the agent was working never reached it: the session ended first. Send again to continue."
    )
}

#[cfg(test)]
#[path = "queued_turn_tests.rs"]
mod starts_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::bg_tasks::stop_tests::insert_live;
    use crate::runs::TurnGate;

    /// An older drain's turn end does not start the next session's follow-up.
    #[tokio::test]
    async fn another_generation_starts_nothing_queued() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        let registry = crate::runs::new_registry();
        let mut gate = TurnGate { busy: true, ..Default::default() };
        for text in ["a", "b"] {
            gate.queued.push_back(QueuedPrompt { text: text.into(), images: Vec::new(), quote_set: None, sender: None });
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
