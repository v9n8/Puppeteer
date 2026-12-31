//! A slot worked out in one zone, read on the clock of another (`on_this_clock`).

use super::super::tests::{at, interval};
use super::*;

fn utc(s: &str) -> DateTime<Utc> {
    at(s).with_timezone(&Utc)
}

#[test]
fn an_anchored_interval_follows_the_clock_to_a_new_zone() {
    // Every 4 h from 08:00, set in Hanoi (+07) at 09:00: 12:00 there, 05:00Z.
    let t = Timing::Interval { every_minutes: 240, anchor: Some("08:00".into()) };
    let stored = next_run(&t, &at("2026-11-08T09:00:00+07:00")).unwrap();
    assert_eq!(stored, utc("2026-11-08T12:00:00+07:00"));
    // In Tokyo (+09) at 11:00, 05:00Z is 14:00: the slot is 12:00 there.
    let tokyo = at("2026-11-08T11:00:00+09:00");
    assert_eq!(on_this_clock(Some(&t), stored, &tokyo), utc("2026-11-08T12:00:00+09:00"));
    // Without an anchor the slot is "N after the last run": kept as stored.
    let stored = next_run(&interval(240), &at("2026-11-08T09:00:00+07:00")).unwrap();
    assert_eq!(on_this_clock(Some(&interval(240)), stored, &tokyo), stored);
    // A slot already past on the new clock is left to fire as a missed one.
    assert_eq!(on_this_clock(Some(&t), utc("2026-11-08T10:00:00+09:00"), &tokyo), utc("2026-11-08T10:00:00+09:00"));
}

#[test]
fn a_daily_slot_with_several_times_follows_the_clock_to_a_new_zone() {
    let t = Timing::Daily { times: vec!["08:30".into(), "17:00".into()] };
    // Set in Hanoi at 09:00: 17:00 there, 10:00Z, which is 19:00 in Tokyo.
    let stored = next_run(&t, &at("2026-11-08T09:00:00+07:00")).unwrap();
    assert_eq!(on_this_clock(Some(&t), stored, &at("2026-11-08T10:00:00+09:00")), utc("2026-11-08T17:00:00+09:00"));
}
