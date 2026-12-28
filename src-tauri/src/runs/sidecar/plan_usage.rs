//! Plan-usage snapshot helpers for the drain (moved from sidecar.rs, which is over the size cap).
use serde_json::Value;

pub(super) fn empty_plan_usage_snapshot() -> Value {
    serde_json::json!({
        "captured_at": chrono::Utc::now().to_rfc3339(),
        "subscription_type": null,
        "rate_limits_available": false,
        "windows": {
            "five_hour": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day_opus": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
            "seven_day_sonnet": { "utilization": null, "resets_at": null, "status": null, "status_at": null },
        },
    })
}

/// Read the current plan-usage snapshot for `key` from settings, if any.
pub(super) async fn load_plan_usage_snapshot(db_pool: &sqlx::SqlitePool, key: &str) -> Option<Value> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(db_pool)
            .await
            .ok()
            .flatten();
    stored
        .as_deref()
        .and_then(|json| serde_json::from_str::<Value>(json).ok())
}

/// Copy the live `status`/`status_at` per window from a prior snapshot onto a
/// freshly-built one. The `/usage` control response and `system/init` carry
/// `utilization` but no status, while `rate_limit_event`s carry live status —
/// so a `/usage` write must keep the status an event left — except a block
/// the quota was reset in place (`plan_usage_order::reset_in_place`).
pub(super) fn merge_prior_window_status(snapshot: &mut Value, prior: &Option<Value>) {
    let Some(prior_windows) = prior
        .as_ref()
        .and_then(|s| s.get("windows"))
        .and_then(|w| w.as_object())
    else {
        return;
    };
    if let Some(windows) = snapshot.get_mut("windows").and_then(|v| v.as_object_mut()) {
        for (key, win) in windows.iter_mut() {
            // The block belonged to the quota that was reset in place.
            if prior_windows.get(key).is_some_and(|p| crate::runs::plan_usage_order::reset_in_place(p, win)) {
                continue;
            }
            let (Some(obj), Some(prior_win)) = (
                win.as_object_mut(),
                prior_windows.get(key).and_then(|v| v.as_object()),
            ) else {
                continue;
            };
            // A status stamped before this window began belongs to the window
            // that already reset; carrying a stale `blocked` over would block
            // the new window until the next rate_limit_event, which never comes
            // because the budget preflight stops the run first.
            if !status_in_current_window(key, obj, prior_win) {
                continue;
            }
            if let Some(status) = prior_win.get("status") {
                obj.insert("status".to_string(), status.clone());
            }
            if let Some(status_at) = prior_win.get("status_at") {
                obj.insert("status_at".to_string(), status_at.clone());
            }
        }
    }
}

/// Whether the prior status belongs to the window the fresh `resets_at` ends.
/// A status stamped while the prior window still ran, when that window has a
/// different reset (beyond the few seconds each `/usage` read varies by),
/// belongs to that one, even inside the fresh window's span: Anthropic can
/// reset a quota early and start the next window (RT-87). Otherwise it must
/// fall on or after `resets_at - window length`; the start is derived rather
/// than comparing `resets_at` strings. Times that don't parse keep the status.
fn status_in_current_window(
    key: &str,
    fresh: &serde_json::Map<String, Value>,
    prior: &serde_json::Map<String, Value>,
) -> bool {
    let length = match key {
        "five_hour" => chrono::Duration::hours(5),
        k if k.starts_with("seven_day") => chrono::Duration::days(7),
        _ => return true,
    };
    let time = |v: Option<&Value>| {
        v.and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
    };
    let (Some(resets_at), Some(status_at)) = (time(fresh.get("resets_at")), time(prior.get("status_at"))) else {
        return true;
    };
    if let Some(prior_reset) = time(prior.get("resets_at")) {
        let slack = crate::runs::plan_usage_order::SAME_WINDOW_SLACK_SECS;
        let same_window = (resets_at - prior_reset).num_seconds().abs() <= slack;
        if !same_window && status_at < prior_reset {
            return false;
        }
    }
    status_at >= resets_at - length
}

/// Map a raw `rate_limit_event` status string onto our tri-state severity.
pub(crate) fn plan_status_severity(raw: &str) -> &'static str {
    let s = raw.to_ascii_lowercase();
    if s.contains("reject") || s.contains("block") || s.contains("exceed") || s.contains("over_limit")
    {
        "blocked"
    } else if s.contains("warn") || s.contains("approach") || s.contains("near") {
        "warning"
    } else {
        "allowed"
    }
}

pub(crate) fn plan_window_key(raw: &str) -> Option<&'static str> {
    match raw {
        "five_hour" => Some("five_hour"),
        "seven_day" => Some("seven_day"),
        "seven_day_opus" => Some("seven_day_opus"),
        "seven_day_sonnet" => Some("seven_day_sonnet"),
        _ => None,
    }
}

pub(crate) fn plan_reset_to_string(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return Some(s.to_string());
    }
    let raw = value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| value.as_f64().map(|n| n as i64))?;
    let ms = if raw > 1_000_000_000_000 {
        raw
    } else {
        raw * 1000
    };
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339())
}

#[cfg(test)]
mod plan_usage_tests {
    use super::*;

    #[test]
    fn status_severity_mapping() {
        assert_eq!(plan_status_severity("allowed"), "allowed");
        assert_eq!(plan_status_severity("allowed_warning"), "warning");
        assert_eq!(plan_status_severity("approaching_limit"), "warning");
        assert_eq!(plan_status_severity("rejected"), "blocked");
        assert_eq!(plan_status_severity("blocked"), "blocked");
        assert_eq!(plan_status_severity("something_else"), "allowed");
    }

    #[test]
    fn merge_preserves_prior_live_status() {
        // Fresh /usage snapshot has the % but no status yet.
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 12.0, "resets_at": "R", "status": null, "status_at": null },
            }
        });
        // Prior snapshot carries live status from a rate_limit_event. Times that
        // don't parse can't be placed in a window, so the status still merges.
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": null, "resets_at": "R", "status": "warning", "status_at": "T" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        let w = &fresh["windows"]["five_hour"];
        assert_eq!(w["utilization"].as_f64(), Some(12.0)); // % kept
        assert_eq!(w["status"].as_str(), Some("warning")); // live status merged in
        assert_eq!(w["status_at"].as_str(), Some("T"));
    }

    fn five_hour_merge(status_at: &str) -> Value {
        // `/usage` after the window reset: 3% used, new window ends 11:20
        // (so it started 06:20). The fraction of a second differs per read.
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 3.0, "resets_at": "2026-11-20T11:20:00.720190+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 99.0, "resets_at": "2026-11-20T06:20:00.176617+00:00", "status": "blocked", "status_at": status_at },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        fresh["windows"]["five_hour"].clone()
    }

    #[test]
    fn merge_drops_status_from_before_the_window_reset() {
        let w = five_hour_merge("2026-11-20T04:52:02Z");
        assert_eq!(w["utilization"].as_f64(), Some(3.0));
        assert!(w["status"].is_null());
        assert!(w["status_at"].is_null());
    }

    #[test]
    fn merge_keeps_status_from_the_current_window() {
        let w = five_hour_merge("2026-11-20T06:40:00Z");
        assert_eq!(w["status"].as_str(), Some("blocked"));
        assert_eq!(w["status_at"].as_str(), Some("2026-11-20T06:40:00Z"));
    }

    #[test]
    fn merge_drops_status_from_a_window_reset_early() {
        // 2026-12-25: the 5 h window ending 07:30 hit 100% at 07:04:58; Anthropic
        // then reset the quota and the next window ends 12:00 (started 07:00).
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 0.0, "resets_at": "2026-12-25T12:00:00+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 100.0, "resets_at": "2026-12-25T07:30:00+00:00", "status": "blocked", "status_at": "2026-12-25T07:04:58.029575+00:00" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        let w = &fresh["windows"]["five_hour"];
        assert!(w["status"].is_null());
        assert!(w["status_at"].is_null());
    }

    #[test]
    fn merge_keeps_status_for_the_same_reset_read_a_moment_off() {
        let mut fresh = serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 99.0, "resets_at": "2026-12-25T07:29:59.982349+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                "five_hour": { "utilization": 100.0, "resets_at": "2026-12-25T07:30:00+00:00", "status": "blocked", "status_at": "2026-12-25T07:04:58Z" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        assert_eq!(fresh["windows"]["five_hour"]["status"].as_str(), Some("blocked"));
    }

    #[test]
    fn merge_drops_a_block_the_quota_was_reset_in_place() {
        // 2026-12-25: the week hit its limit, then Anthropic reset the quota
        // and kept the week's reset; `/usage` reads it at 0%.
        let merge = |percent: f64| {
            let mut fresh = serde_json::json!({
                "windows": {
                    "seven_day": { "utilization": percent, "resets_at": "2026-12-30T11:00:00+00:00", "status": null, "status_at": null },
                    "seven_day_opus": { "utilization": percent, "resets_at": "2026-12-30T11:00:00+00:00", "status": null, "status_at": null },
                }
            });
            let blocked = serde_json::json!({ "utilization": 100.0, "resets_at": "2026-12-30T11:00:00+00:00", "status": "blocked", "status_at": "2026-12-25T07:04:58Z" });
            let prior = Some(serde_json::json!({ "windows": { "seven_day": blocked, "seven_day_opus": blocked } }));
            merge_prior_window_status(&mut fresh, &prior);
            fresh["windows"].clone()
        };
        let reset = merge(0.0);
        for key in ["seven_day", "seven_day_opus"] {
            assert_eq!(reset[key]["utilization"].as_f64(), Some(0.0));
            assert!(reset[key]["status"].is_null(), "{key}");
            assert!(reset[key]["status_at"].is_null(), "{key}");
        }
        // A few % lower is a late answer: the block stays.
        let late = merge(95.0);
        assert_eq!(late["seven_day"]["status"].as_str(), Some("blocked"));
        assert_eq!(late["seven_day_opus"]["status_at"].as_str(), Some("2026-12-25T07:04:58Z"));
    }

    #[test]
    fn merge_measures_weekly_windows_in_days() {
        let mut fresh = serde_json::json!({
            "windows": {
                "seven_day": { "utilization": 40.0, "resets_at": "2026-11-25T00:00:00+00:00", "status": null, "status_at": null },
                "seven_day_opus": { "utilization": 1.0, "resets_at": "2026-11-25T00:00:00+00:00", "status": null, "status_at": null },
            }
        });
        let prior = Some(serde_json::json!({
            "windows": {
                // Two days into the window that started 11-18: still this window.
                "seven_day": { "status": "warning", "status_at": "2026-11-20T00:00:00Z" },
                // Stamped before 11-18: the window that already reset.
                "seven_day_opus": { "status": "blocked", "status_at": "2026-11-17T23:00:00Z" },
            }
        }));
        merge_prior_window_status(&mut fresh, &prior);
        assert_eq!(fresh["windows"]["seven_day"]["status"].as_str(), Some("warning"));
        assert!(fresh["windows"]["seven_day_opus"]["status"].is_null());
    }

    #[test]
    fn merge_is_noop_without_prior() {
        let mut fresh = serde_json::json!({
            "windows": { "five_hour": { "utilization": 5.0, "status": null } }
        });
        merge_prior_window_status(&mut fresh, &None);
        assert_eq!(fresh["windows"]["five_hour"]["utilization"].as_f64(), Some(5.0));
    }
}
