use super::super::tests::{at, daily, db, input, interval};
use super::super::{list, parse_stamp, save};
use super::*;
use chrono::{FixedOffset, LocalResult, NaiveDate};

fn utc(s: &str) -> Option<DateTime<Utc>> {
    Some(DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc))
}

fn anchored(every_minutes: u32, anchor: &str) -> Timing {
    Timing::Interval { every_minutes, anchor: Some(anchor.into()) }
}

fn times(list: &[&str]) -> Vec<String> {
    list.iter().map(|t| t.to_string()).collect()
}

/// New York's 2026 rules: -05:00, -04:00 from 2026-03-08 02:00 (the hour up to
/// 03:00 does not exist) until 2026-11-01 02:00 (01:00–02:00 happens twice).
/// A hand-made zone: the tree has no time-zone database crate.
#[derive(Debug, Clone, Copy)]
struct NewYorkLike;

fn est() -> FixedOffset {
    FixedOffset::west_opt(5 * 3600).unwrap()
}

fn edt() -> FixedOffset {
    FixedOffset::west_opt(4 * 3600).unwrap()
}

fn naive(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
}

impl TimeZone for NewYorkLike {
    type Offset = FixedOffset;

    fn from_offset(_: &FixedOffset) -> Self {
        NewYorkLike
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
        self.offset_from_local_datetime(&local.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
        let (spring, fall) = (naive("2026-03-08T02:00"), naive("2026-11-01T01:00"));
        if *local >= spring && *local < spring + Duration::hours(1) {
            LocalResult::None
        } else if *local >= fall && *local < fall + Duration::hours(1) {
            LocalResult::Ambiguous(edt(), est())
        } else if *local >= spring && *local < fall {
            LocalResult::Single(edt())
        } else {
            LocalResult::Single(est())
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
        if *utc >= naive("2026-03-08T07:00") && *utc < naive("2026-11-01T06:00") {
            edt()
        } else {
            est()
        }
    }
}

/// An instant in the test zone, written with its offset.
fn ny(s: &str) -> DateTime<NewYorkLike> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&NewYorkLike)
}

/// `next_run` from `from`, then from each slot found, `n` times.
fn chain<Tz: TimeZone>(t: &Timing, from: &DateTime<Tz>, n: usize) -> Vec<DateTime<Utc>> {
    let tz = from.timezone();
    let mut cursor = from.clone();
    let mut out = Vec::new();
    for _ in 0..n {
        let next = next_run(t, &cursor).unwrap();
        out.push(next);
        cursor = next.with_timezone(&tz);
    }
    out
}

fn utcs(list: &[&str]) -> Vec<DateTime<Utc>> {
    list.iter().map(|s| utc(s).unwrap()).collect()
}

#[test]
fn anchored_interval_does_not_drift_over_24_late_ticks() {
    let t = anchored(60, "09:00");
    let mut slot = next_run(&t, &at("2026-11-08T08:00:00+07:00")).unwrap();
    assert_eq!(Some(slot), utc("2026-11-08T09:00:00+07:00"));
    for i in 0..24 {
        // The tick that fires the slot comes 1–29 s late; the next slot is worked out from it.
        let tick = slot.with_timezone(&FixedOffset::east_opt(7 * 3600).unwrap()) + Duration::seconds(1 + i % 29);
        let next = next_run(&t, &tick).unwrap();
        assert_eq!(next, slot + Duration::hours(1), "tick {i}");
        assert_eq!((next.minute(), next.second()), (0, 0), "tick {i}");
        slot = next;
    }
    // The app slept 5 h past a slot: the next one is the clock's, not the wake-up time + 1 h.
    assert_eq!(next_run(&t, &at("2026-11-08T14:20:00+07:00")), utc("2026-11-08T15:00:00+07:00"));
    // Without an anchor it still counts from the tick.
    assert_eq!(next_run(&interval(60), &at("2026-11-08T14:20:00+07:00")), utc("2026-11-08T15:20:00+07:00"));
}

#[test]
fn anchored_interval_restarts_at_the_anchor_each_day() {
    // Every 7 h from 08:00: 08:00, 15:00, 22:00, then 05:00 (the run past midnight), then 08:00 again.
    assert_eq!(
        chain(&anchored(420, "08:00"), &at("2026-11-08T07:59:00+07:00"), 5),
        utcs(&[
            "2026-11-08T08:00:00+07:00",
            "2026-11-08T15:00:00+07:00",
            "2026-11-08T22:00:00+07:00",
            "2026-11-09T05:00:00+07:00",
            "2026-11-09T08:00:00+07:00",
        ])
    );
    let every_7h = anchored(420, "08:00");
    assert_eq!(next_run(&every_7h, &at("2026-11-08T22:30:00+07:00")), utc("2026-11-09T05:00:00+07:00"));
    // Exactly on a slot: the next one, never the same.
    assert_eq!(next_run(&every_7h, &at("2026-11-08T15:00:00+07:00")), utc("2026-11-08T22:00:00+07:00"));
    // Switched on at 10:17: every 4 h from 08:00 is next at 12:00, not 14:17.
    assert_eq!(next_run(&anchored(240, "08:00"), &at("2026-11-08T10:17:00+07:00")), utc("2026-11-08T12:00:00+07:00"));
    let once_a_day = anchored(1440, "08:00");
    assert_eq!(next_run(&once_a_day, &at("2026-11-08T07:00:00+07:00")), utc("2026-11-08T08:00:00+07:00"));
    assert_eq!(next_run(&once_a_day, &at("2026-11-08T08:00:00+07:00")), utc("2026-11-09T08:00:00+07:00"));
    let every_minute = anchored(1, "00:00");
    assert_eq!(next_run(&every_minute, &at("2026-11-08T23:59:30+07:00")), utc("2026-11-09T00:00:00+07:00"));
    // An anchor late in the day: its slots before it are the run past midnight.
    assert_eq!(next_run(&anchored(600, "23:00"), &at("2026-11-08T00:00:00+07:00")), utc("2026-11-08T09:00:00+07:00"));
}

#[test]
fn several_times_a_day() {
    let t = Timing::Daily { times: times(&["08:30", "17:00"]) };
    assert_eq!(next_run(&t, &at("2026-11-08T09:00:00+07:00")), utc("2026-11-08T17:00:00+07:00"));
    assert_eq!(next_run(&t, &at("2026-11-08T17:00:00+07:00")), utc("2026-11-09T08:30:00+07:00"));
    assert_eq!(next_run(&t, &at("2026-11-08T00:00:00+07:00")), utc("2026-11-08T08:30:00+07:00"));
    // Monday and Friday; 2026-11-08 is a Sunday.
    let w = Timing::Weekly { weekdays: vec![1, 5], times: times(&["08:30", "17:00"]) };
    assert_eq!(
        chain(&w, &at("2026-11-08T12:00:00+07:00"), 4),
        utcs(&[
            "2026-11-09T08:30:00+07:00",
            "2026-11-09T17:00:00+07:00",
            "2026-11-13T08:30:00+07:00",
            "2026-11-13T17:00:00+07:00",
        ])
    );
    // A listed day whose first time passed: its later time.
    assert_eq!(next_run(&w, &at("2026-11-09T12:00:00+07:00")), utc("2026-11-09T17:00:00+07:00"));
    // Twelve times are allowed.
    let twelve: Vec<String> = (0..12).map(|h| format!("{:02}:00", h * 2)).collect();
    let t = Timing::Daily { times: twelve };
    assert_eq!(t.validate(), Ok(()));
    assert_eq!(next_run(&t, &at("2026-11-08T22:00:00+07:00")), utc("2026-11-09T00:00:00+07:00"));
}

#[test]
fn old_json_still_reads_and_runs_the_same() {
    let old_daily: Timing = serde_json::from_str(r#"{"kind":"daily","time":"08:30"}"#).unwrap();
    assert_eq!(old_daily, daily("08:30"));
    assert_eq!(next_run(&old_daily, &at("2026-11-08T08:00:00+07:00")), utc("2026-11-08T08:30:00+07:00"));
    assert_eq!(next_run(&old_daily, &at("2026-11-30T09:00:00+07:00")), utc("2026-12-01T08:30:00+07:00"));
    assert_eq!(serde_json::to_string(&old_daily).unwrap(), r#"{"kind":"daily","times":["08:30"]}"#);

    let old_weekly: Timing = serde_json::from_str(r#"{"kind":"weekly","weekdays":[1,5],"time":"09:00"}"#).unwrap();
    assert_eq!(old_weekly, Timing::Weekly { weekdays: vec![1, 5], times: times(&["09:00"]) });
    assert_eq!(next_run(&old_weekly, &at("2026-11-08T12:00:00+07:00")), utc("2026-11-09T09:00:00+07:00"));
    assert_eq!(next_run(&old_weekly, &at("2026-11-09T09:00:00+07:00")), utc("2026-11-13T09:00:00+07:00"));

    let old_interval: Timing = serde_json::from_str(r#"{"kind":"interval","every_minutes":90}"#).unwrap();
    assert_eq!(old_interval, interval(90));
    assert_eq!(next_run(&old_interval, &at("2026-11-08T23:00:00+07:00")), utc("2026-11-09T00:30:00+07:00"));
    // No `"anchor":null`: an interval without one is written exactly as before.
    assert_eq!(serde_json::to_string(&old_interval).unwrap(), r#"{"kind":"interval","every_minutes":90}"#);
}

#[test]
fn both_time_and_times_or_neither_do_not_parse() {
    for json in [
        r#"{"kind":"daily","time":"08:30","times":["08:30"]}"#,
        r#"{"kind":"daily"}"#,
        r#"{"kind":"daily","times":null}"#,
        r#"{"kind":"weekly","weekdays":[1],"time":"08:30","times":["08:30"]}"#,
        r#"{"kind":"weekly","weekdays":[1]}"#,
    ] {
        assert!(serde_json::from_str::<Timing>(json).is_err(), "{json}");
    }
    // An `anchor` belongs to an interval only: on a daily one it is ignored, like any unknown key.
    let t: Timing = serde_json::from_str(r#"{"kind":"daily","times":["08:30"],"anchor":"07:00"}"#).unwrap();
    assert_eq!(serde_json::to_string(&t).unwrap(), r#"{"kind":"daily","times":["08:30"]}"#);
}

#[test]
fn bad_times_and_anchors_are_refused() {
    let thirteen: Vec<String> = (0..13).map(|h| format!("{h:02}:00")).collect();
    for t in [
        Timing::Daily { times: vec![] },
        Timing::Daily { times: thirteen },
        Timing::Daily { times: times(&["08:30", "08:30"]) },
        Timing::Daily { times: times(&["17:00", "08:30"]) },
        Timing::Daily { times: times(&["08:30", "8:45"]) },
        Timing::Daily { times: times(&["24:00"]) },
        Timing::Daily { times: times(&["7:5"]) },
        Timing::Daily { times: times(&["08:30:00"]) },
        Timing::Weekly { weekdays: vec![1], times: vec![] },
        Timing::Weekly { weekdays: vec![1], times: times(&["17:00", "08:30"]) },
        anchored(60, "24:00"),
        anchored(60, "8:00"),
        anchored(MAX_ANCHORED_MINUTES + 1, "08:00"),
        anchored(0, "08:00"),
        anchored(super::super::MAX_INTERVAL_MINUTES + 1, "08:00"),
    ] {
        assert!(t.validate().is_err(), "{t:?}");
        assert_eq!(next_run(&t, &at("2026-11-08T12:00:00+07:00")), None, "{t:?}");
    }
    for t in [
        Timing::Daily { times: times(&["00:00", "23:59"]) },
        anchored(MAX_ANCHORED_MINUTES, "00:00"),
        anchored(1, "23:59"),
    ] {
        assert_eq!(t.validate(), Ok(()), "{t:?}");
    }
}

#[test]
fn dst_skipped_hour_runs_an_hour_later_once() {
    // 02:30 does not exist on 2026-03-08: it runs at 03:30, then 02:30 again the day after.
    let t = daily("02:30");
    assert_eq!(chain(&t, &ny("2026-03-08T01:00:00-05:00"), 2), utcs(&["2026-03-08T03:30:00-04:00", "2026-03-09T02:30:00-04:00"]));
    // Pushed onto the schedule's other time: one run.
    let t = Timing::Daily { times: times(&["02:30", "03:30"]) };
    assert_eq!(
        chain(&t, &ny("2026-03-08T01:00:00-05:00"), 3),
        utcs(&["2026-03-08T03:30:00-04:00", "2026-03-09T02:30:00-04:00", "2026-03-09T03:30:00-04:00"])
    );
    // Every 30 min: 02:00 and 02:30 land on 03:00 and 03:30, which run once each.
    let t = anchored(30, "00:00");
    let want = ["2026-03-08T01:30:00-05:00", "2026-03-08T03:00:00-04:00", "2026-03-08T03:30:00-04:00", "2026-03-08T04:00:00-04:00"];
    assert_eq!(chain(&t, &ny("2026-03-08T01:00:00-05:00"), 4), utcs(&want));
    // Every hour from 01:00: 02:00 becomes 03:00, which runs once.
    let t = anchored(60, "01:00");
    assert_eq!(
        chain(&t, &ny("2026-03-08T00:30:00-05:00"), 3),
        utcs(&["2026-03-08T01:00:00-05:00", "2026-03-08T03:00:00-04:00", "2026-03-08T04:00:00-04:00"])
    );
    // The preview, from the same instants, is the same chain.
    let p = preview(&anchored(30, "00:00"), 4, &ny("2026-03-08T01:00:00-05:00")).unwrap();
    assert_eq!(p.iter().map(|s| parse_stamp(s).unwrap()).collect::<Vec<_>>(), utcs(&want));
}

#[test]
fn dst_repeated_hour_runs_once() {
    // 01:30 happens twice on 2026-11-01: it runs the first time only.
    let t = daily("01:30");
    assert_eq!(chain(&t, &ny("2026-11-01T00:00:00-04:00"), 2), utcs(&["2026-11-01T01:30:00-04:00", "2026-11-02T01:30:00-05:00"]));
    // Seen from inside the second 01:00–02:00, it has already run.
    assert_eq!(next_run(&t, &ny("2026-11-01T01:10:00-05:00")), utc("2026-11-02T01:30:00-05:00"));
    // Every hour: 01:00 once, then 02:00.
    let t = anchored(60, "00:00");
    assert_eq!(
        chain(&t, &ny("2026-11-01T00:30:00-04:00"), 2),
        utcs(&["2026-11-01T01:00:00-04:00", "2026-11-01T02:00:00-05:00"])
    );
    // Across both changes of the year the preview never repeats or goes back.
    for (t, from) in [
        (anchored(30, "00:00"), ny("2026-03-08T00:00:00-05:00")),
        (anchored(30, "00:00"), ny("2026-11-01T00:00:00-04:00")),
        (Timing::Daily { times: times(&["01:00", "01:30", "02:00", "02:30", "03:00"]) }, ny("2026-03-08T00:00:00-05:00")),
        (Timing::Daily { times: times(&["01:00", "01:30", "02:00", "02:30", "03:00"]) }, ny("2026-11-01T00:00:00-04:00")),
    ] {
        let p: Vec<_> = preview(&t, 10, &from).unwrap().iter().map(|s| parse_stamp(s).unwrap()).collect();
        assert_eq!(p.len(), 10);
        assert!(p.windows(2).all(|w| w[0] < w[1]), "{t:?} from {from:?}: {p:?}");
    }
}

#[test]
fn preview_chains_next_run() {
    let from = at("2026-11-08T08:00:00+07:00");
    for t in [
        interval(90),
        anchored(240, "08:00"),
        Timing::Daily { times: times(&["08:30", "17:00"]) },
        Timing::Weekly { weekdays: vec![1, 5], times: times(&["08:30", "17:00"]) },
    ] {
        let p = preview(&t, 10, &from).unwrap();
        assert_eq!(p, chain(&t, &from, 10).into_iter().map(stamp).collect::<Vec<_>>(), "{t:?}");
        // As stored: RFC 3339 UTC to the second.
        assert!(p.iter().all(|s| s.len() == 20 && s.ends_with('Z')), "{p:?}");
    }
    assert_eq!(preview(&interval(90), 1, &from).unwrap(), ["2026-11-08T02:30:00Z"]);
    // A one-time slot: one item, however many are asked for; none once it passed or is now.
    assert_eq!(preview(&Timing::Once { at: "2026-11-09T07:15".into() }, 10, &from).unwrap(), ["2026-11-09T00:15:00Z"]);
    assert_eq!(preview(&Timing::Once { at: "2026-11-01T07:15".into() }, 10, &from), Ok(vec![]));
    assert_eq!(preview(&Timing::Once { at: "2026-11-08T08:00".into() }, 10, &from), Ok(vec![]));
    // Every minute from midnight: ten minutes in a row.
    let p = preview(&anchored(1, "00:00"), 10, &from).unwrap();
    let want: Vec<String> = (1..=10).map(|m| format!("2026-11-08T01:{m:02}:00Z")).collect();
    assert_eq!(p, want);
    for count in [0, MAX_PREVIEW + 1] {
        assert!(preview(&daily("08:30"), count, &from).is_err(), "count {count}");
    }
    assert!(preview(&Timing::Daily { times: vec![] }, 3, &from).is_err());
    assert!(preview(&interval(0), 3, &from).is_err());
}

#[test]
fn preview_schedule_is_registered_and_desktop_only() {
    let handlers = include_str!("../handlers.rs");
    assert!(handlers.contains("schedules::commands::preview_schedule,"), "not registered");
    assert!(!crate::remote::command::ALLOW_LIST.contains(&"preview_schedule"), "must stay desktop-only");
    let commands = include_str!("commands.rs").replace("\r\n", "\n");
    let start = commands.find("pub async fn preview_schedule(").expect("command defined");
    let body = &commands[start..start + commands[start..].find("\n}\n").unwrap()];
    assert!(body.contains("crate::features::require(db.inner(), FEATURE).await?;"), "behind the feature switch");
}

#[tokio::test]
async fn an_old_row_is_saved_back_in_the_new_shape() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, timing, created_at, updated_at) VALUES
         ('s1', 'p1', 'n', 'p', '{\"kind\":\"daily\",\"time\":\"08:30\"}', 'a', 'a'),
         ('s2', 'p1', 'n', 'p', '{\"kind\":\"daily\",\"time\":\"08:30\",\"times\":[\"09:00\"]}', 'b', 'b')",
    )
    .execute(&db)
    .await
    .unwrap();
    let rows = list(&db).await.unwrap();
    assert_eq!(rows.iter().map(|s| (s.id.as_str(), s.timing.clone())).collect::<Vec<_>>(), [("s1", Some(daily("08:30"))), ("s2", None)]);
    save(&db, input(Some("s1"), rows[0].timing.clone().unwrap()), &now).await.unwrap();
    let stored: String = sqlx::query_scalar("SELECT timing FROM schedules WHERE id = 's1'").fetch_one(&db).await.unwrap();
    assert_eq!(stored, r#"{"kind":"daily","times":["08:30"]}"#);
}
