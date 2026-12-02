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

/// A tracked worker began a turn (the drain's first main-thread activity of
/// a follow-up, a resume or a wake-up the CLI started).
pub fn turn_began(worker_id: &str) {
    turn_began_at(worker_id, Utc::now());
}

pub(crate) fn turn_began_at(worker_id: &str, at: DateTime<Utc>) {
    BEGUN.lock().unwrap_or_else(|e| e.into_inner()).entry(worker_id.to_string()).or_default().push(at);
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
}
