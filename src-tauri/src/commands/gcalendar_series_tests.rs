use super::*;
use serde_json::json;

fn opts(v: Value) -> Result<WriteOptions, serde_json::Error> {
    serde_json::from_value(v)
}

fn master(v: Value) -> EventDateTime {
    serde_json::from_value(v).unwrap()
}

fn at(v: Value) -> EventDateTimePayload {
    serde_json::from_value(v).unwrap()
}

fn timed(dt: &str, tz: &str) -> EventDateTimePayload {
    at(json!({ "dateTime": dt, "timeZone": tz }))
}

fn day(d: &str) -> EventDateTimePayload {
    at(json!({ "date": d }))
}

const HCM: &str = "Asia/Ho_Chi_Minh";
const NY: &str = "America/New_York";

/// The weekly series of the behaviour table: Wednesdays 13:30, first one 2026-12-02.
fn weekly_master() -> EventDateTime {
    master(json!({ "dateTime": "2026-12-02T13:30:00+07:00", "timeZone": HCM }))
}

fn refused(r: Result<(Value, Value), String>) -> String {
    let err = r.expect_err("must be refused");
    assert!(err.starts_with("calendar_failed:"), "{err}");
    err
}

#[test]
fn write_options_read_camel_case_values() {
    let o = opts(json!({ "sendUpdates": "none", "scope": "series" })).unwrap();
    assert_eq!(o.send_updates, SendUpdates::Nobody);
    assert_eq!(o.scope, Scope::Series);
    assert_eq!(o.send_updates.as_query(), "none");
    assert_eq!(SendUpdates::All.as_query(), "all");
    let o = opts(json!({ "sendUpdates": "all", "scope": "instance" })).unwrap();
    assert_eq!((o.send_updates, o.scope), (SendUpdates::All, Scope::Instance));
}

#[test]
fn missing_write_options_keep_the_old_behaviour() {
    let o = opts(json!({})).unwrap();
    assert_eq!((o.send_updates, o.scope), (SendUpdates::All, Scope::Instance));
    let o = None::<WriteOptions>.unwrap_or_default();
    assert_eq!((o.send_updates, o.scope), (SendUpdates::All, Scope::Instance));
    let o = opts(json!({ "sendUpdates": "none" })).unwrap();
    assert_eq!((o.send_updates, o.scope), (SendUpdates::Nobody, Scope::Instance));
}

#[test]
fn unknown_write_option_values_are_rejected() {
    for bad in [
        json!({ "sendUpdates": "bogus" }),
        json!({ "sendUpdates": "ALL" }),
        json!({ "sendUpdates": "externalOnly" }),
        json!({ "scope": "following" }),
        json!({ "scope": "Series" }),
    ] {
        assert!(opts(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn an_instance_write_targets_the_given_id() {
    assert_eq!(
        target_id(Scope::Instance, "S_20261230T063000Z", Some("S")).unwrap(),
        "S_20261230T063000Z"
    );
    assert_eq!(target_id(Scope::Instance, "E", None).unwrap(), "E");
}

#[test]
fn a_series_write_targets_the_series_read_from_google() {
    let probe: SeriesEntry = serde_json::from_value(json!({
        "id": "S_20261230T063000Z",
        "recurringEventId": "S",
        "start": { "dateTime": "2026-12-30T13:30:00+07:00", "timeZone": HCM },
        "summary": "Sprint planning",
    }))
    .unwrap();
    assert_eq!(
        target_id(Scope::Series, "S_20261230T063000Z", probe.recurring_event_id.as_deref()).unwrap(),
        "S"
    );
}

#[test]
fn a_series_write_on_a_single_event_is_refused() {
    let single: SeriesEntry = serde_json::from_value(json!({ "id": "E", "summary": "1:1" })).unwrap();
    for recurring in [single.recurring_event_id.as_deref(), Some("")] {
        let err = target_id(Scope::Series, "E", recurring).unwrap_err();
        assert!(err.starts_with("calendar_failed:"), "{err}");
    }
}

#[test]
fn a_series_time_change_keeps_the_first_day() {
    let (s, e) = series_times(
        &weekly_master(),
        Some(HCM),
        &timed("2026-12-30T15:00:00", HCM),
        &timed("2026-12-30T16:30:00", HCM),
    )
    .unwrap();
    assert_eq!(s, json!({ "dateTime": "2026-12-02T15:00:00", "timeZone": HCM }));
    assert_eq!(e, json!({ "dateTime": "2026-12-02T16:30:00", "timeZone": HCM }));
}

#[test]
fn a_moved_occurrence_brings_only_its_time() {
    // The occurrence was moved alone to Thursday 31/12 before; the series keeps its Wednesdays.
    let (s, e) = series_times(
        &weekly_master(),
        Some(HCM),
        &timed("2026-12-31T09:15:00", HCM),
        &timed("2026-12-31T10:00:00", HCM),
    )
    .unwrap();
    assert_eq!(s["dateTime"], "2026-12-02T09:15:00");
    assert_eq!(e["dateTime"], "2026-12-02T10:00:00");
}

#[test]
fn an_overnight_series_ends_the_next_day() {
    let (s, e) = series_times(
        &weekly_master(),
        Some(HCM),
        &timed("2026-12-30T23:00:00", HCM),
        &timed("2026-12-31T01:00:00", HCM),
    )
    .unwrap();
    assert_eq!(s["dateTime"], "2026-12-02T23:00:00");
    assert_eq!(e["dateTime"], "2026-12-03T01:00:00");

    let (_, e) = series_times(
        &weekly_master(),
        Some(HCM),
        &timed("2026-12-30T08:00:00", HCM),
        &timed("2026-12-31T10:00:00", HCM),
    )
    .unwrap();
    assert_eq!(e["dateTime"], "2026-12-03T10:00:00", "a 26 h event keeps its length");
}

#[test]
fn a_timed_series_becomes_all_day_from_its_first_day() {
    let (s, e) = series_times(&weekly_master(), Some(HCM), &day("2026-12-30"), &day("2026-12-31")).unwrap();
    assert_eq!(s, json!({ "date": "2026-12-02", "dateTime": null, "timeZone": null }));
    assert_eq!(e, json!({ "date": "2026-12-03", "dateTime": null, "timeZone": null }));

    let (_, e) = series_times(&weekly_master(), Some(HCM), &day("2026-12-30"), &day("2027-01-02")).unwrap();
    assert_eq!(e["date"], "2026-12-05", "a 3-day pick stays 3 days");

    let (_, e) = series_times(&weekly_master(), Some(HCM), &day("2026-12-30"), &day("2026-12-30")).unwrap();
    assert_eq!(e["date"], "2026-12-03", "an end on or before the start is one day");
}

#[test]
fn an_all_day_series_becomes_timed_in_the_payload_zone() {
    let all_day = master(json!({ "date": "2026-12-02" }));
    let (s, e) = series_times(
        &all_day,
        None,
        &timed("2026-12-30T15:00:00", NY),
        &timed("2026-12-30T16:30:00", NY),
    )
    .unwrap();
    assert_eq!(s, json!({ "dateTime": "2026-12-02T15:00:00", "timeZone": NY, "date": null }));
    assert_eq!(e, json!({ "dateTime": "2026-12-02T16:30:00", "timeZone": NY, "date": null }));

    // All-day stays all-day: only the length moves, no type keys to clear.
    let (s, e) = series_times(&all_day, None, &day("2026-12-30"), &day("2027-01-01")).unwrap();
    assert_eq!(s, json!({ "date": "2026-12-02" }));
    assert_eq!(e, json!({ "date": "2026-12-04" }));
}

#[test]
fn a_change_in_another_zone_than_the_series_is_refused() {
    let ny_series = master(json!({ "dateTime": "2026-12-02T09:00:00-05:00", "timeZone": NY }));
    let err = refused(series_times(
        &ny_series,
        Some(HCM),
        &timed("2026-12-30T21:00:00", HCM),
        &timed("2026-12-30T22:00:00", HCM),
    ));
    assert!(err.contains(NY) && err.contains(HCM), "{err}");
    // A timed series read without a zone: its first day in its own zone is unknown.
    refused(series_times(&ny_series, None, &day("2026-12-30"), &day("2026-12-31")));
    // The payload zone differs from the zone the series was read in.
    refused(series_times(
        &weekly_master(),
        Some(HCM),
        &timed("2026-12-30T09:00:00", NY),
        &timed("2026-12-30T10:00:00", NY),
    ));
}

#[test]
fn a_dst_series_gets_a_wall_clock_not_an_offset() {
    // First day in EST (-05:00); edited from a July occurrence (EDT). Google applies the zone per week.
    let ny_series = master(json!({ "dateTime": "2026-03-01T09:00:00-05:00", "timeZone": NY }));
    let (s, e) = series_times(
        &ny_series,
        Some(NY),
        &timed("2026-07-12T10:00:00", NY),
        &timed("2026-07-12T11:00:00", NY),
    )
    .unwrap();
    assert_eq!(s, json!({ "dateTime": "2026-03-01T10:00:00", "timeZone": NY }));
    assert_eq!(e, json!({ "dateTime": "2026-03-01T11:00:00", "timeZone": NY }));
}

#[test]
fn bad_series_times_are_refused() {
    let m = weekly_master();
    let hcm = Some(HCM);
    // An offset or Z cannot be moved without a zone database.
    refused(series_times(&m, hcm, &timed("2026-12-30T15:00:00+07:00", HCM), &timed("2026-12-30T16:00:00+07:00", HCM)));
    refused(series_times(&m, hcm, &timed("2026-12-30T08:00:00Z", HCM), &timed("2026-12-30T09:00:00Z", HCM)));
    // Ends before / when it starts.
    refused(series_times(&m, hcm, &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T14:00:00", HCM)));
    refused(series_times(&m, hcm, &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T15:00:00", HCM)));
    // A date and a time mixed.
    refused(series_times(&m, hcm, &day("2026-12-30"), &timed("2026-12-30T15:00:00", HCM)));
    // End in another zone than the start; a time with no zone.
    refused(series_times(&m, hcm, &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T16:00:00", NY)));
    refused(series_times(&m, hcm, &at(json!({ "dateTime": "2026-12-30T15:00:00" })), &at(json!({ "dateTime": "2026-12-30T16:00:00" }))));
    // A series with no start.
    refused(series_times(&master(json!({})), hcm, &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T16:00:00", HCM)));
}

#[test]
fn a_master_that_is_not_a_series_is_refused() {
    let not_series: SeriesEntry = serde_json::from_value(json!({
        "id": "S", "start": { "dateTime": "2026-12-02T13:30:00+07:00", "timeZone": HCM },
    }))
    .unwrap();
    let err = refused(master_times("S", &not_series, Some(HCM), &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T16:00:00", HCM)));
    assert!(err.contains("not a recurring series"), "{err}");

    let no_start: SeriesEntry =
        serde_json::from_value(json!({ "id": "S", "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=WE"] })).unwrap();
    refused(master_times("S", &no_start, Some(HCM), &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T16:00:00", HCM)));

    let series: SeriesEntry = serde_json::from_value(json!({
        "id": "S", "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=WE"],
        "start": { "dateTime": "2026-12-02T13:30:00+07:00", "timeZone": HCM },
    }))
    .unwrap();
    let (s, _) = master_times("S", &series, Some(HCM), &timed("2026-12-30T15:00:00", HCM), &timed("2026-12-30T16:00:00", HCM)).unwrap();
    assert_eq!(s["dateTime"], "2026-12-02T15:00:00");
}

#[test]
fn the_series_is_read_in_the_zone_of_the_change() {
    let probe_start = master(json!({ "dateTime": "2026-12-30T13:30:00+07:00", "timeZone": HCM }));
    assert_eq!(read_zone(&timed("2026-12-30T09:00:00", NY), Some(&probe_start)).as_deref(), Some(NY));
    assert_eq!(read_zone(&day("2026-12-30"), Some(&probe_start)).as_deref(), Some(HCM));
    assert_eq!(read_zone(&day("2026-12-30"), None), None);
}

#[tokio::test]
async fn an_instance_update_sends_the_payload_without_a_request() {
    let payload = EventPayload {
        summary: Some("Renamed".into()),
        start: Some(timed("2026-12-30T15:00:00", HCM)),
        end: Some(timed("2026-12-30T16:00:00", HCM)),
        ..Default::default()
    };
    // No account token exists in a test: any request would fail, so Ok proves none was made.
    let (id, body) = update_target(&reqwest::Client::new(), "no-account", "primary", "S_20261230T063000Z", Scope::Instance, &payload)
        .await
        .unwrap();
    assert_eq!(id, "S_20261230T063000Z");
    // The payload as is, plus the other kind of time cleared (see `clear_other_kind`).
    let mut want = serde_json::to_value(&payload).unwrap();
    want["start"]["date"] = Value::Null;
    want["end"]["date"] = Value::Null;
    assert_eq!(body, want);
}

#[tokio::test]
async fn an_instance_delete_targets_the_given_id() {
    let id = delete_target(&reqwest::Client::new(), "no-account", "primary", "S_20261230T063000Z", Scope::Instance)
        .await
        .unwrap();
    assert_eq!(id, "S_20261230T063000Z");
}

#[test]
fn an_occurrence_update_clears_the_other_kind_of_time() {
    let mut body = json!({ "start": { "date": "2026-12-30" }, "end": { "date": "2026-12-31" }, "summary": "x" });
    clear_other_kind(&mut body);
    assert_eq!(body["start"], json!({ "date": "2026-12-30", "dateTime": null, "timeZone": null }));
    assert_eq!(body["end"], json!({ "date": "2026-12-31", "dateTime": null, "timeZone": null }));

    let mut body = json!({ "start": { "dateTime": "2026-12-30T14:00:00", "timeZone": NY } });
    clear_other_kind(&mut body);
    assert_eq!(body["start"], json!({ "dateTime": "2026-12-30T14:00:00", "timeZone": NY, "date": null }));

    // No new time: nothing is added.
    let mut body = json!({ "summary": "x" });
    clear_other_kind(&mut body);
    assert_eq!(body, json!({ "summary": "x" }));
}
