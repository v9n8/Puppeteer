use super::*;

fn snapshot(five_hour: serde_json::Value, captured_at: &str) -> serde_json::Value {
    serde_json::json!({
        "captured_at": captured_at,
        "rate_limits_available": true,
        "windows": { "five_hour": five_hour },
    })
}

#[test]
fn fresh_utilization_is_not_stale() {
    let now = Utc::now().to_rfc3339();
    let future = (Utc::now() + Duration::hours(2)).to_rfc3339();
    let snap = snapshot(
        serde_json::json!({ "utilization": 42.0, "resets_at": future, "status": "allowed" }),
        &now,
    );
    let v = plan_window_by_key("five_hour", &snap, 120).expect("plan window");
    assert_eq!(v.utilization.round() as i64, 42);
    assert!(!v.is_stale);
    assert!(!v.rolled_over);
    assert_eq!(v.status.as_deref(), Some("allowed"));
}

#[test]
fn old_snapshot_is_stale() {
    let old = (Utc::now() - Duration::minutes(30)).to_rfc3339();
    let future = (Utc::now() + Duration::hours(2)).to_rfc3339();
    let snap = snapshot(
        serde_json::json!({ "utilization": 10.0, "resets_at": future }),
        &old,
    );
    let v = plan_window_by_key("five_hour", &snap, 120).expect("plan window");
    assert!(v.is_stale);
}

#[test]
fn past_reset_rolls_over_to_zero() {
    let now = Utc::now().to_rfc3339();
    let past = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    let snap = snapshot(
        serde_json::json!({ "utilization": 88.0, "resets_at": past }),
        &now,
    );
    let v = plan_window_by_key("five_hour", &snap, 120).expect("plan window");
    assert!(v.rolled_over);
    assert_eq!(v.utilization.round() as i64, 0);
}

#[test]
fn missing_utilization_without_rollover_yields_no_verdict() {
    let now = Utc::now().to_rfc3339();
    let future = (Utc::now() + Duration::hours(2)).to_rfc3339();
    // Only a rate_limit_event landed (status/reset but no %): no plan verdict.
    let snap = snapshot(
        serde_json::json!({ "utilization": null, "resets_at": future, "status": "allowed" }),
        &now,
    );
    assert!(plan_window_by_key("five_hour", &snap, 120).is_none());
}

#[test]
fn weekly_window_picks_highest_utilization() {
    let now = Utc::now().to_rfc3339();
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snap = serde_json::json!({
        "captured_at": now,
        "rate_limits_available": true,
        "windows": {
            "seven_day": { "utilization": 38.0, "resets_at": future },
            "seven_day_opus": { "utilization": 71.0, "resets_at": future },
        },
    });
    let v = weekly_window(&snap, 120, true).expect("weekly window");
    assert_eq!(v.utilization.round() as i64, 71);
}

fn two_windows(five_hour: f64, week: f64) -> serde_json::Value {
    let now = Utc::now().to_rfc3339();
    let future = (Utc::now() + Duration::hours(2)).to_rfc3339();
    serde_json::json!({
        "captured_at": now,
        "rate_limits_available": true,
        "windows": {
            "five_hour": { "utilization": five_hour, "resets_at": future },
            "seven_day": { "utilization": week, "resets_at": future },
        },
    })
}

fn periods(windows: &[QuotaWarnWindow]) -> Vec<(&str, i64)> {
    windows.iter().map(|w| (w.period.as_str(), w.percent)).collect()
}

#[test]
fn quota_warn_only_for_windows_at_or_past_the_threshold() {
    let snap = two_windows(79.0, 85.0);
    assert_eq!(periods(&quota_warn_windows(&snap, 120, 80)), vec![("week", 85)]);
    assert_eq!(periods(&quota_warn_windows(&snap, 120, 79)), vec![("5h", 79), ("week", 85)], "equal counts");
    assert!(quota_warn_windows(&snap, 120, 90).is_empty());
}

#[test]
fn quota_warn_empty_or_zero_is_off() {
    let snap = two_windows(99.0, 99.0);
    for value in ["", "  ", "0", "abc"] {
        let warn = parse_quota_warn_percent(value);
        assert_eq!(warn, 0, "{value:?}");
        assert!(quota_warn_windows(&snap, 120, warn).is_empty(), "{value:?}");
    }
    assert_eq!(parse_quota_warn_percent(" 75 "), 75);
}

#[test]
fn quota_warn_skips_a_rolled_over_window() {
    let now = Utc::now().to_rfc3339();
    let past = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    let snap = snapshot(serde_json::json!({ "utilization": 95.0, "resets_at": past }), &now);
    assert!(quota_warn_windows(&snap, 120, 50).is_empty());
}

#[test]
fn badge_status_reports_quota_warn_without_touching_is_over() {
    let snap = two_windows(85.0, 10.0).to_string();
    let status = plan_display_status(Some(&snap), 120, 80);
    assert!(status.is_quota_warn);
    assert_eq!(periods(&status.quota_warn_windows), vec![("5h", 85)]);
    assert!(!status.is_over);

    let off = plan_display_status(Some(&snap), 120, 0);
    assert!(!off.is_quota_warn && off.quota_warn_windows.is_empty());
    assert_eq!((off.is_warning, off.is_over), (status.is_warning, status.is_over));
}

fn weekly(seven_day: serde_json::Value, opus: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "seven_day": seven_day, "seven_day_opus": opus },
    })
}

/// The server's `blocked` is the binding verdict even when another weekly window shows a higher %.
#[test]
fn weekly_window_prefers_a_blocked_window_over_a_higher_one() {
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snap = weekly(
        serde_json::json!({ "utilization": 60.0, "resets_at": future, "status": "allowed" }),
        serde_json::json!({ "utilization": 40.0, "resets_at": future, "status": "blocked" }),
    );
    let v = weekly_window(&snap, 120, true).expect("weekly window");
    assert_eq!((v.status.as_deref(), v.utilization.round() as i64), (Some("blocked"), 40));
    // Two blocked windows: the higher % wins.
    let both = weekly(
        serde_json::json!({ "utilization": 70.0, "resets_at": future, "status": "blocked" }),
        serde_json::json!({ "utilization": 40.0, "resets_at": future, "status": "blocked" }),
    );
    assert_eq!(weekly_window(&both, 120, true).expect("weekly window").utilization.round() as i64, 70);
}

/// A rolled-over `blocked` predates its reset: it does not outrank a live window.
#[test]
fn weekly_window_ignores_a_rolled_over_block() {
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let past = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    let snap = weekly(
        serde_json::json!({ "utilization": 30.0, "resets_at": future, "status": "allowed" }),
        serde_json::json!({ "utilization": 90.0, "resets_at": past, "status": "blocked" }),
    );
    let v = weekly_window(&snap, 120, true).expect("weekly window");
    assert_eq!((v.status.as_deref(), v.utilization.round() as i64), (Some("allowed"), 30));
}

/// The % warning tier stays on the highest weekly %; the block itself shows through `status`.
#[test]
fn quota_warn_keeps_the_highest_weekly_window() {
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snap = weekly(
        serde_json::json!({ "utilization": 85.0, "resets_at": future, "status": "allowed" }),
        serde_json::json!({ "utilization": 82.0, "resets_at": future, "status": "blocked" }),
    );
    assert_eq!(periods(&quota_warn_windows(&snap, 120, 80)), vec![("week", 85)]);
}
