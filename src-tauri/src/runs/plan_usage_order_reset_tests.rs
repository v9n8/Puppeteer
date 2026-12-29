//! A stored `blocked` window read at under half its % for the same reset: a
//! quota reset in place lifts the block; every other lower read keeps RT-31.
//! A block stored without a % lifts on a read under 50 for the same reset.
use super::*;
use crate::log_capture::{Guard, Lines};
use crate::runs::sidecar::{persist_plan_init_rate_limits, persist_plan_rate_limit_event, persist_plan_usage};
use serde_json::json;

// 2026-12-25: the week hit its limit; Anthropic reset the quota and kept the week's reset.
const WEEK: &str = "2026-12-30T11:00:00+00:00";
const OLD_5H: &str = "2026-12-25T07:30:00+00:00";
const NEW_5H: &str = "2026-12-25T12:00:00+00:00";
const STATUS_AT: &str = "2026-12-25T07:04:58Z";
const STORED_AT: &str = "2026-12-25T07:04:58.670721+00:00";
const READ_AT: &str = "2026-12-25T07:06:21Z";

async fn db() -> sqlx::SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn seed(db: &sqlx::SqlitePool, snapshot: &Value) {
    sqlx::query("INSERT INTO settings (key, value) VALUES ('plan_usage', ?)").bind(snapshot.to_string()).execute(db).await.unwrap();
}

async fn snapshot(db: &sqlx::SqlitePool) -> Value {
    let raw: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'plan_usage'").fetch_one(db).await.unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn window(percent: Value, resets_at: &str, status: &str) -> Value {
    json!({ "utilization": percent, "resets_at": resets_at, "status": status, "status_at": STATUS_AT })
}

/// The week blocked at `week` %, beside a 5 h window that is not.
fn stored(week: Value, week_status: &str) -> Value {
    json!({
        "fetched_at": STORED_AT,
        "rate_limits_available": true,
        "windows": {
            "five_hour": window(json!(40.0), OLD_5H, "allowed"),
            "seven_day": window(week, WEEK, week_status),
        },
    })
}

fn read(five_hour: f64, five_hour_reset: &str, seven_day: f64) -> Value {
    json!({
        "rate_limits_available": true,
        "rate_limits": {
            "five_hour": { "utilization": five_hour, "resets_at": five_hour_reset },
            "seven_day": { "utilization": seven_day, "resets_at": WEEK },
        },
    })
}

fn probe(t: &str) -> Origin<'static> {
    Origin { source: "probe", id: None, fetched_at: DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&Utc) }
}

/// This thread's events at `info` and above; the second dispatcher keeps a
/// parallel test from switching the new callsite off.
fn capture() -> (Lines, Guard) {
    crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start()
}

fn lines_with(lines: &Lines, event: &str) -> Vec<String> {
    lines.text().lines().filter(|l| l.contains(event)).map(str::to_string).collect()
}

fn resets(lines: &Lines) -> Vec<String> {
    lines_with(lines, "plan_usage_reset_in_place")
}

fn assert_lifted(s: &Value) {
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(0.0)), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/resets_at"), Some(&json!(WEEK)), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&Value::Null), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status_at"), Some(&Value::Null), "{s}");
}

fn assert_still_blocked(s: &Value) {
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(100.0)), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&json!("blocked")), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status_at"), Some(&json!(STATUS_AT)), "{s}");
}

#[test]
fn reset_in_place_needs_the_same_reset_a_block_and_under_half_or_50_without_a_stored_percent() {
    let blocked = |percent: Value, reset: &str| window(percent, reset, "blocked");
    let fresh = |percent: Value, reset: &str| json!({ "utilization": percent, "resets_at": reset });
    let yes = [
        (blocked(json!(100.0), WEEK), fresh(json!(0.0), WEEK)),
        (blocked(json!(100), WEEK), fresh(json!(0), WEEK)),
        (blocked(json!(100.0), WEEK), fresh(json!(49.9), WEEK)),
        (blocked(json!(100.0), WEEK), fresh(json!(0.0), "2026-12-30T11:00:00.4+00:00")),
        (blocked(json!(100.0), "2026-12-30T10:59:59.98+00:00"), fresh(json!(0.0), "2026-12-30T11:00:00Z")),
        (blocked(json!(100.0), WEEK), fresh(json!(0.0), "2026-12-30T11:05:00+00:00")),
        (blocked(Value::Null, WEEK), fresh(json!(0.0), WEEK)),
        (blocked(Value::Null, WEEK), fresh(json!(49.9), WEEK)),
    ];
    for (stored, fresh) in &yes {
        assert!(reset_in_place(stored, fresh), "{stored} -> {fresh}");
    }
    let no = [
        (blocked(json!(100.0), WEEK), fresh(json!(50.0), WEEK)),
        (blocked(json!(100.0), WEEK), fresh(json!(95.0), WEEK)),
        (window(json!(100.0), WEEK, "allowed"), fresh(json!(0.0), WEEK)),
        (window(json!(100.0), WEEK, "warning"), fresh(json!(0.0), WEEK)),
        (json!({ "utilization": 100.0, "resets_at": WEEK }), fresh(json!(0.0), WEEK)),
        (blocked(json!(100.0), WEEK), fresh(Value::Null, WEEK)),
        (blocked(Value::Null, WEEK), fresh(json!(50.0), WEEK)),
        (blocked(Value::Null, WEEK), fresh(Value::Null, WEEK)),
        (blocked(Value::Null, WEEK), fresh(json!(0.0), "2026-12-30T11:05:01+00:00")),
        (blocked(json!(0.0), WEEK), fresh(json!(0.0), WEEK)),
        (blocked(json!(100.0), WEEK), fresh(json!(0.0), "2026-12-30T11:05:01+00:00")),
        (blocked(json!(100.0), WEEK), fresh(json!(0.0), "2026-12-30T05:00:00+00:00")),
        (blocked(json!(100.0), WEEK), json!({ "utilization": 0.0 })),
        (json!({ "utilization": 100.0, "status": "blocked" }), fresh(json!(0.0), WEEK)),
        (json!({ "utilization": null, "status": "blocked" }), fresh(json!(0.0), WEEK)),
        (blocked(Value::Null, WEEK), json!({ "utilization": 0.0 })),
    ];
    for (stored, fresh) in &no {
        assert!(!reset_in_place(stored, fresh), "{stored} -> {fresh}");
    }
}

#[tokio::test]
async fn a_blocked_week_read_at_zero_with_a_new_five_hour_window_lands() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    assert!(persist_plan_usage(&db, "plan_usage", &read(0.0, NEW_5H, 0.0), &probe(READ_AT)).await);
    let s = snapshot(&db).await;
    assert_lifted(&s);
    assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(0.0)), "{s}");
}

#[tokio::test]
async fn a_blocked_week_read_at_zero_with_the_same_five_hour_window_lands() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    let (lines, guard) = capture();
    assert!(persist_plan_usage(&db, "plan_usage", &read(10.0, OLD_5H, 0.0), &probe(READ_AT)).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_lifted(&s);
    // The 5 h window is not blocked: its lower % is still a late answer.
    assert_eq!(s.pointer("/windows/five_hour/utilization"), Some(&json!(40.0)), "{s}");
    assert_eq!(s.pointer("/windows/five_hour/status"), Some(&json!("allowed")), "{s}");
    let kept = lines_with(&lines, "plan_usage_kept_stored_percent");
    assert_eq!(kept.len(), 1, "{}", lines.text());
    assert!(kept[0].contains(r#""window":"five_hour""#), "{}", kept[0]);
    assert!(!kept[0].contains("seven_day"), "{}", kept[0]);
}

#[tokio::test]
async fn a_blocked_week_read_at_half_or_more_stays_blocked() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    let (lines, guard) = capture();
    assert!(persist_plan_usage(&db, "plan_usage", &read(40.0, OLD_5H, 95.0), &probe(READ_AT)).await);
    assert_still_blocked(&snapshot(&db).await);
    assert!(persist_plan_usage(&db, "plan_usage", &read(40.0, OLD_5H, 50.0), &probe("2026-12-25T07:07:00Z")).await);
    drop(guard);
    assert_still_blocked(&snapshot(&db).await);
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn an_allowed_week_read_far_lower_keeps_the_stored_percent() {
    let db = db().await;
    seed(&db, &stored(json!(80.0), "allowed")).await;
    assert!(persist_plan_usage(&db, "plan_usage", &read(40.0, OLD_5H, 10.0), &probe(READ_AT)).await);
    let s = snapshot(&db).await;
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(80.0)), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&json!("allowed")), "{s}");
}

#[tokio::test]
async fn an_older_read_never_lifts_a_block() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    let (lines, guard) = capture();
    let old = read(90.0, "2026-12-25T02:30:00+00:00", 0.0);
    assert!(persist_plan_usage(&db, "plan_usage", &old, &probe(READ_AT)).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_still_blocked(&s);
    assert_eq!(s.pointer("/windows/five_hour/resets_at"), Some(&json!(OLD_5H)), "{s}");
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn a_reset_in_place_is_logged_at_info_with_both_numbers() {
    let db = db().await;
    // Whole numbers as stored JSON may hold them; the log still prints floats.
    seed(&db, &stored(json!(100), "blocked")).await;
    let (lines, guard) = capture();
    let origin = probe(READ_AT);
    assert!(persist_plan_usage(&db, "plan_usage", &read(0.0, NEW_5H, 0.0), &origin).await);
    // Read again once lifted: nothing left to reset.
    assert!(persist_plan_usage(&db, "plan_usage", &read(1.0, NEW_5H, 0.0), &probe("2026-12-25T07:09:00Z")).await);
    drop(guard);

    let logged = resets(&lines);
    assert_eq!(logged.len(), 1, "{}", lines.text());
    let line = &logged[0];
    for part in [
        r#"[{"fresh_percent":0.0,"stored_percent":100.0,"window":"seven_day"}]"#,
        "key=plan_usage",
        "\"probe\"",
        origin.fetched_at.to_rfc3339().as_str(),
    ] {
        assert!(line.contains(part), "{part} missing from {line}");
    }
    assert!(line.contains(" INFO "), "{line}");
    assert_lifted(&snapshot(&db).await);
}

#[tokio::test]
async fn an_init_read_resets_a_blocked_week_in_place_too() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    let (lines, guard) = capture();
    let init = json!({
        "type": "system", "subtype": "init",
        "rate_limits": { "seven_day": { "utilization": 0.0, "resets_at": WEEK } },
    });
    let origin = Origin { source: "run_init", id: Some("r1"), ..probe(READ_AT) };
    assert!(persist_plan_init_rate_limits(&db, "plan_usage", &init, &origin).await);
    drop(guard);
    assert_lifted(&snapshot(&db).await);
    let logged = resets(&lines);
    assert_eq!(logged.len(), 1, "{}", lines.text());
    assert!(logged[0].contains("\"run_init\""), "{}", logged[0]);
}

#[tokio::test]
async fn a_read_asked_for_before_the_block_lifts_nothing() {
    let db = db().await;
    let blocked = stored(json!(100.0), "blocked");
    seed(&db, &blocked).await;
    let (lines, guard) = capture();
    assert!(!persist_plan_usage(&db, "plan_usage", &read(0.0, NEW_5H, 0.0), &probe("2026-12-25T07:04:00Z")).await);
    drop(guard);
    assert_eq!(snapshot(&db).await, blocked);
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn a_block_without_a_stored_percent_lifts_on_a_low_read() {
    let db = db().await;
    // An event without `unifiedWindows` set the status before any % was known.
    seed(&db, &stored(Value::Null, "blocked")).await;
    let (lines, guard) = capture();
    assert!(persist_plan_usage(&db, "plan_usage", &read(40.0, OLD_5H, 0.0), &probe(READ_AT)).await);
    drop(guard);
    assert_lifted(&snapshot(&db).await);
    let logged = resets(&lines);
    assert_eq!(logged.len(), 1, "{}", lines.text());
    assert!(logged[0].contains(r#"[{"fresh_percent":0.0,"stored_percent":null,"window":"seven_day"}]"#), "{}", logged[0]);
}

#[tokio::test]
async fn a_block_without_a_stored_percent_stays_on_a_high_read() {
    let db = db().await;
    seed(&db, &stored(Value::Null, "blocked")).await;
    let (lines, guard) = capture();
    assert!(persist_plan_usage(&db, "plan_usage", &read(40.0, OLD_5H, 60.0), &probe(READ_AT)).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&json!("blocked")), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(60.0)), "{s}");
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn a_block_without_a_stored_percent_keeps_an_older_read() {
    let db = db().await;
    seed(&db, &stored(Value::Null, "blocked")).await;
    let (lines, guard) = capture();
    let old = read(0.0, "2026-12-25T02:30:00+00:00", 0.0);
    assert!(persist_plan_usage(&db, "plan_usage", &old, &probe(READ_AT)).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&json!("blocked")), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&Value::Null), "{s}");
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn each_window_is_judged_on_its_own() {
    let db = db().await;
    let mut both = stored(json!(100.0), "blocked");
    both["windows"]["five_hour"] = window(json!(100.0), OLD_5H, "blocked");
    seed(&db, &both).await;
    let (lines, guard) = capture();
    assert!(persist_plan_usage(&db, "plan_usage", &read(95.0, OLD_5H, 0.0), &probe(READ_AT)).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_lifted(&s);
    assert_eq!(s["windows"]["five_hour"], both["windows"]["five_hour"]);
    let logged = resets(&lines);
    assert_eq!(logged.len(), 1, "{}", lines.text());
    assert!(!logged[0].contains("five_hour"), "{}", logged[0]);
}

#[tokio::test]
async fn a_live_event_lowering_a_block_logs_no_reset() {
    let db = db().await;
    seed(&db, &stored(json!(100.0), "blocked")).await;
    let (lines, guard) = capture();
    let week_epoch = DateTime::parse_from_rfc3339(WEEK).unwrap().timestamp();
    let event = json!({ "type": "rate_limit_event", "rate_limit_info": {
        "status": "allowed", "resetsAt": week_epoch, "rateLimitType": "seven_day",
        "unifiedWindows": { "seven_day": { "utilization": 0.0, "resetsAt": week_epoch, "status": "allowed" } },
    } });
    let origin = Origin { source: "run_event", id: Some("r1"), ..probe(READ_AT) };
    assert!(persist_plan_rate_limit_event(&db, "plan_usage", &event, &origin).await);
    drop(guard);
    let s = snapshot(&db).await;
    assert_eq!(s.pointer("/windows/seven_day/utilization"), Some(&json!(0.0)), "{s}");
    assert_eq!(s.pointer("/windows/seven_day/status"), Some(&json!("allowed")), "{s}");
    assert!(resets(&lines).is_empty(), "{}", lines.text());
}

#[tokio::test]
async fn a_reset_in_place_lets_a_blocked_week_start_again() {
    let db = db().await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('budget_week_percent', '80')").execute(&db).await.unwrap();
    // The week must still run, or a rolled-over window hides the block anyway.
    let week = (Utc::now() + chrono::Duration::days(3)).to_rfc3339();
    let blocked = json!({
        "fetched_at": (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339(),
        "captured_at": (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "seven_day": {
            "utilization": 100.0, "resets_at": week, "status": "blocked",
            "status_at": (Utc::now() - chrono::Duration::hours(1)).to_rfc3339(),
        } },
    });
    seed(&db, &blocked).await;
    let err = crate::commands::stats::enforce_budget(&db, "claude", None, false).await.unwrap_err();
    assert!(err.starts_with("BUDGET_EXCEEDED"), "{err}");

    let zero = json!({
        "rate_limits_available": true,
        "rate_limits": { "seven_day": { "utilization": 0.0, "resets_at": week } },
    });
    assert!(persist_plan_usage(&db, "plan_usage", &zero, &Origin::now("probe", None)).await);
    assert_eq!(crate::commands::stats::enforce_budget(&db, "claude", None, false).await, Ok(()));
}
