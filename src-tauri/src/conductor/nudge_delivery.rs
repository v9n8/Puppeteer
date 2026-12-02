//! When an auto-resume nudge counts as delivered (CO-11).
//!
//! Writing the nudge into the conductor's stdin is not enough: a sidecar can
//! take it and go down before its turn starts (seen with a full disk, the
//! resumed CLI ran its `SessionStart` hook and exited). So the "already
//! reported" mark moves only once that turn's `system/init` arrived; until
//! then the nudge waits here. A sidecar that exits first gets the same workers
//! sent once more; a second loss is reported to the user, never retried again.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use super::worker_results::WorkerResult;

/// A nudge sent whose turn has not started yet.
#[derive(Default)]
struct Unstarted {
    /// The newest `finished_at` it names: the mark once its turn starts.
    mark: String,
    /// Workers (id, `finished_at`) whose cards are already in the log, so a
    /// resend does not draw them twice.
    carded: HashSet<(String, String)>,
    /// Its sidecar exited before the turn started and the nudge is being sent
    /// again: the last try.
    resending: bool,
    /// Idle workers it names, with the turns each had begun when its report
    /// was read: noted as reported only once the turn starts (CO-14), or a lost
    /// nudge would let that worker's exit pass as already read (`idle::settle_exit`).
    idle_turns: Vec<(String, u64)>,
}

/// What a nudge whose turn started has reported.
#[derive(Debug, PartialEq)]
pub struct Delivered {
    pub mark: String,
    pub idle_turns: Vec<(String, u64)>,
}

static UNSTARTED: LazyLock<Mutex<HashMap<String, Unstarted>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn with<R>(f: impl FnOnce(&mut HashMap<String, Unstarted>) -> R) -> R {
    f(&mut UNSTARTED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A nudge naming `results` (and the idle workers' turn counts) is about to be
/// sent. Returns those that still need their cards: all of them, less the ones
/// a lost earlier send already drew.
pub fn sending(conductor_run_id: &str, results: &[WorkerResult], idle_turns: Vec<(String, u64)>) -> Vec<WorkerResult> {
    with(|m| {
        let entry = m.entry(conductor_run_id.to_string()).or_default();
        entry.idle_turns = idle_turns;
        if let Some(last) = results.last() {
            entry.mark = last.finished_at.clone();
        }
        results
            .iter()
            .filter(|r| !entry.carded.contains(&(r.id.clone(), r.finished_at.clone())))
            .cloned()
            .collect()
    })
}

/// The cards of `results` were written into the conductor's log.
pub fn carded(conductor_run_id: &str, results: &[WorkerResult]) {
    with(|m| {
        if let Some(entry) = m.get_mut(conductor_run_id) {
            entry.carded.extend(results.iter().map(|r| (r.id.clone(), r.finished_at.clone())));
        }
    })
}

/// Whether a sent nudge still waits for its turn to start.
pub fn is_pending(conductor_run_id: &str) -> bool {
    with(|m| m.contains_key(conductor_run_id))
}

/// The conductor's turn started: the nudge was delivered. Returns what it
/// reported, or `None` when no nudge was waiting.
pub fn started(conductor_run_id: &str) -> Option<Delivered> {
    with(|m| m.remove(conductor_run_id)).map(|u| Delivered { mark: u.mark, idle_turns: u.idle_turns })
}

#[derive(Debug, PartialEq)]
pub enum Lost {
    /// No nudge was waiting.
    No,
    /// The nudge never started a turn: send it once more.
    Resend,
    /// The resend did not start one either: stop and tell the user.
    GaveUp,
}

/// The conductor's sidecar exited. A nudge still waiting here never started
/// its turn.
pub fn exited(conductor_run_id: &str) -> Lost {
    with(|m| match m.get_mut(conductor_run_id) {
        None => Lost::No,
        Some(entry) if !entry.resending => {
            entry.resending = true;
            Lost::Resend
        }
        Some(_) => {
            m.remove(conductor_run_id);
            Lost::GaveUp
        }
    })
}

/// The wake failed before its turn could start (resume or send refused).
/// Forgets the nudge, as a failed first send always did: the mark stays and
/// the next wake names the same workers. Returns true when it was the resend,
/// which the caller reports instead of trying again.
pub fn failed(conductor_run_id: &str) -> bool {
    with(|m| m.remove(conductor_run_id)).is_some_and(|u| u.resending)
}

/// Tell the user a nudge was lost twice: the conductor does not know these
/// workers finished. Logged like the other wake failures, and shown as an OS
/// notification, since the conductor's sidecar is gone and has no live log to
/// write into.
pub fn report_lost(app: &tauri::AppHandle, conductor_run_id: &str, why: &str) {
    eprintln!("conductor auto-wake lost twice for {}: {}", conductor_run_id, why);
    tracing::warn!(event = "conductor_nudge_lost", run_id = %conductor_run_id, reason = %why);
    let id: String = conductor_run_id.chars().take(8).collect();
    use tauri_plugin_notification::NotificationExt;
    let _ = app
        .notification()
        .builder()
        .title("Conductor missed a worker update")
        .body(format!(
            "Conductor {id} was not told that a worker finished: its auto-resume failed twice. Open it and ask it to read its workers."
        ))
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wr(id: &str, at: &str) -> WorkerResult {
        WorkerResult {
            id: id.into(),
            title: String::new(),
            status: "done".into(),
            finished_at: at.into(),
            duration_ms: None,
            total_tokens: None,
            retried: None,
        }
    }

    #[test]
    fn a_started_turn_hands_back_the_newest_mark_once() {
        sending("nd-start", &[wr("w1", "a"), wr("w2", "b")], vec![("w2".into(), 3)]);
        assert!(is_pending("nd-start"));
        assert_eq!(started("nd-start"), Some(Delivered { mark: "b".into(), idle_turns: vec![("w2".into(), 3)] }));
        assert!(!is_pending("nd-start"));
        assert_eq!(started("nd-start"), None);
        assert_eq!(exited("nd-start"), Lost::No);
    }

    #[test]
    fn a_nudge_lost_before_its_turn_is_resent_once_then_given_up() {
        sending("nd-lost", &[wr("w1", "a")], Vec::new());
        assert_eq!(exited("nd-lost"), Lost::Resend);
        assert!(is_pending("nd-lost"), "the mark still waits for the resend");
        sending("nd-lost", &[wr("w1", "a")], Vec::new());
        assert_eq!(exited("nd-lost"), Lost::GaveUp);
        assert!(!is_pending("nd-lost"));
        assert_eq!(exited("nd-lost"), Lost::No, "no third try");
    }

    #[test]
    fn a_resend_draws_only_the_cards_not_drawn_yet() {
        let first = [wr("w1", "a")];
        assert_eq!(sending("nd-cards", &first, Vec::new()).len(), 1);
        carded("nd-cards", &first);
        assert_eq!(exited("nd-cards"), Lost::Resend);
        // A worker that finished meanwhile joins the resend.
        let again = sending("nd-cards", &[wr("w1", "a"), wr("w2", "b")], Vec::new());
        assert_eq!(again.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w2"]);
        assert_eq!(started("nd-cards").map(|d| d.mark).as_deref(), Some("b"));
    }

    /// The drain's `system/init` reaches `confirm` through the wake channel only
    /// while a nudge waits for it.
    #[test]
    fn a_turn_start_is_signalled_only_while_a_nudge_waits() {
        let cst = crate::conductor::ConductorState::new();
        cst.register_session("nd-init", "project", 3);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        cst.set_wake_sender(tx);
        cst.turn_started("nd-init");
        assert!(rx.try_recv().is_err());
        sending("nd-init", &[wr("w1", "a")], Vec::new());
        cst.turn_started("nd-init");
        assert!(matches!(rx.try_recv(), Ok(crate::conductor::WakeEvent::TurnStarted(id)) if id == "nd-init"));
    }

    #[test]
    fn a_failed_wake_forgets_the_nudge_and_flags_only_the_resend() {
        sending("nd-fail", &[wr("w1", "a")], Vec::new());
        assert!(!failed("nd-fail"), "a failed first send is retried by the next wake");
        assert!(!is_pending("nd-fail"));
        sending("nd-fail", &[wr("w1", "a")], Vec::new());
        assert_eq!(exited("nd-fail"), Lost::Resend);
        assert!(failed("nd-fail"), "a failed resend is the last try");
        assert_eq!(exited("nd-fail"), Lost::No);
        assert!(!failed("nd-fail"));
    }
}
