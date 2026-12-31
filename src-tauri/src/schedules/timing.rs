//! Wall-clock slots of a [`Timing`]: several times a day, and an interval
//! counted from a fixed time of day. Also the serde shape that still reads
//! rows written with one `time`, and the preview of the next slots.

use super::{at_local, bad_time, next_run, stamp, time_of_day, Timing, MAX_DAY_SCAN};
use chrono::{DateTime, Datelike, Duration, NaiveDateTime, NaiveTime, TimeZone, Timelike, Utc};
use serde::Deserialize;

/// Times of day one daily / weekly schedule may list.
pub const MAX_TIMES: usize = 12;
/// Longest interval with an `anchor`: its slots start again there every day.
pub const MAX_ANCHORED_MINUTES: u32 = 24 * 60;
/// Slots one preview may list.
pub const MAX_PREVIEW: u32 = 10;
const DAY_MINUTES: u32 = 24 * 60;

/// What a stored row or a sent timing may hold: `time` is the shape before
/// several times a day. Exactly one of `time` / `times` is accepted, so a
/// value carrying both or neither does not parse (a stored one is shown as
/// invalid and never comes due).
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TimingWire {
    Interval { every_minutes: u32, anchor: Option<String> },
    Daily { time: Option<String>, times: Option<Vec<String>> },
    Weekly { weekdays: Vec<u8>, time: Option<String>, times: Option<Vec<String>> },
    Once { at: String },
}

impl TryFrom<TimingWire> for Timing {
    type Error = String;

    fn try_from(w: TimingWire) -> Result<Self, String> {
        Ok(match w {
            TimingWire::Interval { every_minutes, anchor } => Timing::Interval { every_minutes, anchor },
            TimingWire::Daily { time, times } => Timing::Daily { times: one_of(time, times)? },
            TimingWire::Weekly { weekdays, time, times } => Timing::Weekly { weekdays, times: one_of(time, times)? },
            TimingWire::Once { at } => Timing::Once { at },
        })
    }
}

fn one_of(time: Option<String>, times: Option<Vec<String>>) -> Result<Vec<String>, String> {
    match (time, times) {
        (Some(time), None) => Ok(vec![time]),
        (None, Some(times)) => Ok(times),
        _ => Err("give either `time` or `times`".into()),
    }
}

/// 1–[`MAX_TIMES`] valid `HH:MM`, ascending, each once (clients sort and
/// de-duplicate before sending).
pub fn check_times(times: &[String]) -> Result<(), String> {
    if times.is_empty() || times.len() > MAX_TIMES {
        return Err(format!("times must list 1–{MAX_TIMES} times of day"));
    }
    let mut last: Option<NaiveTime> = None;
    for time in times {
        let t = time_of_day(time).ok_or_else(|| bad_time(time))?;
        if last.is_some_and(|l| l >= t) {
            return Err("times must be in ascending order, each once".into());
        }
        last = Some(t);
    }
    Ok(())
}

pub fn check_anchor(every_minutes: u32, anchor: &str) -> Result<(), String> {
    time_of_day(anchor).ok_or_else(|| bad_time(anchor))?;
    if every_minutes > MAX_ANCHORED_MINUTES {
        return Err(format!("a start time needs every_minutes ≤ {MAX_ANCHORED_MINUTES}"));
    }
    Ok(())
}

fn minute_of_day(t: NaiveTime) -> u32 {
    t.hour() * 60 + t.minute()
}

/// The first slot of a day strictly after minute `after` (`None`: the day's
/// first), as a minute of the day. An anchored interval's slots are
/// anchor + k·N for every k·N < 24 h, taken modulo a day: the run `a, a+N, …`
/// up to midnight, then the run that went past midnight, `r, r+N, …` below
/// `a`. Worked out per run, not slot by slot (1,440 slots a day at N = 1).
fn next_minute(timing: &Timing, after: Option<u32>) -> Option<u32> {
    match timing {
        Timing::Daily { times } | Timing::Weekly { times, .. } => times
            .iter()
            .filter_map(|t| time_of_day(t).map(minute_of_day))
            .find(|m| after.is_none_or(|a| *m > a)),
        Timing::Interval { every_minutes: n, anchor: Some(anchor) } => {
            let (n, a) = (*n, minute_of_day(time_of_day(anchor)?));
            // First of `start, start + n, …` after `after` and below `end`.
            let first = |start: u32, end: u32| {
                let m = match after {
                    Some(x) if x >= start => start + ((x - start) / n + 1) * n,
                    _ => start,
                };
                (m < end).then_some(m)
            };
            let k = (DAY_MINUTES - a).div_ceil(n);
            let wrapped = (k * n < DAY_MINUTES).then(|| first(a + k * n - DAY_MINUTES, a)).flatten();
            first(a, DAY_MINUTES).into_iter().chain(wrapped).min()
        }
        _ => None,
    }
}

/// The next wall-clock slot strictly after `w`, on its day or a later one.
fn next_wall(timing: &Timing, w: NaiveDateTime) -> Option<NaiveDateTime> {
    let (day, m) = match next_minute(timing, Some(minute_of_day(w.time()))) {
        Some(m) => (w.date(), m),
        None => (w.date().succ_opt()?, next_minute(timing, None)?),
    };
    day.and_hms_opt(m / 60, m % 60, 0)
}

/// [`super::next_run`] of a daily, weekly or anchored-interval timing. Slots
/// are wall-clock times read with [`at_local`]: a slot in a skipped hour runs
/// an hour later, so the scan starts an hour back and, once a slot is found,
/// looks an hour on for an earlier instant. A slot pushed onto another one
/// runs once (the next call starts strictly after it); in a repeated hour each
/// slot runs at its first occurrence only. Weekly checks the day of the slot
/// found, which a skipped hour can push past midnight.
pub fn next_slot<Tz: TimeZone>(timing: &Timing, from: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    let tz = from.timezone();
    let days = match timing {
        Timing::Weekly { weekdays, .. } => Some(weekdays),
        _ => None,
    };
    let limit = from.naive_local() + Duration::days(MAX_DAY_SCAN);
    let mut w = from.naive_local() - Duration::hours(1);
    let mut best: Option<DateTime<Tz>> = None;
    let mut stop: Option<NaiveDateTime> = None;
    while let Some(next) = next_wall(timing, w) {
        w = next;
        if w > limit || stop.is_some_and(|s| w > s) {
            break;
        }
        let Some(t) = at_local(&tz, w) else { continue };
        let day = t.weekday().num_days_from_sunday() as u8;
        if t > *from && days.is_none_or(|d| d.contains(&day)) {
            if best.as_ref().is_none_or(|b| t < *b) {
                best = Some(t);
            }
            stop.get_or_insert(w + Duration::hours(1));
        }
    }
    best.map(|t| t.with_timezone(&Utc))
}

/// The next `count` slots after `from`, as stored (`stamp`): the runner's own
/// [`next_run`] chained, so the preview cannot disagree with it. Fewer when
/// nothing more comes (a `once`), none for a `once` already past.
pub fn preview<Tz: TimeZone>(timing: &Timing, count: u32, from: &DateTime<Tz>) -> Result<Vec<String>, String> {
    if !(1..=MAX_PREVIEW).contains(&count) {
        return Err(format!("count must be 1–{MAX_PREVIEW}"));
    }
    timing.validate()?;
    let tz = from.timezone();
    let mut cursor = from.clone();
    let mut slots = Vec::new();
    for _ in 0..count {
        let Some(next) = next_run(timing, &cursor) else { break };
        slots.push(stamp(next));
        cursor = next.with_timezone(&tz);
    }
    Ok(slots)
}

#[cfg(test)]
#[path = "timing_tests.rs"]
mod tests;
