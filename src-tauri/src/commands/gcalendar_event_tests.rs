// Tests assert on the serialized JSON: those are the names the frontend reads
// and the body a PATCH sends to Google.
use super::super::*;
use serde_json::{json, Value};

fn map(ev: Value) -> Value {
    let mapped = map_event_entry(
        serde_json::from_value(ev).unwrap(),
        "a",
        "A",
        "c",
        "C",
        None,
    );
    serde_json::to_value(mapped.unwrap()).unwrap()
}

/// The guest / reminder fields of a mapped event; a missing key fails the test.
fn guest_fields(v: &Value) -> Value {
    let keys = [
        "attendees",
        "organizer_email",
        "recurring_event_id",
        "time_zone",
        "reminders",
        "self_response",
    ];
    let mut out = serde_json::Map::new();
    for k in keys {
        let field = v.get(k).unwrap_or_else(|| panic!("CalEvent has no `{k}`"));
        out.insert(k.to_string(), field.clone());
    }
    Value::Object(out)
}

#[test]
fn an_event_with_guests_maps_every_c1_field() {
    let v = map(json!({
        "id": "e1_20261228T020000Z",
        "summary": "Sync",
        "start": { "dateTime": "2026-12-28T09:00:00+07:00", "timeZone": "Asia/Ho_Chi_Minh" },
        "end": { "dateTime": "2026-12-28T10:00:00+07:00", "timeZone": "Asia/Ho_Chi_Minh" },
        "recurringEventId": "e1",
        "organizer": { "email": "me@x.com", "self": true },
        "attendees": [
            { "email": "me@x.com", "displayName": "Me", "responseStatus": "accepted", "organizer": true, "self": true },
            { "email": "b@x.com", "responseStatus": "declined", "optional": true, "comment": "Away", "additionalGuests": 2 },
            { "email": "room@resource.calendar.google.com", "responseStatus": "accepted", "resource": true },
            { "email": "c@x.com" }
        ],
        "reminders": {
            "useDefault": false,
            "overrides": [{ "method": "popup", "minutes": 10 }, { "method": "email", "minutes": 60 }]
        }
    }));
    let guest =
        |email: &str, name: Value, status: &str, flags: [bool; 4], comment: Value, extra: i64| {
            json!({
                "email": email,
                "display_name": name,
                "response_status": status,
                "organizer": flags[0],
                "is_self": flags[1],
                "optional": flags[2],
                "resource": flags[3],
                "comment": comment,
                "additional_guests": extra,
            })
        };
    assert_eq!(
        guest_fields(&v),
        json!({
            "attendees": [
                guest("me@x.com", json!("Me"), "accepted", [true, true, false, false], Value::Null, 0),
                guest("b@x.com", Value::Null, "declined", [false, false, true, false], json!("Away"), 2),
                guest("room@resource.calendar.google.com", Value::Null, "accepted", [false, false, false, true], Value::Null, 0),
                guest("c@x.com", Value::Null, "needsAction", [false; 4], Value::Null, 0),
            ],
            "organizer_email": "me@x.com",
            "recurring_event_id": "e1",
            "time_zone": "Asia/Ho_Chi_Minh",
            "reminders": {
                "use_default": false,
                "overrides": [{ "method": "popup", "minutes": 10 }, { "method": "email", "minutes": 60 }]
            },
            "self_response": "accepted",
        })
    );
}

// An all-day event has no `start.timeZone`; a solo event has no guest list.
#[test]
fn an_event_without_those_fields_maps_to_empty_and_null() {
    let v = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "end": { "date": "2026-12-29" },
    }));
    assert_eq!(
        guest_fields(&v),
        json!({
            "attendees": [],
            "organizer_email": null,
            "recurring_event_id": null,
            "time_zone": null,
            "reminders": null,
            "self_response": null,
        })
    );
}

// An event someone else created: the organizer is not on the guest list and
// the calendar owner is not either.
#[test]
fn guests_without_a_self_entry_leave_self_response_null() {
    let v = map(json!({
        "id": "e1",
        "start": { "dateTime": "2026-12-28T09:00:00Z" },
        "organizer": { "email": "boss@x.com" },
        "attendees": [{ "email": "a@x.com", "responseStatus": "tentative" }],
    }));
    let f = guest_fields(&v);
    assert_eq!(f["organizer_email"], json!("boss@x.com"));
    assert_eq!(f["self_response"], Value::Null);
    assert_eq!(f["attendees"].as_array().map(Vec::len), Some(1));
    assert_eq!(f["attendees"][0]["response_status"], json!("tentative"));
    assert_eq!(f["attendees"][0]["organizer"], json!(false));
    assert_eq!(f["attendees"][0]["is_self"], json!(false));
}

// A guest without an email cannot be keyed or sent back; a reminder without a
// method cannot be sent back either. Neither may blank the calendar.
#[test]
fn partial_guest_or_reminder_data_never_fails_the_parse() {
    let v = map(json!({
        "id": "e1",
        "start": { "dateTime": "2026-12-28T09:00:00Z" },
        "attendees": [{}, { "email": "a@x.com" }],
        "reminders": { "overrides": [{ "minutes": 5 }, { "method": "popup" }] },
    }));
    let f = guest_fields(&v);
    assert_eq!(f["attendees"].as_array().map(Vec::len), Some(1));
    assert_eq!(f["attendees"][0]["email"], json!("a@x.com"));
    assert_eq!(
        f["reminders"],
        json!({ "use_default": false, "overrides": [{ "method": "popup", "minutes": 0 }] })
    );
}

// Google's PATCH replaces the whole attendee list, so every field of a kept
// guest must survive the trip through the backend.
#[test]
fn an_attendee_payload_keeps_its_fields_and_skips_none() {
    let full = json!({
        "email": "b@x.com",
        "displayName": "B",
        "responseStatus": "declined",
        "organizer": false,
        "optional": true,
        "resource": true,
        "comment": "Away",
        "additionalGuests": 2,
    });
    let a: Attendee = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(serde_json::to_value(a).unwrap(), full);

    let bare: Attendee = serde_json::from_value(json!({ "email": "n@x.com" })).unwrap();
    assert_eq!(
        serde_json::to_value(bare).unwrap(),
        json!({ "email": "n@x.com" })
    );
}

// A PATCH merges objects: without `overrides: []`, switching to the default
// reminders would keep the old overrides.
#[test]
fn a_reminders_payload_always_sends_overrides() {
    let r: Reminders = serde_json::from_value(json!({ "useDefault": true })).unwrap();
    assert_eq!(
        serde_json::to_value(r).unwrap(),
        json!({ "useDefault": true, "overrides": [] })
    );
}
