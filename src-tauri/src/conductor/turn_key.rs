//! One key per worker turn for what the conductor has of it (CO-26): its
//! report read (`nudge_reports` READ, by `session_read`, `session_wait` or a
//! nudge whose turn started) and its card drawn (`nudge_delivery`).
//!
//! A worker's turn is reported at its end: `turn_ended_at` while the worker
//! stays up idle (BG-04), `finished_at` once it exits. Neither time is the
//! turn: an idle turn and the exit right after it, with no turn between, are
//! the same report under two times, while a count kept per process started
//! over at each resume and let a new process's turn pass for an old one. So
//! the key is the turn that time closes: the latest one the worker began
//! before it, numbered from the first turn this app saw it begin. The same
//! after a resume (the old turns keep their numbers), never reused (a new
//! process's turns come after), and found from the time alone, so whoever
//! reads it later gets the turn of that moment, not the one running now.
//! A prompted turn is counted at its prompt and again at its first line
//! (CO-34): the number only has to tell turns apart, and a begin between
//! two ends is what does that.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Utc};

/// The turn a report covers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TurnKey {
    /// Which of the worker's turns, in the order this app saw them begin.
    Turn(usize),
    /// None of its turns was seen begin before that time (it never got that
    /// far, or the app restarted since): the time itself, as before CO-26.
    At(String),
}

/// When each worker's turns began, oldest first. Kept for the app's life,
/// not the process's: a resumed worker's turns are added after its old ones.
static BEGUN: LazyLock<Mutex<HashMap<String, Vec<DateTime<Utc>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The last time [`stamp`] gave out.
static LAST_STAMP: Mutex<Option<DateTime<Utc>>> = Mutex::new(None);

/// Now, for the times turns are keyed by: a turn's begin, its end
/// (`turn_ended_at`), a run's exit (`finished_at`, also when cancelled).
/// Never earlier than the last one given (CO-29): a wall clock stepped back
/// (set by hand, a large NTP correction) would put a turn's end before its
/// own begin, and its report on the turn before it, read already maybe.
pub fn stamp() -> String {
    stamp_from(Utc::now()).to_rfc3339()
}

pub(crate) fn stamp_from(now: DateTime<Utc>) -> DateTime<Utc> {
    let mut last = LAST_STAMP.lock().unwrap_or_else(|e| e.into_inner());
    let at = next_stamp(*last, now);
    *last = Some(at);
    at
}

/// `now`, or just past `last` while the clock is behind it.
fn next_stamp(last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> DateTime<Utc> {
    match last {
        Some(last) if now <= last => last + chrono::Duration::microseconds(1),
        _ => now,
    }
}

/// A tracked worker began a turn (the drain's first main-thread activity of
/// a follow-up, a resume or a wake-up the CLI started).
pub fn turn_began(worker_id: &str) {
    turn_began_at(worker_id, stamp_from(Utc::now()));
}

pub(crate) fn turn_began_at(worker_id: &str, at: DateTime<Utc>) {
    BEGUN.lock().unwrap_or_else(|e| e.into_inner()).entry(worker_id.to_string()).or_default().push(at);
}

/// A prompt went into `worker_id`'s engine (`send_prompt`): a turn begins
/// now (CO-34). Its first main-thread line, where [`turn_began`] sees it,
/// may never come: a Codex turn that fails at once writes only its
/// `result`, a CLI that dies at start-up writes nothing. Its end would then
/// key as the turn before it, read already maybe, and the conductor never
/// hear of it. A queued prompt is written only after the turn ahead has
/// ended (`turn_ended_at`, then `start_queued_prompt`), so its begin comes
/// after that end and leaves the end's key as it was. Only for a worker with
/// a turn seen already ([`begin_if_seen`]).
pub fn prompted(worker_id: &str) {
    begin_if_seen(worker_id);
}

/// When a run exited (its `finished_at`), as its drain saw it end `status`.
/// An exit that did not end clean (`failed`, `cancelled`) is news of its own
/// even with no turn since the last report (CO-39, C2): the conductor read
/// an idle worker as one that may wake again, not one that is gone, and an
/// exit keyed as that read turn would get neither a nudge nor a card. So it
/// counts as a begin first. A clean exit after an idle turn stays that turn
/// (B1). Only the drain's exit: a Stop writes `finished_at` again later
/// (`cancel_row::mark_cancelled`), and a second begin would report it twice.
pub fn exit_stamp(run_id: &str, status: &str) -> String {
    if status != "done" {
        begin_if_seen(run_id);
    }
    stamp()
}

/// A begin now, for a run with a turn seen already: until then each end is
/// keyed by its own time, a new key every time.
fn begin_if_seen(run_id: &str) {
    let at = stamp_from(Utc::now());
    if let Some(turns) = BEGUN.lock().unwrap_or_else(|e| e.into_inner()).get_mut(run_id) {
        turns.push(at);
    }
}

/// A deleted run's turns are needed by nothing now.
pub fn forget(run_id: &str) {
    BEGUN.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// The turn of `worker_id` that ended at `at` (a turn's end or the exit).
pub fn of(worker_id: &str, at: &str) -> TurnKey {
    let Ok(end) = DateTime::parse_from_rfc3339(at) else {
        return TurnKey::At(at.to_string());
    };
    let begun = BEGUN.lock().unwrap_or_else(|e| e.into_inner());
    match begun.get(worker_id).map(|turns| turns.partition_point(|b| *b < end)) {
        Some(n) if n > 0 => TurnKey::Turn(n),
        _ => TurnKey::At(at.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    /// An idle turn and the exit after it, no turn between: one key. A turn
    /// begun after that exit (a resume) has its own, counted on.
    #[test]
    fn an_exit_with_no_turn_since_is_the_idle_turns_key() {
        turn_began_at("tk-idle-exit", t("2026-01-01T10:00:00Z"));
        let idle = of("tk-idle-exit", "2026-01-01T10:05:00+00:00");
        assert_eq!(idle, TurnKey::Turn(1));
        assert_eq!(of("tk-idle-exit", "2026-01-01T10:09:30.5+00:00"), idle);
        turn_began_at("tk-idle-exit", t("2026-01-01T11:00:00Z"));
        assert_eq!(of("tk-idle-exit", "2026-01-01T11:02:00Z"), TurnKey::Turn(2));
        assert_eq!(of("tk-idle-exit", "2026-01-01T10:09:30.5+00:00"), idle, "the old turn keeps its key");
    }

    /// No turn seen before that time, or no time to read: the time is the key.
    #[test]
    fn a_turn_never_seen_is_keyed_by_its_time() {
        assert_eq!(of("tk-unseen", "2026-01-03T00:00:00Z"), TurnKey::At("2026-01-03T00:00:00Z".into()));
        turn_began_at("tk-late", t("2026-01-05T00:00:00Z"));
        assert_eq!(of("tk-late", "2026-01-03T00:00:00Z"), TurnKey::At("2026-01-03T00:00:00Z".into()));
        assert_eq!(of("tk-late", "a"), TurnKey::At("a".into()));
    }

    /// The wall clock steps back an hour between two turns: the times this
    /// app writes never do, so each turn's end still finds its own turn.
    #[test]
    fn a_clock_stepped_back_keeps_each_end_on_its_own_turn() {
        let stamped = |at: &str| stamp_from(t(at)).to_rfc3339();
        let begin = |at: &str| turn_began_at("tk-step", stamp_from(t(at)));
        begin("2026-01-03T10:00:00Z");
        let first_end = stamped("2026-01-03T10:05:00Z");
        begin("2026-01-03T09:10:00Z");
        let second_end = stamped("2026-01-03T09:20:00Z");
        assert_eq!(of("tk-step", &first_end), TurnKey::Turn(1));
        assert_eq!(of("tk-step", &second_end), TurnKey::Turn(2));
    }

    /// C2: an idle worker read, then gone with no turn since. Gone `failed`
    /// or `cancelled`, its exit is news (no longer the read turn); gone
    /// `done`, it is that turn still (B1).
    #[test]
    fn an_exit_not_clean_after_a_read_idle_turn_is_news() {
        use crate::conductor::nudge_reports::{all_read, mark_read};
        use crate::conductor::worker_results::WorkerResult;
        let gone = |id: &str, status: &str| {
            turn_began_at(id, t("2026-01-03T10:00:00Z"));
            let idle_end = stamp();
            mark_read(id, &idle_end);
            let at = exit_stamp(id, status);
            WorkerResult { id: id.into(), title: String::new(), status: status.into(), finished_at: at, duration_ms: None, total_tokens: None, retried: None }
        };
        assert!(!all_read(&[gone("tk-gone-failed", "failed")]));
        assert!(!all_read(&[gone("tk-gone-cancelled", "cancelled")]));
        assert!(all_read(&[gone("tk-gone-done", "done")]));
    }

    #[test]
    fn a_stamp_follows_the_clock_unless_it_went_back() {
        assert_eq!(next_stamp(None, t("2026-01-03T10:00:00Z")), t("2026-01-03T10:00:00Z"));
        assert_eq!(next_stamp(Some(t("2026-01-03T10:00:00Z")), t("2026-01-03T12:00:00Z")), t("2026-01-03T12:00:00Z"));
        assert_eq!(next_stamp(Some(t("2026-01-03T10:00:00Z")), t("2026-01-03T09:00:00Z")), t("2026-01-03T10:00:00.000001Z"));
    }
}

#[cfg(test)]
#[path = "turn_key_prompt_tests.rs"]
mod prompt_tests;
