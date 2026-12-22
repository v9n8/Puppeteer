use super::*;
use crate::commands::account_balance::{decide, AccountInput, Action, BalanceSettings};
use serde_json::json;

// ---------------------------------------------------------------------------
// Fixtures: one fixed `now`, windows built relative to it
// ---------------------------------------------------------------------------

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-06-01T12:00:00Z").unwrap().with_timezone(&Utc)
}

fn at(minutes: i64) -> String {
    (now() + Duration::minutes(minutes)).to_rfc3339()
}

/// A window at `util` % resetting in `reset_in` minutes (`None` = no reset time).
fn win(util: Option<f64>, reset_in: Option<i64>) -> Value {
    json!({ "utilization": util, "resets_at": reset_in.map(at), "status": null, "status_at": null })
}

fn blocked(util: f64, reset_in: i64, status_at: Option<i64>) -> Value {
    json!({ "utilization": util, "resets_at": at(reset_in), "status": "blocked", "status_at": status_at.map(at) })
}

/// A stored snapshot captured `age` minutes before `now`, with these windows.
fn snapshot(age: i64, windows: &[(&str, Value)]) -> Value {
    let windows: serde_json::Map<String, Value> = windows.iter().map(|(k, w)| (k.to_string(), w.clone())).collect();
    json!({ "captured_at": at(-age), "rate_limits_available": true, "windows": windows })
}

const DEFAULT: Limits = Limits { five_hour: 95.0, week: 95.0 };
const WEEK: i64 = 10_080;

fn score_of(s: &Value) -> AccountScore {
    account_score(Some(s), DEFAULT, now())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn input(id: &str, is_default: bool, snapshot: Option<Value>) -> AccountInput {
    AccountInput { id: id.into(), label: id.into(), status: "ready".into(), is_default, over_tier: false, snapshot }
}

fn five(util: f64) -> Option<Value> {
    Some(snapshot(0, &[("five_hour", win(Some(util), Some(300)))]))
}

fn settings(threshold_pct: f64) -> BalanceSettings {
    BalanceSettings { enabled: true, threshold_pct, min_swap_minutes: 10, last_swap_at: None, limits: DEFAULT }
}

// ---------------------------------------------------------------------------
// Window surplus and account score
// ---------------------------------------------------------------------------

#[test]
fn quota_about_to_reset_outscores_a_lighter_account() {
    // E1: 46 % with 50 min left vs 34 % with 3 h left.
    let a = score_of(&snapshot(0, &[("five_hour", win(Some(46.0), Some(50)))]));
    let b = score_of(&snapshot(0, &[("five_hour", win(Some(34.0), Some(180)))]));
    assert!(close(a.score, 2.0), "{a:?}");
    assert!(close(b.score, 0.61 / 0.6), "{b:?}");
    let d = decide(&[input("b", true, Some(snapshot(0, &[("five_hour", win(Some(34.0), Some(180)))]))), input("a", false, Some(snapshot(0, &[("five_hour", win(Some(46.0), Some(50)))])))], &settings(10.0), now());
    assert_eq!(d.rec.recommended_id.as_deref(), Some("a"));
    assert_eq!(d.action, Action::Swap { to: "a".into(), quota: false });
}

#[test]
fn a_tight_week_outweighs_an_idle_five_hour_window() {
    // E2: A 5h 10 % but week 92 % (5 days left); B 5h 40 %, week 20 %.
    let a = snapshot(0, &[("five_hour", win(Some(10.0), Some(300))), ("seven_day", win(Some(92.0), Some(7_200)))]);
    let b = snapshot(0, &[("five_hour", win(Some(40.0), Some(300))), ("seven_day", win(Some(20.0), Some(7_200)))]);
    let (sa, sb) = (score_of(&a), score_of(&b));
    assert!(close(sa.score, 0.03 / (7_200.0 / 10_080.0)), "{sa:?}");
    assert!(close(sb.score, 0.55), "{sb:?}");
    assert_eq!(sa.load_percent, 10.0, "the chip's 5h %");
    let d = decide(&[input("a", true, Some(a)), input("b", false, Some(b))], &settings(10.0), now());
    assert_eq!(d.rec.recommended_id.as_deref(), Some("b"));
    assert!(close(d.rec.accounts[0].score, sa.score) && close(d.rec.accounts[1].score, sb.score));
}

#[test]
fn every_weekly_window_counts() {
    let s = snapshot(0, &[("seven_day", win(Some(10.0), Some(WEEK))), ("seven_day_opus", win(Some(80.0), Some(WEEK))), ("seven_day_sonnet", win(Some(30.0), Some(WEEK)))]);
    let sc = score_of(&s);
    assert!(close(sc.score, 0.15), "{sc:?}");
    assert_eq!(sc.load_percent, 80.0, "no 5h: the tightest weekly %");
    assert!(close(sc.room, 1.0 + 0.15));
}

#[test]
fn the_guardrail_is_the_ceiling() {
    // E7.
    assert_eq!(limit_from(Some("80")), 80.0);
    assert_eq!(limit_from(None), 95.0);
    assert_eq!(limit_from(Some("0")), 95.0);
    assert_eq!(limit_from(Some("abc")), 95.0);
    assert_eq!(limit_from(Some(" 120")), 100.0);
    let full = window_surplus(&win(Some(80.0), Some(300)), 300, 80.0, now()).unwrap();
    assert!(full.exhausted && full.surplus == 0.0);
    let near = window_surplus(&win(Some(79.0), Some(300)), 300, 80.0, now()).unwrap();
    assert!(!near.exhausted && close(near.surplus, 0.01));
    // The weekly limit applies to weekly windows only.
    let limits = Limits { five_hour: 95.0, week: 50.0 };
    let s = snapshot(0, &[("five_hour", win(Some(50.0), Some(300))), ("seven_day", win(Some(50.0), Some(WEEK)))]);
    assert!(account_score(Some(&s), limits, now()).exhausted);
    // A default at the 5h limit moves at once, even inside the cooldown.
    let mut s80 = settings(10.0);
    s80.limits = Limits { five_hour: 80.0, week: 95.0 };
    s80.last_swap_at = Some(at(-1));
    let d = decide(&[input("a", true, five(80.0)), input("b", false, five(60.0))], &s80, now());
    assert_eq!(d.action, Action::Swap { to: "b".into(), quota: true });
}

#[test]
fn a_rolled_over_window_counts_as_fresh() {
    // E5: past reset, 99 %, blocked → a new window.
    let w = blocked(99.0, -1, Some(-30));
    let r = window_surplus(&w, 300, 95.0, now()).unwrap();
    assert_eq!(r, WindowSurplus { percent: 0.0, surplus: 0.95, exhausted: false });
}

#[test]
fn a_window_with_no_percent_is_skipped_even_past_its_reset() {
    // AC-005: never scored as full nor as fresh, rolled over or not.
    for reset_in in [Some(-1), Some(60), None] {
        assert_eq!(window_surplus(&win(None, reset_in), 300, 95.0, now()), None, "{reset_in:?}");
    }
    // A 1.5-surplus account keeps its score next to such an opus window.
    let s = snapshot(0, &[("five_hour", win(Some(20.0), Some(150))), ("seven_day_opus", win(None, Some(-1)))]);
    assert!(close(score_of(&s).score, 1.5));
}

#[test]
fn blocked_counts_only_inside_the_current_window() {
    // The window resets in 60 min, so it started 240 min ago.
    let old = window_surplus(&blocked(20.0, 60, Some(-250)), 300, 95.0, now()).unwrap();
    assert!(!old.exhausted, "a previous window's block");
    assert!(window_surplus(&blocked(20.0, 60, Some(-10)), 300, 95.0, now()).unwrap().exhausted);
    assert!(window_surplus(&blocked(20.0, 60, None), 300, 95.0, now()).unwrap().exhausted, "no stamp: trust it");
}

#[test]
fn missing_data_scores_as_untouched() {
    // E6, R2.
    let untouched = AccountScore { score: 0.95, room: 2.0, exhausted: false, load_percent: 0.0, captured_at: None };
    assert_eq!(account_score(None, DEFAULT, now()), untouched);
    // A snapshot with nothing usable scores as untouched but keeps its stamp
    // (fresh: probing again would not give a window either).
    let stamped = AccountScore { captured_at: Some(now() - Duration::minutes(1)), ..untouched.clone() };
    assert_eq!(score_of(&json!({ "rate_limits_available": false, "captured_at": at(-1) })), stamped);
    assert_eq!(score_of(&snapshot(1, &[("five_hour", win(None, Some(60))), ("seven_day", win(None, None))])), stamped);
    assert!(!is_stale(stamped.captured_at, now()));
    assert_eq!(score_of(&json!({ "rate_limits_available": false, "captured_at": "junk" })), untouched, "unreadable stamp");
    let tight = Limits { five_hour: 80.0, week: 90.0 };
    assert!(close(account_score(None, tight, now()).score, 0.8));
    // Codex shape: opus / sonnet always null, skipped rather than full.
    let codex = snapshot(3, &[
        ("five_hour", win(Some(20.0), Some(300))),
        ("seven_day", win(Some(10.0), Some(WEEK))),
        ("seven_day_opus", win(None, None)),
        ("seven_day_sonnet", win(None, None)),
    ]);
    let sc = score_of(&codex);
    assert!(close(sc.score, 0.75) && close(sc.room, 0.75 + 0.85) && !sc.exhausted, "{sc:?}");
    assert_eq!(sc.captured_at, Some(now() - Duration::minutes(3)));
}

#[test]
fn the_time_share_is_floored_and_the_surplus_capped() {
    let mut w = win(Some(90.0), None);
    w["resets_at"] = json!((now() + Duration::seconds(1)).to_rfc3339());
    assert!(close(window_surplus(&w, 300, 95.0, now()).unwrap().surplus, 0.05 / 0.05));
    assert!(close(window_surplus(&win(Some(50.0), None), 300, 95.0, now()).unwrap().surplus, 0.45), "no reset: a full window");
    assert_eq!(window_surplus(&win(Some(0.0), Some(30)), 300, 95.0, now()).unwrap().surplus, 2.0);
}

#[test]
fn a_spent_window_is_exhausted() {
    let r = window_surplus(&win(Some(100.0), Some(60)), 300, 95.0, now()).unwrap();
    assert!(r.exhausted && r.surplus == 0.0);
    // Rounded as the guardrail: 94.5 → 95 is full, 94.4 is not.
    assert!(window_surplus(&win(Some(94.5), Some(300)), 300, 95.0, now()).unwrap().exhausted);
    assert!(!window_surplus(&win(Some(94.4), Some(300)), 300, 95.0, now()).unwrap().exhausted);
}

#[test]
fn stale_means_older_than_ten_minutes_or_unknown() {
    assert!(!is_stale(Some(now() - Duration::minutes(9)), now()));
    assert!(is_stale(Some(now() - Duration::minutes(11)), now()));
    assert!(is_stale(None, now()));
}

// ---------------------------------------------------------------------------
// The pick (ties, threshold)
// ---------------------------------------------------------------------------

#[test]
fn equal_scores_go_to_more_room_then_the_default_then_the_first_row() {
    // Both score 0.75; x has no weekly window (counts 1.0 of room), y's week is at 20 %.
    let y = snapshot(0, &[("five_hour", win(Some(20.0), Some(300))), ("seven_day", win(Some(20.0), Some(WEEK)))]);
    let d = decide(&[input("y", false, Some(y)), input("x", false, five(20.0)), input("z", true, five(60.0))], &settings(10.0), now());
    assert_eq!(d.rec.recommended_id.as_deref(), Some("x"), "more room");
    // Same score and room: the current default stays.
    let d = decide(&[input("a", false, five(20.0)), input("b", true, five(20.0))], &settings(0.0), now());
    assert_eq!((d.rec.recommended_id.as_deref(), d.rec.should_swap, d.action), (Some("b"), false, Action::Keep));
    // Still equal and no default among them: the first row.
    let d = decide(&[input("a", false, five(20.0)), input("b", false, five(20.0)), input("c", true, five(50.0))], &settings(10.0), now());
    assert_eq!(d.action, Action::Swap { to: "a".into(), quota: false });
}

#[test]
fn the_threshold_is_a_score_gap_times_100() {
    // 0.75 − 0.65 is 0.0999… in f64: the tolerance makes exactly 10 swap.
    let d = decide(&[input("a", true, five(30.0)), input("b", false, five(20.0))], &settings(10.0), now());
    assert_eq!(d.action, Action::Swap { to: "b".into(), quota: false });
    let d = decide(&[input("a", true, five(25.0)), input("b", false, five(20.0))], &settings(10.0), now());
    assert_eq!(d.action, Action::Keep);
    // Threshold 0 still needs a positive gap.
    let d = decide(&[input("a", true, five(20.0)), input("b", false, five(20.0))], &settings(0.0), now());
    assert_eq!(d.action, Action::Keep);
    let d = decide(&[input("a", true, five(20.0)), input("b", false, five(19.0))], &settings(0.0), now());
    assert_eq!(d.action, Action::Swap { to: "b".into(), quota: false });
}

#[test]
fn no_snapshot_beats_a_busy_default() {
    // E6 at the decision: a default at 30 % of a fresh window moves to an account never used.
    let d = decide(&[input("a", true, five(30.0)), input("b", false, None)], &settings(10.0), now());
    assert_eq!(d.action, Action::Swap { to: "b".into(), quota: false });
    assert_eq!(d.rec.accounts[1].load_percent, 0.0);
    assert!(close(d.rec.accounts[1].score, 0.95));
}
