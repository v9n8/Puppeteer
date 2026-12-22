//! The balancer's score: how much quota an account has to spare for the time
//! left in each of its windows. Pure: reads a stored plan-usage snapshot (the
//! shape both engines write) at a given `now`.
//!
//! A window's surplus is the quota left up to the guardrail divided by the
//! share of the window still to run. 46 % used with 50 minutes to go spares
//! more than 34 % used with 3 hours to go: the first account's quota is about
//! to be lost unused. The account's tightest window is its score, so a nearly
//! spent week outweighs an idle 5h window.

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

/// The limit of a window whose guardrail is not set.
pub(super) const DEFAULT_LIMIT_PCT: f64 = 95.0;
/// Caps a surplus, so quota about to expire is not worth more than twice an
/// untouched window.
const MAX_SURPLUS: f64 = 2.0;
/// Floor of a window's remaining time share, so the last minutes before a
/// reset do not blow the surplus up.
const MIN_TIME_SHARE: f64 = 0.05;
/// A swap target whose numbers are older than this is refreshed first.
pub(super) const TARGET_MAX_AGE_MINUTES: i64 = 10;
/// (snapshot key, length in minutes, weekly)
const WINDOWS: [(&str, i64, bool); 4] = [
    ("five_hour", 300, false),
    ("seven_day", 10_080, true),
    ("seven_day_opus", 10_080, true),
    ("seven_day_sonnet", 10_080, true),
];

/// Per-window limits in percent: the guardrail's block thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Limits {
    pub five_hour: f64,
    pub week: f64,
}

/// A guardrail setting parsed as the guardrail does (`i64`, clamped to 0–100);
/// 0, unset or not a number means "not set" → [`DEFAULT_LIMIT_PCT`].
pub(super) fn limit_from(setting: Option<&str>) -> f64 {
    match setting.and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0).clamp(0, 100) {
        0 => DEFAULT_LIMIT_PCT,
        v => v as f64,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct WindowSurplus {
    pub percent: f64,
    pub surplus: f64,
    pub exhausted: bool,
}

fn parse_time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    v.and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}

/// One window's surplus, or `None` when it carries no % (Codex has no
/// per-model weekly windows: those are skipped, never counted as full, even
/// past a stored reset time).
pub(super) fn window_surplus(w: &Value, length_min: i64, limit: f64, now: DateTime<Utc>) -> Option<WindowSurplus> {
    let reset = parse_time(w.get("resets_at"));
    // Past its reset the stored % and `blocked` belong to the previous window.
    let rolled = reset.is_some_and(|r| now >= r);
    let utilization = w.get("utilization")?.as_f64()?;
    let percent = if rolled { 0.0 } else { utilization };
    let reset = reset.filter(|_| !rolled);
    let length = Duration::minutes(length_min);
    // A `blocked` stamped before this window started is a previous window's.
    let blocked = !rolled
        && w.get("status").and_then(Value::as_str) == Some("blocked")
        && match (parse_time(w.get("status_at")), reset) {
            (Some(at), Some(r)) => at >= r - length,
            _ => true,
        };
    // Rounded as the guardrail rounds, so "full" means the same in both.
    let exhausted = blocked || percent.round() >= limit;
    let share = reset
        .map(|r| (r - now).num_milliseconds() as f64 / length.num_milliseconds() as f64)
        .unwrap_or(1.0)
        .clamp(MIN_TIME_SHARE, 1.0);
    let left = if exhausted { 0.0 } else { (limit - percent).max(0.0) / 100.0 };
    Some(WindowSurplus { percent, surplus: (left / share).min(MAX_SURPLUS), exhausted })
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct AccountScore {
    /// The smallest surplus over the windows with a %; untouched = min(limits) / 100.
    pub score: f64,
    /// 5h surplus + tightest weekly surplus, a missing one counting 1.0 (tie-break).
    pub room: f64,
    pub exhausted: bool,
    /// 5h %, else the tightest weekly %, else 0 (rounded, as the usage chip).
    pub load_percent: f64,
    /// The snapshot's capture time (`None`: no snapshot or no readable stamp).
    /// A fresh snapshot with no usable window is still fresh: probing it again
    /// would not yield a window either.
    pub captured_at: Option<DateTime<Utc>>,
}

pub(super) fn account_score(snapshot: Option<&Value>, limits: Limits, now: DateTime<Utc>) -> AccountScore {
    let usable = snapshot.filter(|s| s.get("rate_limits_available").and_then(Value::as_bool) == Some(true));
    let mut five: Option<WindowSurplus> = None;
    let mut weekly: Vec<WindowSurplus> = Vec::new();
    for (key, length, is_weekly) in WINDOWS {
        let limit = if is_weekly { limits.week } else { limits.five_hour };
        let Some(w) = usable.and_then(|s| s.get("windows")?.get(key)).and_then(|w| window_surplus(w, length, limit, now)) else {
            continue;
        };
        if is_weekly {
            weekly.push(w);
        } else {
            five = Some(w);
        }
    }
    // `min_by` keeps the first of equal minima: `seven_day` before the per-model ones.
    let week = weekly.iter().copied().min_by(|a, b| a.surplus.total_cmp(&b.surplus));
    let windows: Vec<WindowSurplus> = five.into_iter().chain(weekly.iter().copied()).collect();
    AccountScore {
        score: windows
            .iter()
            .map(|w| w.surplus)
            .min_by(f64::total_cmp)
            .unwrap_or(limits.five_hour.min(limits.week) / 100.0),
        room: five.map_or(1.0, |w| w.surplus) + week.map_or(1.0, |w| w.surplus),
        exhausted: windows.iter().any(|w| w.exhausted),
        load_percent: five.or(week).map_or(0.0, |w| w.percent.round()),
        captured_at: snapshot.and_then(|s| parse_time(s.get("captured_at"))),
    }
}

/// True when the numbers are missing or older than [`TARGET_MAX_AGE_MINUTES`].
pub(super) fn is_stale(captured_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    captured_at.is_none_or(|at| now.signed_duration_since(at) > Duration::minutes(TARGET_MAX_AGE_MINUTES))
}

#[cfg(test)]
#[path = "score_tests.rs"]
mod tests;
