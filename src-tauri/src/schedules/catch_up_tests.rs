//! The missed-slot policy: which slot of a gap a tick runs and which it
//! records as missed, and the `missed` rows of a restore or a switch back on.

use super::super::runner::{reanchor, tick, Firing};
use super::super::tests::{at, db, input};
use super::super::{get, parse_stamp, save, stamp, ScheduleInput};
use super::*;
use chrono::Local;

const T: &str = "2026-06-01T10:00:00Z";

fn now() -> DateTime<Utc> {
    parse_stamp(T).unwrap()
}

fn ok(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Ok("run-1".to_string()))
}

async fn switch_on(db: &Db) {
    crate::commands::settings::set_setting(db, "feature.orchestration.schedules", "true").await.unwrap();
}

/// A switched-on schedule with `policy` whose stored slot is `slot`.
async fn due(db: &Db, timing: Timing, slot: DateTime<Utc>, policy: &str) -> String {
    let id = save(db, input(None, timing), &now()).await.unwrap().id;
    sqlx::query("UPDATE schedules SET enabled = 1, next_run_at = ?, catch_up = ? WHERE id = ?")
        .bind(stamp(slot))
        .bind(policy)
        .bind(&id)
        .execute(db)
        .await
        .unwrap();
    id
}

fn interval(every_minutes: u32) -> Timing {
    Timing::Interval { every_minutes, anchor: None }
}

/// A daily schedule (UTC wall clock, as the tick runs at [`T`]) whose one slot today came `late` before [`T`].
async fn daily_late(db: &Db, late: Duration, policy: &str) -> String {
    let slot = now() - late;
    due(db, Timing::Daily { times: vec![slot.format("%H:%M").to_string()] }, slot, policy).await
}

/// `(slot_at, trigger, status, message_code)` of a schedule's rows, earliest slot first.
type Row = (String, String, String, Option<String>);

async fn rows(db: &Db, id: &str) -> Vec<Row> {
    sqlx::query_as("SELECT slot_at, trigger, status, message_code FROM schedule_firings WHERE schedule_id = ? ORDER BY slot_at, id")
        .bind(id)
        .fetch_all(db)
        .await
        .unwrap()
}

fn row(slot: DateTime<Utc>, trigger: &str, status: &str, code: Option<&str>) -> Row {
    (stamp(slot), trigger.into(), status.into(), code.map(Into::into))
}

fn missed(slot: DateTime<Utc>, code: &str) -> Row {
    row(slot, "on_time", "missed", Some(code))
}

fn caught_up(slot: DateTime<Utc>) -> Row {
    row(slot, "catch_up", "started", None)
}

const HALF_HOUR: Duration = Duration::minutes(30);
const FIVE_HOURS: Duration = Duration::hours(5);

/// Ticks one daily schedule `late` with `policy`; `(fired, missed, rows)`.
async fn tick_late(late: Duration, policy: &str) -> (bool, bool, Vec<Row>) {
    let db = db().await;
    switch_on(&db).await;
    let id = daily_late(&db, late, policy).await;
    let r = tick(&db, now(), ok).await.unwrap();
    assert!(r.failed.is_empty() && r.skipped.is_empty(), "{policy} {late}");
    (r.fired == [id.clone()], r.missed == [id.clone()], rows(&db, &id).await)
}

#[tokio::test]
async fn within_2h_runs_a_slot_30_minutes_late_as_a_catch_up() {
    let (fired, missed, written) = tick_late(HALF_HOUR, "within_2h").await;
    assert!(fired && !missed);
    assert_eq!(written, [caught_up(now() - HALF_HOUR)]);
}

#[tokio::test]
async fn within_2h_records_a_slot_5_hours_late_as_missed_and_not_as_a_failure() {
    let db = db().await;
    switch_on(&db).await;
    let id = daily_late(&db, FIVE_HOURS, "within_2h").await;
    let r = tick(&db, now(), ok).await.unwrap();
    assert_eq!((r.fired.len(), r.failed.len(), r.missed), (0, 0, vec![id.clone()]));
    assert_eq!(rows(&db, &id).await, [missed(now() - FIVE_HOURS, MISSED_TOO_LATE)]);
    let s = get(&db, &id).await.unwrap();
    assert!(parse_stamp(s.next_run_at.as_deref().unwrap()).unwrap() > now(), "the next slot is ahead");
    assert!(s.enabled);
    assert_eq!((s.last_status, s.last_run_at, s.consecutive_failures), (None, None, 0), "missing is not a run, nor a failure");
    // The slot was claimed: the same moment again writes nothing more.
    assert!(tick(&db, now(), ok).await.unwrap().missed.is_empty());
    assert_eq!(rows(&db, &id).await.len(), 1);
}

#[tokio::test]
async fn always_runs_slots_30_minutes_and_5_hours_late() {
    for late in [HALF_HOUR, FIVE_HOURS] {
        let (fired, missed, written) = tick_late(late, "always").await;
        assert!(fired && !missed, "{late}");
        assert_eq!(written, [caught_up(now() - late)], "{late}");
    }
}

#[tokio::test]
async fn skip_records_slots_30_minutes_and_5_hours_late_as_missed() {
    for late in [HALF_HOUR, FIVE_HOURS] {
        let (fired, was_missed, written) = tick_late(late, "skip").await;
        assert!(!fired && was_missed, "{late}");
        assert_eq!(written, [missed(now() - late, MISSED_SKIP)], "{late}");
    }
}

#[tokio::test]
async fn skip_still_runs_a_slot_that_is_on_time() {
    let db = db().await;
    switch_on(&db).await;
    let slot = now() - Duration::seconds(10);
    let id = due(&db, interval(30), slot, "skip").await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().fired, [id.clone()]);
    assert_eq!(rows(&db, &id).await, [row(slot, "on_time", "started", None)]);
}

#[tokio::test]
async fn a_closed_day_runs_its_last_slot_when_it_is_within_2_hours() {
    // Closed from 06:30 to 18:30 (UTC clock): 07:00 is long gone, 17:00 is 1 h 30 late.
    let db = db().await;
    switch_on(&db).await;
    let utc = |s: &str| parse_stamp(s).unwrap();
    let times = vec!["07:00".to_string(), "17:00".to_string()];
    let id = due(&db, Timing::Daily { times }, utc("2026-06-01T07:00:00Z"), "within_2h").await;
    let back = utc("2026-06-01T18:30:00Z");
    assert_eq!(tick(&db, back, ok).await.unwrap().fired, [id.clone()]);
    let written = rows(&db, &id).await;
    assert_eq!(written, [missed(utc("2026-06-01T07:00:00Z"), MISSED_CAUGHT_UP), caught_up(utc("2026-06-01T17:00:00Z"))]);
    assert_eq!(get(&db, &id).await.unwrap().next_run_at.as_deref(), Some("2026-06-02T07:00:00Z"));
}

#[tokio::test]
async fn asleep_4_hours_30_runs_the_last_hourly_slot_and_records_the_earlier_ones() {
    let db = db().await;
    switch_on(&db).await;
    let first = now() - Duration::minutes(4 * 60 + 30);
    let id = due(&db, interval(60), first, "within_2h").await;
    let r = tick(&db, now(), ok).await.unwrap();
    assert_eq!((r.fired, r.missed.len()), (vec![id.clone()], 0));
    let mut expected: Vec<Row> = (0..4).map(|h| missed(first + Duration::hours(h), MISSED_CAUGHT_UP)).collect();
    expected.push(caught_up(first + Duration::hours(4)));
    assert_eq!(rows(&db, &id).await, expected, "the latest slot, 30 min late, runs");
}

#[tokio::test]
async fn a_gap_whose_last_slot_is_over_2_hours_late_is_all_missed() {
    let db = db().await;
    switch_on(&db).await;
    // Every 4 h: 10 h 30, 6 h 30 and 2 h 30 before now.
    let first = now() - Duration::minutes(10 * 60 + 30);
    let id = due(&db, interval(240), first, "within_2h").await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().missed, [id.clone()]);
    let expected: Vec<Row> = (0..3).map(|k| missed(first + Duration::hours(4 * k), MISSED_TOO_LATE)).collect();
    assert_eq!(rows(&db, &id).await, expected);
}

#[tokio::test]
async fn a_long_gap_keeps_its_latest_slots_up_to_the_cap() {
    let db = db().await;
    switch_on(&db).await;
    // Every 5 min for a day: the latest slot is 2 min late, so `skip` runs nothing.
    let first = now() - Duration::days(1) - Duration::minutes(2);
    let id = due(&db, interval(5), first, "skip").await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().missed, [id.clone()]);
    let last = now() - Duration::minutes(2);
    let expected: Vec<Row> = (0..10).rev().map(|k| missed(last - Duration::minutes(5 * k), MISSED_SKIP)).collect();
    assert_eq!(rows(&db, &id).await, expected, "the 10 slots next to the next run");
}

#[tokio::test]
async fn a_missed_once_switches_off() {
    let db = db().await;
    switch_on(&db).await;
    let id = due(&db, Timing::Once { at: "2026-06-01T05:00".into() }, now() - FIVE_HOURS, "within_2h").await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().missed, [id.clone()]);
    let s = get(&db, &id).await.unwrap();
    assert!(!s.enabled && s.next_run_at.is_none());
    assert_eq!(rows(&db, &id).await, [missed(now() - FIVE_HOURS, MISSED_TOO_LATE)]);
}

#[tokio::test]
async fn save_keeps_or_sets_the_policy_and_refuses_a_bad_one() {
    let db = db().await;
    let t = at("2026-11-08T08:00:00+07:00");
    let daily = Timing::Daily { times: vec!["08:30".into()] };
    let id = save(&db, input(None, daily.clone()), &t).await.unwrap().id;
    assert_eq!(get(&db, &id).await.unwrap().catch_up, DEFAULT);
    let with = |policy: Option<&str>| ScheduleInput { catch_up: policy.map(str::to_string), ..input(Some(&id), daily.clone()) };
    assert_eq!(save(&db, with(Some("always")), &t).await.unwrap().catch_up, "always");
    assert_eq!(save(&db, with(None), &t).await.unwrap().catch_up, "always", "absent keeps the stored one");
    let err = save(&db, with(Some("later")), &t).await.unwrap_err();
    assert!(err.starts_with("schedule_catch_up_invalid: ") && err.contains("'later'"), "{err}");
    assert_eq!(get(&db, &id).await.unwrap().catch_up, "always", "nothing written");
    let created = ScheduleInput { catch_up: Some("skip".into()), ..input(None, daily.clone()) };
    assert_eq!(save(&db, created, &t).await.unwrap().catch_up, "skip");
    for policy in POLICIES {
        assert_eq!(validate(policy), Ok(()));
    }
    for bad in ["", "Always", "within_3h"] {
        assert!(validate(bad).is_err(), "{bad:?}");
    }
}

#[tokio::test]
async fn turning_the_switch_back_on_records_the_dropped_slots_as_missed() {
    let db = db().await;
    let t = Local::now();
    let first = t.with_timezone(&Utc) - Duration::minutes(90);
    let dropped = due(&db, interval(60), first, "always").await;
    let ahead = due(&db, interval(60), t.with_timezone(&Utc) + HALF_HOUR, "within_2h").await;
    let off = due(&db, interval(60), first, "within_2h").await;
    sqlx::query("UPDATE schedules SET enabled = 0 WHERE id = ?").bind(&off).execute(&db).await.unwrap();
    reanchor(&db, t).await.unwrap();
    let code = MISSED_FEATURE_OFF;
    assert_eq!(rows(&db, &dropped).await, [missed(first, code), missed(first + Duration::hours(1), code)]);
    assert!(rows(&db, &ahead).await.is_empty() && rows(&db, &off).await.is_empty());
    switch_on(&db).await;
    let r = tick(&db, t, ok).await.unwrap();
    assert!(r.fired.is_empty() && r.missed.is_empty(), "nothing fires for the dropped slots");
}

#[tokio::test]
async fn a_missed_row_for_an_unknown_schedule_is_refused_and_writes_nothing() {
    let db = db().await;
    assert!(firings::record_missed(&db, "gone", now(), MISSED_SKIP).await.is_err(), "foreign key");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schedule_firings").fetch_one(&db).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_missed_write_is_logged_once_and_ends_the_run() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let db = db().await;
    let slots = missed_slots(Some(&interval(60)), now() - Duration::minutes(150), &now());
    assert_eq!(slots.len(), 3);
    assert_eq!(record(&db, "gone", &slots, MISSED_SKIP).await, 0);
    let text = lines.text();
    assert_eq!(text.lines().filter(|l| l.contains("schedule_missed_record_failed")).count(), 1, "{text}");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schedule_firings").fetch_one(&db).await.unwrap();
    assert_eq!(n, 0);
}

fn utc_at(late_secs: i64) -> DateTime<Utc> {
    now() - Duration::seconds(late_secs)
}

fn plan(fire: Option<DateTime<Utc>>, missed: Vec<DateTime<Utc>>, code: &'static str) -> Decision {
    Decision { fire, missed, code }
}

#[test]
fn decide_fires_on_time_and_judges_the_latest_slot() {
    for policy in POLICIES {
        let on_time = decide(policy, None, utc_at(CATCH_UP_AFTER_SECS), &now());
        assert_eq!(on_time.fire, Some(utc_at(CATCH_UP_AFTER_SECS)), "{policy}: on time");
    }
    let one_late = |policy, late| decide(policy, None, utc_at(late), &now());
    assert_eq!(one_late("skip", CATCH_UP_AFTER_SECS + 1), plan(None, vec![utc_at(CATCH_UP_AFTER_SECS + 1)], MISSED_SKIP));
    assert_eq!(one_late("within_2h", RUN_IF_LATE_BY_SECS).fire, Some(utc_at(RUN_IF_LATE_BY_SECS)), "exactly 2 hours");
    let too_late = RUN_IF_LATE_BY_SECS + 1;
    assert_eq!(one_late("within_2h", too_late), plan(None, vec![utc_at(too_late)], MISSED_TOO_LATE));
    assert_eq!(one_late("always", 30 * 24 * 3600).fire, Some(utc_at(30 * 24 * 3600)));
    // An unknown stored value reads as the default.
    assert_eq!(one_late("later", too_late), plan(None, vec![utc_at(too_late)], MISSED_TOO_LATE));
    assert_eq!(one_late("later", RUN_IF_LATE_BY_SECS).fire, Some(utc_at(RUN_IF_LATE_BY_SECS)));

    // A gap of three half-hourly slots, the latest 20 min late.
    let every_30 = interval(30);
    let first = utc_at(80 * 60);
    let (second, third) = (first + HALF_HOUR, first + HALF_HOUR * 2);
    assert_eq!(decide("within_2h", Some(&every_30), first, &now()), plan(Some(third), vec![first, second], MISSED_CAUGHT_UP));
    assert_eq!(decide("always", Some(&every_30), first, &now()), plan(Some(third), vec![], MISSED_CAUGHT_UP), "no rows for always");
    assert_eq!(decide("skip", Some(&every_30), first, &now()), plan(None, vec![first, second, third], MISSED_SKIP));
}

#[test]
fn missed_slots_keep_the_latest_and_stay_bounded() {
    let first = now() - HALF_HOUR;
    assert_eq!(missed_slots(None, first, &now()), [first]);
    assert!(missed_slots(None, now() + HALF_HOUR, &now()).is_empty());
    assert_eq!(missed_slots(Some(&interval(20)), first, &now()), [first, first + Duration::minutes(20)]);
    // Years of a 30-minute interval: the 10 slots before now, in a few steps.
    let years = missed_slots(Some(&interval(30)), parse_stamp("2020-01-01T00:00:00Z").unwrap(), &now());
    assert_eq!((years.len(), years.last().copied()), (MAX_MISSED_ROWS, Some(now())));
    // A 1-minute schedule on wall-clock slots, off for 60 days: past the step
    // limit the walk goes on from a day ago and still ends at now.
    let anchored = Timing::Interval { every_minutes: 1, anchor: Some("00:00".into()) };
    let slots = missed_slots(Some(&anchored), now() - Duration::days(60), &now());
    let expected: Vec<DateTime<Utc>> = (0..10).rev().map(|k| now() - Duration::minutes(k)).collect();
    assert_eq!(slots, expected);
}
