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
