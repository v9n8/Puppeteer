//! What the loop does with the slots that came due while the app was closed or
//! the machine slept (`schedules.catch_up`), and the `missed` rows of run
//! history for slots that were not fired: too late for the policy, caught up
//! by a later slot, in the Trash, or while Schedules were switched off.
//!
//! A gap of several slots runs at most once, for its latest slot; that run is
//! written `trigger = catch_up` by the tick when it is more than
//! [`firings::CATCH_UP_AFTER_SECS`] late ([`firings::trigger_for`]).

use super::firings::{self, CATCH_UP_AFTER_SECS};
use super::{next_run, Timing};
use crate::db::Db;
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::VecDeque;

/// Values of `schedules.catch_up`.
pub const POLICIES: &[&str] = &["within_2h", "always", "skip"];
/// The column default: what a new schedule, and every older one, gets.
pub const DEFAULT: &str = "within_2h";
/// `within_2h`: the longest delay that still runs a missed slot.
pub const RUN_IF_LATE_BY_SECS: i64 = 2 * 60 * 60;
/// `missed` rows written for one gap at most, its latest slots (next to the
/// run that follows): a 1-minute schedule away overnight must not push the
/// real history out of the [`firings::KEEP_PER_SCHEDULE`] rows, nor make one
/// tick write for long.
pub const MAX_MISSED_ROWS: usize = 10;
/// Steps of the walk over a gap before it goes on from a day before now.
const MAX_WALK_STEPS: usize = 20_000;

// `message_code` of a `missed` row; the history screen words it (`backendError.ts`).
/// `within_2h`, more than 2 hours late (app closed or machine asleep).
pub const MISSED_TOO_LATE: &str = "schedule_missed_too_late";
/// `skip`, late at all (app closed or machine asleep).
pub const MISSED_SKIP: &str = "schedule_missed_skip";
/// `within_2h`, an earlier slot of a gap: only its latest slot was tried.
pub const MISSED_CAUGHT_UP: &str = "schedule_missed_caught_up";
/// Came due while the schedule was in the Trash.
pub const MISSED_IN_TRASH: &str = "schedule_missed_in_trash";
/// Came due while Schedules were switched off.
pub const MISSED_FEATURE_OFF: &str = "schedule_missed_feature_off";

/// What a tick does with the gap from a claimed slot up to now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// The slot that runs (the latest of the gap), or `None`.
    pub fire: Option<DateTime<Utc>>,
    /// Slots recorded as missed, earliest first, with `code` as the reason.
    pub missed: Vec<DateTime<Utc>>,
    pub code: &'static str,
}

/// The tick's choice for the gap from `due` (the stored slot, not after
/// `now`). Lateness is judged on the gap's latest slot, the one that would
/// run. On time (a normal tick is at most [`CATCH_UP_AFTER_SECS`] late) it
/// always runs, so `skip` drops only slots the app was not there for. `always`
/// runs it however late and writes no rows for the slots it stands for.
/// An unknown stored value reads as [`DEFAULT`]: only the backend writes the
/// column, and a hand-edited row must not stop a tick.
pub fn decide<Tz: TimeZone>(policy: &str, timing: Option<&Timing>, due: DateTime<Utc>, now: &DateTime<Tz>) -> Decision {
    let mut missed = missed_slots(timing, due, now);
    let latest = missed.last().copied().unwrap_or(due);
    let late = (now.with_timezone(&Utc) - latest).num_seconds();
    let on_time = late <= CATCH_UP_AFTER_SECS;
    let (fires, code) = match policy {
        "always" => (true, MISSED_CAUGHT_UP),
        "skip" => (on_time, MISSED_SKIP),
        _ if on_time || late <= RUN_IF_LATE_BY_SECS => (true, MISSED_CAUGHT_UP),
        _ => (false, MISSED_TOO_LATE),
    };
    if fires {
        missed.pop();
        if policy == "always" {
            missed.clear();
        }
    }
    Decision { fire: fires.then_some(latest), missed, code }
}

/// The latest [`MAX_MISSED_ROWS`] slots from `first` up to `now`, earliest
/// first. Without a timing (it does not parse) only `first`.
pub fn missed_slots<Tz: TimeZone>(timing: Option<&Timing>, first: DateTime<Utc>, now: &DateTime<Tz>) -> Vec<DateTime<Utc>> {
    let now_utc = now.with_timezone(&Utc);
    let mut slots = VecDeque::with_capacity(MAX_MISSED_ROWS + 1);
    let mut slot = Some(skip_whole_intervals(timing, first, now_utc));
    let mut steps = 0;
    // `next_run` is always after its `from`, so the walk moves on every time.
    while let Some(at) = slot.filter(|at| *at <= now_utc) {
        slots.push_back(at);
        if slots.len() > MAX_MISSED_ROWS {
            slots.pop_front();
        }
        steps += 1;
        // Bounded: past the limit (a 1-minute anchored schedule off for weeks)
        // go on from a day ago. Only wall-clock slots get that far, and they do
        // not depend on the slot before.
        let from = if steps >= MAX_WALK_STEPS { at.max(now_utc - Duration::days(1)) } else { at };
        slot = timing.and_then(|t| next_run(t, &from.with_timezone(&now.timezone())));
    }
    slots.into()
}

/// An interval without a start time counts N from its last slot: start the
/// walk at the slots the cap keeps, so a long gap costs a few steps.
fn skip_whole_intervals(timing: Option<&Timing>, first: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    let Some(Timing::Interval { every_minutes, anchor: None }) = timing else { return first };
    let every = i64::from(*every_minutes).max(1);
    let skipped = ((now - first).num_minutes() / every - MAX_MISSED_ROWS as i64).max(0);
    first + Duration::minutes(skipped * every)
}

/// One `missed` row per slot with `code` as the reason. The slots are dropped
/// either way, so a failed write is logged, not returned; the first failure
/// ends the run (the rest would fail alike). Returns the rows written.
pub async fn record(db: &Db, schedule_id: &str, slots: &[DateTime<Utc>], code: &str) -> usize {
    let mut written = 0;
    for slot in slots {
        if let Err(e) = firings::record_missed(db, schedule_id, *slot, code).await {
            tracing::warn!(event = "schedule_missed_record_failed", schedule_id = %schedule_id, code, error = %e);
            break;
        }
        written += 1;
    }
    written
}

/// [`record`] for the slots from a stored `next_run_at` that a re-anchor or a
/// restore from the Trash dropped; nothing when it is unset or still ahead.
pub async fn record_dropped<Tz: TimeZone>(
    db: &Db,
    schedule_id: &str,
    timing: Option<&Timing>,
    stored: Option<&str>,
    now: &DateTime<Tz>,
    code: &str,
) -> usize {
    match stored.and_then(super::parse_stamp).filter(|t| *t <= now.with_timezone(&Utc)) {
        Some(first) => record(db, schedule_id, &missed_slots(timing, first, now), code).await,
        None => 0,
    }
}

/// `save_schedule`'s check of a policy the screen sent.
pub fn validate(policy: &str) -> Result<(), String> {
    if POLICIES.contains(&policy) {
        return Ok(());
    }
    Err(format!("schedule_catch_up_invalid: Unknown catch-up policy '{policy}'. Pick within_2h, always or skip."))
}

#[cfg(test)]
#[path = "catch_up_tests.rs"]
mod tests;
