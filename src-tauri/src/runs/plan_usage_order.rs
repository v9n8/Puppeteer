//! RT-15 (#15): a Claude plan-usage snapshot is only replaced by a newer one.
//!
//! Two writer families fill the same `plan_usage[:<account>]` key: the idle
//! probe (`stats::refresh_plan_usage`) and live runs (`_puppeteer_usage`, the
//! `system/init` rate limits). Each used to write last-wins, stamped with the
//! time it wrote, so a slow read finishing late put an older % back. Each
//! snapshot now carries `fetched_at` — when its numbers were asked for — and a
//! write whose numbers were asked for before the stored ones is dropped. Every
//! decision is logged at debug (source, run / probe, 5 h %) so the next stale
//! number can be traced.
//!
//! RT-31: within one window the % only grows, yet `/usage` can answer with a %
//! hours old. So per window, a stored % is kept over a lower one for the same
//! reset, and over any from an earlier reset (an older window). An override
//! is logged at info with both numbers: it is the one decision that loses the
//! server's value.
//!
//! RT-62: a `rate_limit_event`'s `unifiedWindows` is the server's live % and
//! skips this: Anthropic can reset a quota without moving the reset.
//!
//! RT-87: so can a `/usage` read, and its numbers come as one answer. A read
//! with a window reset later than stored is newer as a whole and lands, a
//! lower % with an unmoved reset included; one with a window reset earlier
//! is an old answer as a whole and keeps every stored window.
//!
//! AG-31: a stored `blocked` window is the one exception to RT-31. A read of
//! its own reset at under half the stored % is a quota reset in place, not a
//! late answer (those are a few % lower; a reset drops near 0): the read lands
//! and the block goes, in `merge_prior_window_status` and here alike, logged at
//! info. Otherwise a `budget_week_percent` user stays refused until the week ends.

use chrono::{DateTime, Utc};
use serde_json::Value;

/// Who produced a snapshot, and when its numbers were asked for.
pub struct Origin<'a> {
    /// `run` (a live session's `/usage`), `run_init` (its `system/init`),
    /// `run_event` (its `rate_limit_event`) or `probe`.
    pub source: &'static str,
    /// The run id, or the probed account.
    pub id: Option<&'a str>,
    pub fetched_at: DateTime<Utc>,
}

impl<'a> Origin<'a> {
    /// Numbers that arrived just now (a live session's event).
    pub fn now(source: &'static str, id: Option<&'a str>) -> Self {
        Origin { source, id, fetched_at: Utc::now() }
    }
}

/// When the stored snapshot's numbers were asked for: its `fetched_at`, else
/// (written before RT-15) its `captured_at`.
fn fetched_at(snapshot: &Value) -> Option<DateTime<Utc>> {
    let field = |k: &str| {
        snapshot
            .get(k)
            .and_then(Value::as_str)
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&Utc))
    };
    field("fetched_at").or_else(|| field("captured_at"))
}

/// The stored snapshot holds numbers asked for after `origin`'s.
pub fn superseded(prior: Option<&Value>, origin: &Origin<'_>) -> bool {
    prior.and_then(fetched_at).is_some_and(|stored| stored > origin.fetched_at)
}

fn five_hour_percent(snapshot: &Value) -> Option<f64> {
    snapshot.pointer("/windows/five_hour/utilization").and_then(Value::as_f64)
}

/// Resets this close are one window: `/usage` stamps it a fraction of a second
/// off the events' whole second, on either side (`07:00:00.465069+00:00` or
/// `06:59:59.982349+00:00` vs `07:00:00`), so cutting to the minute can put
/// the same window a minute early. Real windows are hours apart.
pub(crate) const SAME_WINDOW_SLACK_SECS: i64 = 300;

/// A window's reset, in epoch seconds.
fn reset_secs(window: &Value) -> Option<i64> {
    let reset = window.get("resets_at").and_then(Value::as_str)?;
    Some(DateTime::parse_from_rfc3339(reset).ok()?.timestamp())
}

/// Both windows end at one reset, give or take a read's slack.
fn same_reset(a: &Value, b: &Value) -> bool {
    matches!((reset_secs(a), reset_secs(b)), (Some(a), Some(b)) if (a - b).abs() <= SAME_WINDOW_SLACK_SECS)
}

/// A read of a stored `blocked` window's own reset at under half its %:
/// Anthropic reset the quota in place, so neither the block nor the stored %
/// holds any more. A late answer is a few % lower; a reset drops near 0. A
/// block stored without a % (an event without `unifiedWindows`) counts as
/// full: a block means the quota ran out, so a read under 50 is a reset, while
/// a late answer for a real block reads high. A missing fresh % is never one.
pub(crate) fn reset_in_place(stored: &Value, fresh: &Value) -> bool {
    let percent = |w: &Value| w.get("utilization").and_then(Value::as_f64);
    let blocked = stored.get("status").and_then(Value::as_str) == Some("blocked");
    let halved = matches!((percent(stored).unwrap_or(100.0), percent(fresh)), (old, Some(new)) if new < old / 2.0);
    blocked && halved && same_reset(stored, fresh)
}

/// A window whose block a read lifted (`reset_in_place`): both numbers; the stored one may be null.
#[derive(serde::Serialize)]
struct ResetInPlace {
    window: String,
    stored_percent: Option<f64>,
    fresh_percent: f64,
}

/// A window whose fresh read the guard replaced: what the server said, what was kept.
#[derive(serde::Serialize)]
struct Kept {
    window: String,
    fresh_percent: Option<f64>,
    fresh_reset: String,
    stored_percent: f64,
    stored_reset: String,
}

/// Where a fresh read stands against the stored snapshot, judged on every
/// window both give a reset for.
#[derive(Clone, Copy, PartialEq)]
enum ReadAge {
    /// Some window resets earlier than stored: an answer from before it.
    Older,
    /// None earlier, some later: an answer from after it.
    Newer,
    /// Every window the stored one.
    Same,
}

fn read_age(fresh: &serde_json::Map<String, Value>, prior: &serde_json::Map<String, Value>) -> ReadAge {
    let mut newer = false;
    for (key, window) in fresh {
        let Some(stored) = prior.get(key) else {
            continue;
        };
        let (Some(stored_reset), Some(fresh_reset)) = (reset_secs(stored), reset_secs(window)) else {
            continue;
        };
        if fresh_reset < stored_reset - SAME_WINDOW_SLACK_SECS {
            return ReadAge::Older;
        }
        newer |= fresh_reset > stored_reset + SAME_WINDOW_SLACK_SECS;
    }
    if newer { ReadAge::Newer } else { ReadAge::Same }
}

/// Put the stored window (%, reset, status) back where `snapshot` is stale:
/// every stored window when the read is older, a lower % when it reads the
/// same windows; nothing when it is newer. Returns the replaced windows that
/// had a stored %.
fn keep_stored_percent(snapshot: &mut Value, prior: Option<&Value>) -> Vec<Kept> {
    let Some(prior_windows) = prior.and_then(|p| p.get("windows")).and_then(Value::as_object) else {
        return Vec::new();
    };
    let Some(windows) = snapshot.get_mut("windows").and_then(Value::as_object_mut) else {
        return Vec::new();
    };
    let age = read_age(windows, prior_windows);
    if age == ReadAge::Newer {
        return Vec::new();
    }
    let mut kept = Vec::new();
    for (key, fresh) in windows.iter_mut() {
        let Some(stored) = prior_windows.get(key) else {
            continue;
        };
        let stored_percent = stored.get("utilization").and_then(Value::as_f64);
        let fresh_percent = fresh.get("utilization").and_then(Value::as_f64);
        let same_window = same_reset(stored, fresh);
        let stale = match (age, stored_percent) {
            // An old answer: the stored window stands, whatever it holds.
            (ReadAge::Older, _) => true,
            // Same: a window with both resets is the stored one, unless its
            // quota was reset in place.
            (_, Some(old)) => same_window && fresh_percent.is_none_or(|p| p < old) && !reset_in_place(stored, fresh),
            (_, None) => false,
        };
        if !stale {
            continue;
        }
        let reset_text = |w: &Value| w["resets_at"].as_str().unwrap_or_default().to_owned();
        let fresh_reset = reset_text(fresh);
        let fresh_said = fresh_percent.is_some() || reset_secs(fresh).is_some();
        for field in ["utilization", "resets_at", "status", "status_at"] {
            fresh[field] = stored.get(field).cloned().unwrap_or(Value::Null);
        }
        // Log only what lost a server value: a stored % over a different one.
        let lost = |p: &f64| fresh_said && (!same_window || fresh_percent != Some(*p));
        if let Some(stored_percent) = stored_percent.filter(lost) {
            kept.push(Kept { window: key.clone(), fresh_percent, fresh_reset, stored_percent, stored_reset: reset_text(stored) });
        }
    }
    kept
}

/// The windows of the snapshot about to be stored whose block a read lifted.
/// Judged after `keep_stored_percent`: an old answer had every window put
/// back, so it has none.
fn resets_in_place(snapshot: &Value, prior: Option<&Value>) -> Vec<ResetInPlace> {
    let (Some(windows), Some(prior_windows)) = (
        snapshot.get("windows").and_then(Value::as_object),
        prior.and_then(|p| p.get("windows")).and_then(Value::as_object),
    ) else {
        return Vec::new();
    };
    windows
        .iter()
        .filter_map(|(key, fresh)| {
            let stored = prior_windows.get(key).filter(|stored| reset_in_place(stored, fresh))?;
            Some(ResetInPlace {
                window: key.clone(),
                stored_percent: stored["utilization"].as_f64(),
                fresh_percent: fresh["utilization"].as_f64()?,
            })
        })
        .collect()
}

/// Write `snapshot` under `key` unless `prior` is newer; true when written.
pub async fn write(
    db: &sqlx::SqlitePool,
    key: &str,
    snapshot: Value,
    prior: Option<&Value>,
    origin: &Origin<'_>,
) -> bool {
    store(db, key, snapshot, prior, origin, true).await
}

/// `write` for a `rate_limit_event`'s `unifiedWindows`: the server's live %
/// for the request just made, so it is never stale and a lower one is stored —
/// a quota reset can keep the window's reset time.
pub async fn write_live(
    db: &sqlx::SqlitePool,
    key: &str,
    snapshot: Value,
    prior: Option<&Value>,
    origin: &Origin<'_>,
) -> bool {
    store(db, key, snapshot, prior, origin, false).await
}

async fn store(
    db: &sqlx::SqlitePool,
    key: &str,
    mut snapshot: Value,
    prior: Option<&Value>,
    origin: &Origin<'_>,
    keep_stored: bool,
) -> bool {
    if superseded(prior, origin) {
        tracing::debug!(
            event = "plan_usage_skipped_older",
            key = %key,
            source = origin.source,
            id = origin.id.unwrap_or(""),
            fetched_at = %origin.fetched_at.to_rfc3339(),
            five_hour = ?five_hour_percent(&snapshot),
            stored_five_hour = ?prior.and_then(five_hour_percent),
        );
        return false;
    }
    let kept = if keep_stored { keep_stored_percent(&mut snapshot, prior) } else { Vec::new() };
    if !kept.is_empty() {
        tracing::info!(
            event = "plan_usage_kept_stored_percent",
            key = %key,
            source = origin.source,
            id = origin.id.unwrap_or(""),
            fetched_at = %origin.fetched_at.to_rfc3339(),
            windows = %serde_json::json!(kept),
        );
    }
    let resets = if keep_stored { resets_in_place(&snapshot, prior) } else { Vec::new() };
    if !resets.is_empty() {
        tracing::info!(
            event = "plan_usage_reset_in_place",
            key = %key,
            source = origin.source,
            id = origin.id.unwrap_or(""),
            fetched_at = %origin.fetched_at.to_rfc3339(),
            windows = %serde_json::json!(resets),
        );
    }
    snapshot["fetched_at"] = Value::String(origin.fetched_at.to_rfc3339());
    let written = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(snapshot.to_string())
        .execute(db)
        .await
        .is_ok();
    tracing::debug!(
        event = "plan_usage_written",
        key = %key,
        source = origin.source,
        id = origin.id.unwrap_or(""),
        fetched_at = %origin.fetched_at.to_rfc3339(),
        five_hour = ?five_hour_percent(&snapshot),
        written,
    );
    if written {
        // A run source's id is its run; a probe's is the probed account.
        let run_id = origin.id.filter(|_| origin.source.starts_with("run"));
        crate::runs::plan_usage_samples::record(db, key, &snapshot, origin.source, run_id, origin.fetched_at).await;
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log_capture::{Guard, Lines};
    use crate::runs::sidecar::{persist_plan_init_rate_limits, persist_plan_rate_limit_event, persist_plan_usage};
    use serde_json::json;

    async fn db() -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    fn usage(five_hour: f64) -> Value {
        json!({
            "rate_limits_available": true,
            "rate_limits": { "five_hour": { "utilization": five_hour, "resets_at": "2026-11-20T10:00:00Z" } },
        })
    }

    fn init(five_hour: f64) -> Value {
        json!({
            "type": "system", "subtype": "init",
            "rate_limits": { "five_hour": { "utilization": five_hour } },
        })
    }

    async fn stored(db: &sqlx::SqlitePool) -> Option<f64> {
        let raw: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'plan_usage'").fetch_one(db).await.unwrap();
        five_hour_percent(&serde_json::from_str(&raw).unwrap())
    }

    #[tokio::test]
    async fn a_read_asked_for_before_the_stored_one_never_replaces_it() {
        let db = db().await;
        let t0 = Utc::now() - chrono::Duration::seconds(10);
        let t1 = t0 + chrono::Duration::seconds(5);
        let probe = Origin { source: "probe", id: None, fetched_at: t0 };
        let run = Origin { source: "run", id: Some("r1"), fetched_at: t1 };

        // The run's newer read lands first; the probe started earlier and
        // finishes late with an older number.
        assert!(persist_plan_usage(&db, "plan_usage", &usage(40.0), &run).await);
        assert!(!persist_plan_usage(&db, "plan_usage", &usage(34.0), &probe).await);
        assert_eq!(stored(&db).await, Some(40.0));
        assert!(!persist_plan_init_rate_limits(&db, "plan_usage", &init(34.0), &probe).await);
        assert_eq!(stored(&db).await, Some(40.0));

        // A newer read still replaces it, from either writer.
        let later = Origin { source: "run_init", id: Some("r2"), fetched_at: t1 + chrono::Duration::seconds(1) };
        assert!(persist_plan_init_rate_limits(&db, "plan_usage", &init(41.0), &later).await);
        assert_eq!(stored(&db).await, Some(41.0));
        // Same instant: not older, written.
        assert!(persist_plan_usage(&db, "plan_usage", &usage(42.0), &later).await);
        assert_eq!(stored(&db).await, Some(42.0));
    }

    // The 5 h window ending 2026-11-23T07:00:00Z, as events and `/usage` write it.
    const RESET_EPOCH: i64 = 1_795_417_200;
    const RESET_USAGE: &str = "2026-11-23T07:00:00.465069+00:00";

    fn usage_at(five_hour: f64, resets_at: &str) -> Value {
        json!({
            "rate_limits_available": true,
            "rate_limits": { "five_hour": { "utilization": five_hour, "resets_at": resets_at } },
        })
    }

    fn event(unified: Option<Value>) -> Value {
        let mut info = json!({ "status": "allowed", "resetsAt": RESET_EPOCH, "rateLimitType": "five_hour" });
        if let Some(unified) = unified {
            info["unifiedWindows"] = unified;
        }
        json!({ "type": "rate_limit_event", "rate_limit_info": info })
    }

    fn live_event(five_hour: f64) -> Value {
        event(Some(json!({
            "five_hour": { "utilization": five_hour, "resetsAt": RESET_EPOCH, "status": "allowed" },
            "seven_day": { "utilization": 0.39, "resetsAt": 1_795_435_200, "status": "allowed" },
        })))
    }

    async fn snapshot(db: &sqlx::SqlitePool) -> Value {
        let raw: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'plan_usage'").fetch_one(db).await.unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn reset(epoch: i64) -> Value {
        json!(DateTime::<Utc>::from_timestamp(epoch, 0).unwrap().to_rfc3339())
    }

    #[tokio::test]
    async fn a_rate_limit_event_stores_each_windows_live_percent() {
        let db = db().await;
        let origin = Origin::now("run_event", Some("r1"));
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.62), &origin).await);
        let s = snapshot(&db).await;
        assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(62.0)));
        assert_eq!(s.pointer("/windows/five_hour/resets_at"), Some(&reset(RESET_EPOCH)));
        assert_eq!(s.pointer("/windows/five_hour/status"), Some(&json!("allowed")));
        assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(39.0)));
        assert_eq!(s.pointer("/windows/seven_day/resets_at"), Some(&reset(1_795_435_200)));
        assert_eq!(s["fetched_at"], json!(origin.fetched_at.to_rfc3339()));
        assert_eq!(s["rate_limits_available"], json!(true));
    }

    #[tokio::test]
    async fn a_lower_percent_for_the_same_window_keeps_the_stored_one() {
        let db = db().await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.62), &Origin::now("run_event", Some("r1"))).await);
        // `/usage` at turn end still answers the 11% it read hours ago.
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(11.0, RESET_USAGE), &Origin::now("run", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(62.0));
        // ...and so does one about the window before.
        let older = usage_at(80.0, "2026-11-23T02:00:00.1+00:00");
        assert!(persist_plan_usage(&db, "plan_usage", &older, &Origin::now("run", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(62.0));
        assert_eq!(snapshot(&db).await.pointer("/windows/five_hour/resets_at"), Some(&reset(RESET_EPOCH)));
        // A higher % for the same window still lands.
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(64.0, RESET_USAGE), &Origin::now("run", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(64.0));
    }

    #[tokio::test]
    async fn a_new_window_takes_its_lower_percent() {
        let db = db().await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.62), &Origin::now("run_event", Some("r1"))).await);
        let next = usage_at(3.0, "2026-11-23T12:00:00.2+00:00");
        assert!(persist_plan_usage(&db, "plan_usage", &next, &Origin::now("probe", None)).await);
        assert_eq!(stored(&db).await, Some(3.0));
    }

    #[tokio::test]
    async fn a_usage_reset_just_before_the_events_second_is_the_same_window() {
        let db = db().await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.43), &Origin::now("run_event", Some("r1"))).await);
        // 2026-12-09: `/usage` stamped the window a minute early once cut to the minute.
        let early = "2026-11-23T06:59:59.982349+00:00";
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(46.0, early), &Origin::now("probe", None)).await);
        assert_eq!(stored(&db).await, Some(46.0));
        // A lower % for that window still keeps the stored one.
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(40.0, early), &Origin::now("probe", None)).await);
        assert_eq!(stored(&db).await, Some(46.0));
    }

    #[tokio::test]
    async fn an_event_without_unified_windows_only_moves_status_and_reset() {
        let db = db().await;
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(40.0, RESET_USAGE), &Origin::now("run", Some("r1"))).await);
        let before = snapshot(&db).await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &event(None), &Origin::now("run_event", Some("r1"))).await);
        let after = snapshot(&db).await;
        assert_eq!(after.pointer("/windows/five_hour/utilization"), Some(&json!(40.0)));
        assert_eq!(after.pointer("/windows/five_hour/resets_at"), Some(&reset(RESET_EPOCH)));
        assert_eq!(after.pointer("/windows/five_hour/status"), Some(&json!("allowed")));
        assert_eq!(after["captured_at"], before["captured_at"]);
        assert_eq!(after["fetched_at"], before["fetched_at"]);
    }

    #[test]
    fn a_snapshot_from_before_rt15_is_dated_by_its_capture() {
        let t = Utc::now();
        let old = json!({ "captured_at": (t + chrono::Duration::seconds(1)).to_rfc3339() });
        let origin = Origin { source: "probe", id: None, fetched_at: t };
        assert!(superseded(Some(&old), &origin));
        assert!(!superseded(Some(&json!({})), &origin));
        assert!(!superseded(None, &origin));
    }

    // The week ending 2026-12-29T00:00:00Z, as events and `/usage` write it.
    const WEEK_RESET_EPOCH: i64 = 1_798_502_400;
    const WEEK_RESET_USAGE: &str = "2026-12-29T00:00:00+00:00";

    fn week_usage(seven_day: f64) -> Value {
        json!({
            "rate_limits_available": true,
            "rate_limits": { "seven_day": { "utilization": seven_day, "resets_at": WEEK_RESET_USAGE } },
        })
    }

    fn week_event(seven_day: f64) -> Value {
        event(Some(json!({
            "seven_day": { "utilization": seven_day, "resetsAt": WEEK_RESET_EPOCH, "status": "allowed" },
        })))
    }

    #[tokio::test]
    async fn a_live_event_after_a_quota_reset_lowers_the_stored_percent() {
        let db = db().await;
        assert!(persist_plan_usage(&db, "plan_usage", &week_usage(99.0), &Origin::now("probe", None)).await);
        // 2026-12-23: Anthropic reset the weekly quota; the reset time did not move.
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &week_event(0.0), &Origin::now("run_event", Some("r1"))).await);
        let s = snapshot(&db).await;
        assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(0.0)));
        assert_eq!(s.pointer("/windows/seven_day/resets_at"), Some(&reset(WEEK_RESET_EPOCH)));
    }

    // 2026-12-25: Anthropic reset every quota at ~07:05 UTC; the week kept its reset.
    const DEC25_WEEK: &str = "2026-12-30T11:00:00+00:00";
    const DEC25_NEW_5H: &str = "2026-12-25T12:00:00+00:00";

    fn at(t: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&Utc)
    }

    fn read_at(five_hour: f64, five_hour_reset: &str, seven_day: f64) -> Value {
        json!({
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": { "utilization": five_hour, "resets_at": five_hour_reset },
                "seven_day": { "utilization": seven_day, "resets_at": DEC25_WEEK },
            },
        })
    }

    #[tokio::test]
    async fn a_quota_reset_that_keeps_the_weeks_reset_lands_from_a_newer_read() {
        let db = db().await;
        // Stored: the old 5 h window at its limit, as the live event left it.
        let blocked = json!({
            "fetched_at": "2026-12-25T07:04:58.670721+00:00",
            "rate_limits_available": true,
            "windows": {
                "five_hour": { "utilization": 100.0, "resets_at": "2026-12-25T07:30:00+00:00", "status": "blocked", "status_at": "2026-12-25T07:04:58.029575+00:00" },
                "seven_day": { "utilization": 52.0, "resets_at": DEC25_WEEK, "status": "allowed", "status_at": "2026-12-25T07:04:58.029575+00:00" },
            },
        });
        sqlx::query("INSERT INTO settings (key, value) VALUES ('plan_usage', ?)").bind(blocked.to_string()).execute(&db).await.unwrap();
        let probe = |t: &str| Origin { source: "probe", id: None, fetched_at: at(t) };
        let assert_after_reset = |s: &Value, five_hour: f64| {
            assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(five_hour)), "{s}");
            assert_eq!(s.pointer("/windows/five_hour/resets_at"), Some(&json!(DEC25_NEW_5H)), "{s}");
            assert_eq!(s.pointer("/windows/five_hour/status"), Some(&Value::Null), "{s}");
            assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(0.0)), "{s}");
            assert_eq!(s.pointer("/windows/seven_day/resets_at"), Some(&json!(DEC25_WEEK)), "{s}");
        };

        // After the reset: a new 5 h window, and the week at 0% with its reset unmoved.
        let fresh = read_at(0.0, DEC25_NEW_5H, 0.0);
        assert!(persist_plan_usage(&db, "plan_usage", &fresh, &probe("2026-12-25T07:06:21Z")).await);
        assert_after_reset(&snapshot(&db).await, 0.0);

        // `/usage` still answered from before the reset now and then: it puts nothing back.
        let old = read_at(99.0, "2026-12-25T07:30:00+00:00", 52.0);
        assert!(persist_plan_usage(&db, "plan_usage", &old, &probe("2026-12-25T07:06:47Z")).await);
        assert_after_reset(&snapshot(&db).await, 0.0);

        // The new window grows as before.
        let later = read_at(2.0, DEC25_NEW_5H, 0.0);
        assert!(persist_plan_usage(&db, "plan_usage", &later, &probe("2026-12-25T07:09:35Z")).await);
        assert_after_reset(&snapshot(&db).await, 2.0);
    }

    #[tokio::test]
    async fn an_older_read_keeps_every_stored_window_and_its_status() {
        let db = db().await;
        let stored = json!({
            "fetched_at": "2026-12-25T08:00:00+00:00",
            "rate_limits_available": true,
            "windows": {
                "five_hour": { "utilization": 100.0, "resets_at": DEC25_NEW_5H, "status": "blocked", "status_at": "2026-12-25T08:00:00+00:00" },
                "seven_day": { "utilization": 10.0, "resets_at": DEC25_WEEK, "status": "allowed", "status_at": "2026-12-25T08:00:00+00:00" },
            },
        });
        sqlx::query("INSERT INTO settings (key, value) VALUES ('plan_usage', ?)").bind(stored.to_string()).execute(&db).await.unwrap();
        // An answer about the 5 h window before, with a higher weekly %.
        let old = read_at(40.0, "2026-12-25T07:30:00+00:00", 52.0);
        let origin = Origin { source: "probe", id: None, fetched_at: at("2026-12-25T08:01:00Z") };
        assert!(persist_plan_usage(&db, "plan_usage", &old, &origin).await);
        let s = snapshot(&db).await;
        assert_eq!(s["windows"]["five_hour"], stored["windows"]["five_hour"]);
        assert_eq!(s["windows"]["seven_day"], stored["windows"]["seven_day"]);
    }

    #[tokio::test]
    async fn a_live_event_lowers_every_window_it_lists() {
        let db = db().await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.62), &Origin::now("run_event", Some("r1"))).await);
        let lower = event(Some(json!({
            "five_hour": { "utilization": 0.05, "resetsAt": RESET_EPOCH, "status": "allowed" },
            "seven_day": { "utilization": 0.1, "resetsAt": 1_795_435_200, "status": "allowed" },
        })));
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &lower, &Origin::now("run_event", Some("r1"))).await);
        let s = snapshot(&db).await;
        assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(5.0)));
        assert_eq!(s.pointer("/windows/five_hour/resets_at"), Some(&reset(RESET_EPOCH)));
        assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(10.0)));
        assert_eq!(s.pointer("/windows/seven_day/resets_at"), Some(&reset(1_795_435_200)));
        // The idle probe forwards the same events; they are as live.
        let zero = event(Some(json!({ "five_hour": { "utilization": 0.0, "resetsAt": RESET_EPOCH } })));
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &zero, &Origin::now("probe", Some("a1"))).await);
        assert_eq!(stored(&db).await, Some(0.0));
    }

    #[tokio::test]
    async fn an_init_read_still_keeps_the_stored_percent() {
        let db = db().await;
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.62), &Origin::now("run_event", Some("r1"))).await);
        let init_at = |five_hour: f64| {
            json!({
                "type": "system", "subtype": "init",
                "rate_limits": { "five_hour": { "utilization": five_hour, "resets_at": RESET_USAGE } },
            })
        };
        assert!(persist_plan_init_rate_limits(&db, "plan_usage", &init_at(11.0), &Origin::now("run_init", Some("r2"))).await);
        assert_eq!(stored(&db).await, Some(62.0));
        assert!(persist_plan_init_rate_limits(&db, "plan_usage", &init_at(64.0), &Origin::now("run_init", Some("r2"))).await);
        assert_eq!(stored(&db).await, Some(64.0));
    }

    #[tokio::test]
    async fn an_event_asked_for_before_the_stored_read_is_dropped_even_when_lower() {
        let db = db().await;
        let t1 = Utc::now();
        let probe = Origin { source: "probe", id: None, fetched_at: t1 };
        assert!(persist_plan_usage(&db, "plan_usage", &week_usage(99.0), &probe).await);
        let earlier = Origin { source: "run_event", id: Some("r1"), fetched_at: t1 - chrono::Duration::seconds(5) };
        assert!(!persist_plan_rate_limit_event(&db, "plan_usage", &week_event(0.0), &earlier).await);
        let s = snapshot(&db).await;
        assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(99.0)));
        assert_eq!(s["fetched_at"], json!(t1.to_rfc3339()));
    }

    impl Lines {
        fn kept(&self) -> Vec<String> {
            self.text().lines().filter(|l| l.contains("plan_usage_kept_stored_percent")).map(str::to_string).collect()
        }

        /// The other decisions stay at debug, below the file log's `info`.
        fn has_debug_decisions(&self) -> bool {
            let text = self.text();
            text.contains("plan_usage_written") || text.contains("plan_usage_skipped_older")
        }
    }

    /// Every event of this thread at `info` and above until the guard drops,
    /// as the file log keeps them (a tokio test runs on one thread).
    fn capture() -> (Lines, Guard) {
        crate::log_capture::at(tracing::Level::INFO).start()
    }

    async fn seed_62_percent(db: &sqlx::SqlitePool) {
        assert!(persist_plan_rate_limit_event(db, "plan_usage", &live_event(0.62), &Origin::now("run_event", Some("r1"))).await);
    }

    fn stored_reset() -> String {
        reset(RESET_EPOCH).as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn a_kept_percent_is_logged_at_info_with_both_numbers() {
        let db = db().await;
        seed_62_percent(&db).await;
        let (lines, guard) = capture();
        let origin = Origin::now("run", Some("r1"));
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(11.0, RESET_USAGE), &origin).await);
        drop(guard);

        let kept = lines.kept();
        assert_eq!(kept.len(), 1, "{}", lines.text());
        let line = &kept[0];
        for part in [
            r#""window":"five_hour""#,
            r#""fresh_percent":11.0"#,
            RESET_USAGE,
            r#""stored_percent":62.0"#,
            stored_reset().as_str(),
            "key=plan_usage",
            "\"run\"",
            "\"r1\"",
            origin.fetched_at.to_rfc3339().as_str(),
        ] {
            assert!(line.contains(part), "{part} missing from {line}");
        }
        assert!(!line.contains('@'), "{line}");
        assert!(!lines.has_debug_decisions(), "{}", lines.text());
        assert_eq!(stored(&db).await, Some(62.0));
    }

    #[tokio::test]
    async fn a_null_fresh_percent_is_logged_as_null() {
        let db = db().await;
        seed_62_percent(&db).await;
        let (lines, guard) = capture();
        let null = json!({
            "rate_limits_available": true,
            "rate_limits": { "five_hour": { "utilization": null, "resets_at": RESET_USAGE } },
        });
        assert!(persist_plan_usage(&db, "plan_usage", &null, &Origin::now("run", Some("r1"))).await);
        drop(guard);

        let kept = lines.kept();
        assert_eq!(kept.len(), 1, "{}", lines.text());
        for part in [r#""fresh_percent":null"#, RESET_USAGE, r#""stored_percent":62.0"#, stored_reset().as_str()] {
            assert!(kept[0].contains(part), "{part} missing from {}", kept[0]);
        }
        assert_eq!(stored(&db).await, Some(62.0));
    }

    #[tokio::test]
    async fn a_read_about_an_earlier_window_is_logged_with_its_reset() {
        let db = db().await;
        seed_62_percent(&db).await;
        let (lines, guard) = capture();
        let earlier = "2026-11-23T02:00:00.1+00:00";
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(80.0, earlier), &Origin::now("run", Some("r1"))).await);
        drop(guard);

        let kept = lines.kept();
        assert_eq!(kept.len(), 1, "{}", lines.text());
        for part in [r#""fresh_percent":80.0"#, earlier, r#""stored_percent":62.0"#, stored_reset().as_str()] {
            assert!(kept[0].contains(part), "{part} missing from {}", kept[0]);
        }
        assert_eq!(stored(&db).await, Some(62.0));
    }

    #[tokio::test]
    async fn two_kept_windows_share_one_line() {
        let db = db().await;
        seed_62_percent(&db).await;
        let (lines, guard) = capture();
        let both = json!({
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": { "utilization": 11.0, "resets_at": RESET_USAGE },
                "seven_day": { "utilization": 20.0, "resets_at": "2026-11-23T12:00:00+00:00" },
            },
        });
        assert!(persist_plan_usage(&db, "plan_usage", &both, &Origin::now("run", Some("r1"))).await);
        drop(guard);

        let kept = lines.kept();
        assert_eq!(kept.len(), 1, "{}", lines.text());
        let five_hour = format!(
            r#"{{"fresh_percent":11.0,"fresh_reset":"{RESET_USAGE}","stored_percent":62.0,"stored_reset":"{}","window":"five_hour"}}"#,
            stored_reset()
        );
        let seven_day = r#"{"fresh_percent":20.0,"fresh_reset":"2026-11-23T12:00:00+00:00","stored_percent":39.0,"stored_reset":"2026-11-23T12:00:00+00:00","window":"seven_day"}"#;
        for part in [five_hour.as_str(), seven_day] {
            assert!(kept[0].contains(part), "{part} missing from {}", kept[0]);
        }
        let s = snapshot(&db).await;
        assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(62.0)));
        assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(39.0)));
    }

    #[tokio::test]
    async fn a_write_the_guard_lets_through_logs_nothing_at_info() {
        let db = db().await;
        seed_62_percent(&db).await;
        let (lines, guard) = capture();
        // Higher, same window.
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(64.0, RESET_USAGE), &Origin::now("run", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(64.0));
        // Lower, later window.
        let next = usage_at(5.0, "2026-11-23T12:00:00.2+00:00");
        assert!(persist_plan_usage(&db, "plan_usage", &next, &Origin::now("run", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(5.0));
        // Lower, but the server's live %.
        assert!(persist_plan_rate_limit_event(&db, "plan_usage", &live_event(0.01), &Origin::now("run_event", Some("r1"))).await);
        assert_eq!(stored(&db).await, Some(1.0));
        drop(guard);

        assert!(lines.kept().is_empty(), "{}", lines.text());
        assert!(!lines.has_debug_decisions(), "{}", lines.text());
    }

    #[tokio::test]
    async fn a_superseded_write_logs_nothing_at_info() {
        let db = db().await;
        let t1 = Utc::now();
        let probe = Origin { source: "probe", id: None, fetched_at: t1 };
        assert!(persist_plan_usage(&db, "plan_usage", &usage_at(62.0, RESET_USAGE), &probe).await);
        let (lines, guard) = capture();
        let earlier = Origin { source: "probe", id: None, fetched_at: t1 - chrono::Duration::seconds(5) };
        assert!(!persist_plan_usage(&db, "plan_usage", &usage_at(11.0, RESET_USAGE), &earlier).await);
        drop(guard);

        assert!(lines.kept().is_empty(), "{}", lines.text());
        assert!(!lines.has_debug_decisions(), "{}", lines.text());
        assert_eq!(stored(&db).await, Some(62.0));
    }
}

#[cfg(test)]
#[path = "plan_usage_order_reset_tests.rs"]
mod reset_tests;
