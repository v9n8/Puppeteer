use super::*;
use serde_json::json;

/// A Google event as the events list returns it, with or without a summary.
fn entry(summary: Option<&str>) -> EventEntry {
    let mut ev = json!({
        "id": "e1",
        "start": { "dateTime": "2026-12-28T09:00:00+07:00" },
        "end": { "dateTime": "2026-12-28T10:00:00+07:00" },
    });
    if let Some(s) = summary {
        ev["summary"] = json!(s);
    }
    serde_json::from_value(ev).unwrap()
}

// The UI shows its own translated placeholder for an empty title, so the
// backend must not bake an English one into the data.
#[test]
fn an_event_without_a_summary_has_an_empty_title() {
    let ev = map_event_entry(entry(None), "a", "A", "c", "C", None).unwrap();
    assert_eq!(ev.title, "");
}

#[test]
fn an_event_with_a_summary_keeps_it() {
    let ev = map_event_entry(entry(Some("Standup")), "a", "A", "c", "C", None).unwrap();
    assert_eq!(ev.title, "Standup");
}

fn map(ev: serde_json::Value) -> Option<CalEvent> {
    map_event_entry(serde_json::from_value(ev).unwrap(), "a", "A", "c", "C", None)
}

#[test]
fn a_cancelled_event_is_dropped() {
    let ev = json!({ "id": "e1", "status": "cancelled", "start": { "date": "2026-12-28" } });
    assert!(map(ev).is_none());
}

// A grid cannot place an event without a start, so it is skipped.
#[test]
fn an_event_without_a_start_is_dropped() {
    assert!(map(json!({ "id": "e1", "summary": "x" })).is_none());
    assert!(map(json!({ "id": "e1", "start": {} })).is_none());
}

#[test]
fn a_date_start_is_all_day() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "end": { "date": "2026-12-29" },
    }))
    .unwrap();
    assert!(ev.all_day);
    assert_eq!(ev.start, "2026-12-28");
    assert_eq!(ev.end, "2026-12-29");
}

#[test]
fn a_date_time_start_is_not_all_day() {
    let ev = map_event_entry(entry(None), "a", "A", "c", "C", None).unwrap();
    assert!(!ev.all_day);
    assert_eq!(ev.start, "2026-12-28T09:00:00+07:00");
}

#[test]
fn hangout_link_wins_over_conference_data() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "hangoutLink": "https://meet.google.com/hangout",
        "conferenceData": { "entryPoints": [
            { "entryPointType": "video", "uri": "https://meet.google.com/video" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link.as_deref(), Some("https://meet.google.com/hangout"));
}

#[test]
fn conference_data_gives_the_first_video_entry_point() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "conferenceData": { "entryPoints": [
            { "entryPointType": "phone", "uri": "tel:+1-555-0100" },
            { "entryPointType": "video", "uri": "https://meet.google.com/first" },
            { "entryPointType": "video", "uri": "https://meet.google.com/second" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link.as_deref(), Some("https://meet.google.com/first"));
}

#[test]
fn no_video_entry_point_means_no_meet_link() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "conferenceData": { "entryPoints": [
            { "entryPointType": "phone", "uri": "tel:+1-555-0100" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link, None);
}

#[test]
fn normalize_dt_without_a_value_is_empty_and_not_all_day() {
    assert_eq!(normalize_dt(None), (String::new(), false));
    let empty: EventDateTime = serde_json::from_value(json!({})).unwrap();
    assert_eq!(normalize_dt(Some(&empty)), (String::new(), false));
}

// Calendar ids such as `user@example.com` or `...#holiday@group...` go into
// the URL path, so reserved characters must be escaped byte by byte.
#[test]
fn urlencoding_component_escapes_reserved_and_utf8_bytes() {
    assert_eq!(urlencoding_component("a@b.com#x y"), "a%40b.com%23x%20y");
    assert_eq!(urlencoding_component("é"), "%C3%A9");
    assert_eq!(urlencoding_component("AZaz09-_.~"), "AZaz09-_.~");
}
