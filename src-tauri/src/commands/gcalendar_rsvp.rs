//! Answer an invitation (yes / maybe / no) on a Google Calendar event.
//!
//! The answer is the `responseStatus` of the calendar owner's own (`self`) guest
//! entry. Google's PATCH replaces the whole attendee list, so the event is read
//! fresh and its list is sent back as raw JSON with only that one field changed:
//! every other guest and every field Google sent (`comment`, `additionalGuests`,
//! keys this app does not model) comes back as it was.

use serde_json::{json, Value};
use tauri::State;

use crate::db::Db;

use super::error::{check_reply, FetchError};
use super::{require, send_authed_coded, urlencoding_component, EVENTS_BASE};

/// App setting: "1" (default) hides the events the user declined from the grid,
/// "0" shows them faded and struck through.
pub const HIDE_DECLINED_KEY: &str = "calendar.hide_declined";

/// Set the user's answer on one event (the instance shown, for a recurring one).
/// `send_updates` is Google's `sendUpdates` ("all" when absent): who is mailed.
#[tauri::command]
pub async fn respond_google_calendar_event(
    db: State<'_, Db>,
    account_id: String,
    calendar_id: String,
    event_id: String,
    response: String,
    send_updates: Option<String>,
) -> Result<(), String> {
    require(db.inner()).await?;
    let response = parse_response(&response)?;
    let send_updates = parse_send_updates(send_updates.as_deref())?;
    let client = reqwest::Client::new();
    let url = format!(
        "{EVENTS_BASE}/{}/events/{}",
        urlencoding_component(&calendar_id),
        urlencoding_component(&event_id)
    );

    let resp = send_authed_coded(&client, &account_id, |tok| client.get(&url).bearer_auth(tok))
        .await
        .map_err(|e| e.context("Read event request failed").into_write_error())?;
    let event: Value = check_reply(resp, "Read event rejected")
        .await
        .map_err(FetchError::into_write_error)?
        .json()
        .await
        .map_err(|e| FetchError::from_reqwest("Failed to parse event", e).into_write_error())?;
    let patch = rsvp_patch(&event, response)?;

    let resp = send_authed_coded(&client, &account_id, |tok| {
        let req = client
            .patch(&url)
            .bearer_auth(tok)
            .query(&[("sendUpdates", send_updates)])
            .json(&patch.body);
        // A guest the organizer adds between our read and this write would be
        // dropped by the list we send; with the read's etag Google refuses (412).
        match &patch.etag {
            Some(etag) => req.header(reqwest::header::IF_MATCH, etag),
            None => req,
        }
    })
    .await
    .map_err(|e| e.context("Answer invitation request failed").into_write_error())?;
    check_reply(resp, "Answer invitation rejected")
        .await
        .map(drop)
        .map_err(FetchError::into_write_error)
}

fn parse_response(v: &str) -> Result<&'static str, String> {
    match v {
        "accepted" => Ok("accepted"),
        "tentative" => Ok("tentative"),
        "declined" => Ok("declined"),
        _ => Err(format!("calendar_failed: invalid response '{v}'")),
    }
}

fn parse_send_updates(v: Option<&str>) -> Result<&'static str, String> {
    match v {
        None | Some("all") => Ok("all"),
        Some("none") => Ok("none"),
        Some(other) => Err(format!("calendar_failed: invalid sendUpdates '{other}'")),
    }
}

/// The PATCH that answers: its body and the etag of the event it was built from.
struct RsvpPatch {
    body: Value,
    etag: Option<String>,
}

fn rsvp_patch(event: &Value, response: &str) -> Result<RsvpPatch, String> {
    let attendees = event
        .get("attendees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let attendees = set_self_response(attendees, response)?;
    let omitted = event.get("attendeesOmitted").and_then(Value::as_bool) == Some(true);
    let body = if omitted {
        // Google sent only part of the guest list: sent back as the whole list it
        // would remove everyone else. With the flag Google changes only our answer.
        let own: Vec<Value> = attendees.into_iter().filter(is_self).collect();
        json!({ "attendees": own, "attendeesOmitted": true })
    } else {
        json!({ "attendees": attendees })
    };
    let etag = event.get("etag").and_then(Value::as_str).map(str::to_string);
    Ok(RsvpPatch { body, etag })
}

fn is_self(attendee: &Value) -> bool {
    attendee.get("self").and_then(Value::as_bool) == Some(true)
}

/// The attendee list with only the `self` entry's `responseStatus` changed.
fn set_self_response(mut attendees: Vec<Value>, response: &str) -> Result<Vec<Value>, String> {
    let own = attendees
        .iter_mut()
        .find(|a| is_self(a))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "calendar_failed: not an attendee".to_string())?;
    own.insert("responseStatus".to_string(), Value::String(response.to_string()));
    Ok(attendees)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guests() -> Vec<Value> {
        vec![
            json!({ "email": "boss@x.com", "organizer": true, "responseStatus": "accepted" }),
            json!({ "email": "me@x.com", "self": true, "responseStatus": "needsAction", "optional": true,
                    "comment": "late", "additionalGuests": 1 }),
            json!({ "email": "room@x.com", "resource": true, "responseStatus": "accepted",
                    "someFutureField": { "a": 1 } }),
            json!({ "email": "pal@x.com", "responseStatus": "tentative", "displayName": "Pal",
                    "additionalGuests": 2, "comment": "maybe" }),
        ]
    }

    #[test]
    fn flips_only_the_self_entry_and_keeps_every_field() {
        let before = guests();
        let after = set_self_response(before.clone(), "declined").unwrap();
        assert_eq!(after.len(), before.len());
        for i in [0, 2, 3] {
            assert_eq!(after[i], before[i], "guest {i} must come back unchanged");
        }
        let mut own = before[1].clone();
        own["responseStatus"] = json!("declined");
        assert_eq!(after[1], own);
    }

    #[test]
    fn no_self_entry_is_not_an_attendee_error() {
        let others: Vec<Value> = guests().into_iter().filter(|a| !is_self(a)).collect();
        let err = set_self_response(others, "accepted").unwrap_err();
        assert!(err.starts_with("calendar_failed:"), "{err}");
        assert!(err.contains("not an attendee"), "{err}");
    }

    #[test]
    fn self_false_does_not_count() {
        let list = vec![json!({ "email": "me@x.com", "self": false, "responseStatus": "needsAction" })];
        assert!(set_self_response(list, "accepted").is_err());
    }

    #[test]
    fn rejects_an_unknown_response() {
        assert_eq!(parse_response("accepted"), Ok("accepted"));
        assert_eq!(parse_response("tentative"), Ok("tentative"));
        assert_eq!(parse_response("declined"), Ok("declined"));
        for bad in ["needsAction", "", "ACCEPTED", "yes"] {
            assert!(parse_response(bad).unwrap_err().starts_with("calendar_failed:"), "{bad}");
        }
    }

    #[test]
    fn send_updates_defaults_to_all_and_rejects_others() {
        assert_eq!(parse_send_updates(None), Ok("all"));
        assert_eq!(parse_send_updates(Some("all")), Ok("all"));
        assert_eq!(parse_send_updates(Some("none")), Ok("none"));
        assert!(parse_send_updates(Some("externalOnly")).unwrap_err().starts_with("calendar_failed:"));
    }

    #[test]
    fn patch_sends_only_the_attendees_and_keeps_the_etag() {
        let event = json!({ "id": "e1", "etag": "\"3181\"", "summary": "Sync", "attendees": guests() });
        let patch = rsvp_patch(&event, "tentative").unwrap();
        let body = patch.body.as_object().unwrap();
        assert_eq!(body.keys().collect::<Vec<_>>(), vec!["attendees"]);
        let sent = body["attendees"].as_array().unwrap();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[1]["responseStatus"], "tentative");
        assert_eq!(patch.etag.as_deref(), Some("\"3181\""));
    }

    #[test]
    fn an_event_without_etag_sends_no_if_match() {
        let event = json!({ "attendees": guests() });
        assert_eq!(rsvp_patch(&event, "accepted").unwrap().etag, None);
    }

    #[test]
    fn a_partial_guest_list_sends_only_the_own_entry_with_the_flag() {
        let event = json!({ "etag": "\"9\"", "attendeesOmitted": true, "attendees": [
            { "email": "boss@x.com", "organizer": true, "responseStatus": "accepted" },
            { "email": "me@x.com", "self": true, "responseStatus": "needsAction", "comment": "hi" },
        ] });
        let patch = rsvp_patch(&event, "accepted").unwrap();
        assert_eq!(
            patch.body,
            json!({ "attendeesOmitted": true, "attendees": [
                { "email": "me@x.com", "self": true, "responseStatus": "accepted", "comment": "hi" },
            ] })
        );
    }

    #[test]
    fn an_event_without_guests_is_not_an_attendee() {
        let err = rsvp_patch(&json!({ "id": "e1" }), "accepted").err().unwrap();
        assert!(err.contains("not an attendee"), "{err}");
    }
}
