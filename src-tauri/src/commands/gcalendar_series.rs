//! The write options of the event commands (who Google mails, this occurrence
//! or the whole series) and the series side of an update / delete.
//!
//! The grid lists expanded occurrences, so an "all events" write starts from an
//! occurrence id. The series id is read from Google (the occurrence's
//! `recurringEventId`), never taken from the caller. A time change is moved onto
//! the series' first day: only the time of day, the length and the all-day flag
//! change, so the series keeps its days.
//!
//! No zone database here: times go to Google as a wall clock plus `timeZone`, and
//! Google applies the zone's rules (DST) to every occurrence. The frontend has
//! already expressed the new time in the event's zone; a change in another zone
//! than the series' is refused, nothing written.

use chrono::{Duration, NaiveDate, NaiveDateTime};
use serde::Deserialize;
use serde_json::{json, Value};

use super::error::{check_reply, FetchError};
use super::{
    send_authed_coded, urlencoding_component, EventDateTime, EventDateTimePayload, EventPayload,
    EVENTS_BASE,
};

/// The options of a create / update / delete (camelCase from the frontend).
/// Absent → `all` / `instance`, the behaviour before options existed. Any other
/// value fails the command's argument parse, so no free string reaches Google.
#[derive(Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WriteOptions {
    #[serde(default)]
    pub send_updates: SendUpdates,
    /// Ignored by create.
    #[serde(default)]
    pub scope: Scope,
}

/// Google's `sendUpdates`: whether the guests get an email about the write.
#[derive(Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendUpdates {
    #[default]
    #[serde(rename = "all")]
    All,
    #[serde(rename = "none")]
    Nobody,
}

impl SendUpdates {
    pub(super) fn as_query(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Nobody => "none",
        }
    }
}

/// The event id given, or the whole series it is one occurrence of.
#[derive(Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Instance,
    Series,
}

/// The fields of a fetched event a series write needs.
#[derive(Deserialize)]
struct SeriesEntry {
    #[serde(default, rename = "recurringEventId")]
    recurring_event_id: Option<String>,
    #[serde(default)]
    start: Option<EventDateTime>,
    #[serde(default)]
    recurrence: Vec<String>,
}

fn fail(detail: impl std::fmt::Display) -> String {
    format!("calendar_failed: {detail}")
}

fn zone_mismatch(series: &str, change: &str) -> String {
    fail(format!("the series runs in {series}, the change in {change}"))
}

/// The id a write goes to: the given one, or the series read from Google.
fn target_id(scope: Scope, event_id: &str, recurring_event_id: Option<&str>) -> Result<String, String> {
    match scope {
        Scope::Instance => Ok(event_id.to_string()),
        Scope::Series => recurring_event_id
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| fail(format!("event {event_id} is not one occurrence of a recurring series"))),
    }
}

/// The zone the series is read in, so its first day comes back in that zone:
/// the new time's zone, else (a new all-day value) the occurrence's own.
fn read_zone(start: &EventDateTimePayload, probe_start: Option<&EventDateTime>) -> Option<String> {
    if start.date_time.is_some() {
        return start.time_zone.clone();
    }
    probe_start.and_then(|s| s.time_zone.clone())
}

/// The series' new start / end, after checking the event read is a series.
fn master_times(
    id: &str,
    master: &SeriesEntry,
    read_tz: Option<&str>,
    start: &EventDateTimePayload,
    end: &EventDateTimePayload,
) -> Result<(Value, Value), String> {
    if master.recurrence.is_empty() {
        return Err(fail(format!("event {id} is not a recurring series")));
    }
    let master_start = master.start.as_ref().ok_or_else(|| fail("the series has no start"))?;
    series_times(master_start, read_tz, start, end)
}

fn parse_date(v: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d").ok()
}

fn local_time(v: &str) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(v, "%Y-%m-%dT%H:%M:%S").map_err(|_| fail("a series time must be a local time"))
}

/// The new time of day, length and all-day flag of `start` / `end`, placed on
/// the series' first day. `master_start` was read in `read_tz` (Google writes
/// `dateTime` in the requested zone), so its date part is that day in the zone.
/// A switch between all-day and timed clears the old kind's keys with `null`:
/// PATCH merges the `start` object.
fn series_times(
    master_start: &EventDateTime,
    read_tz: Option<&str>,
    start: &EventDateTimePayload,
    end: &EventDateTimePayload,
) -> Result<(Value, Value), String> {
    let (first_day, series_tz) = match (&master_start.date_time, &master_start.date) {
        (Some(dt), _) => {
            let tz = read_tz.ok_or_else(|| fail("the series time zone is unknown"))?;
            if let Some(m) = master_start.time_zone.as_deref().filter(|m| *m != tz) {
                return Err(zone_mismatch(m, tz));
            }
            let day = dt.get(..10).and_then(parse_date).ok_or_else(|| fail("the series start is not a date"))?;
            (day, Some(tz))
        }
        (None, Some(d)) => (parse_date(d).ok_or_else(|| fail("the series start is not a date"))?, None),
        (None, None) => return Err(fail("the series has no start")),
    };

    match (start, end) {
        (
            EventDateTimePayload { date: Some(a), date_time: None, .. },
            EventDateTimePayload { date: Some(b), date_time: None, .. },
        ) => {
            let (a, b) = parse_date(a).zip(parse_date(b)).ok_or_else(|| fail("a series date is not a date"))?;
            // Google's end date is exclusive: one day at least.
            let days = (b - a).num_days().max(1);
            let mut s = json!({ "date": first_day.format("%Y-%m-%d").to_string() });
            let mut e = json!({ "date": (first_day + Duration::days(days)).format("%Y-%m-%d").to_string() });
            if series_tz.is_some() {
                for v in [&mut s, &mut e] {
                    v["dateTime"] = Value::Null;
                    v["timeZone"] = Value::Null;
                }
            }
            Ok((s, e))
        }
        (
            EventDateTimePayload { date_time: Some(a), date: None, time_zone: zone, .. },
            EventDateTimePayload { date_time: Some(b), date: None, time_zone: end_zone, .. },
        ) => {
            let zone = zone.as_deref().ok_or_else(|| fail("a series time needs its time zone"))?;
            if end_zone.as_deref().is_some_and(|z| z != zone) {
                return Err(fail("start and end are in different time zones"));
            }
            if let Some(tz) = series_tz.filter(|tz| *tz != zone) {
                return Err(zone_mismatch(tz, zone));
            }
            let (a, b) = (local_time(a)?, local_time(b)?);
            let length = b - a;
            if length <= Duration::zero() {
                return Err(fail("the event ends before it starts"));
            }
            // Wall-clock length: an overnight or multi-day event keeps its end.
            let s = first_day.and_time(a.time());
            let e = s + length;
            let at = |t: NaiveDateTime| {
                let mut v = json!({ "dateTime": t.format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": zone });
                if series_tz.is_none() {
                    v["date"] = Value::Null;
                }
                v
            };
            Ok((at(s), at(e)))
        }
        _ => Err(fail("start and end must both be dates or both be times")),
    }
}

/// GET one event, read in `read_tz` when given. Errors are coded write errors.
async fn get_event(
    client: &reqwest::Client,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    read_tz: Option<&str>,
) -> Result<SeriesEntry, String> {
    let url = format!(
        "{EVENTS_BASE}/{}/events/{}",
        urlencoding_component(calendar_id),
        urlencoding_component(event_id)
    );
    let resp = send_authed_coded(client, account_id, |tok| {
        let req = client.get(&url).bearer_auth(tok);
        match read_tz {
            Some(tz) => req.query(&[("timeZone", tz)]),
            None => req,
        }
    })
    .await
    .map_err(|e| e.context("Read event request failed").into_write_error())?;
    check_reply(resp, "Read event rejected")
        .await
        .map_err(FetchError::into_write_error)?
        .json::<SeriesEntry>()
        .await
        .map_err(|e| FetchError::from_reqwest("Failed to parse event", e).into_write_error())
}

/// PATCH merges the `start` / `end` objects, so a new all-day value clears the
/// event's `dateTime` / `timeZone` and a new timed value its `date`: an event
/// switched between all-day and timed would otherwise keep both and be refused.
/// Clearing a key the event does not have changes nothing.
fn clear_other_kind(body: &mut Value) {
    for key in ["start", "end"] {
        let Some(at) = body.get_mut(key).and_then(Value::as_object_mut) else { continue };
        if at.contains_key("date") {
            at.insert("dateTime".into(), Value::Null);
            at.insert("timeZone".into(), Value::Null);
        } else if at.contains_key("dateTime") {
            at.insert("date".into(), Value::Null);
        }
    }
}

/// The id and body of an update. `Instance` sends the payload to the given id
/// without a request; `Series` reads the series id (and, for a time change, the
/// series itself) from Google first.
pub(super) async fn update_target(
    client: &reqwest::Client,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    scope: Scope,
    payload: &EventPayload,
) -> Result<(String, Value), String> {
    let mut body = serde_json::to_value(payload).map_err(|e| fail(format!("could not encode the event: {e}")))?;
    if scope == Scope::Instance {
        clear_other_kind(&mut body);
        return Ok((event_id.to_string(), body));
    }
    let probe = get_event(client, account_id, calendar_id, event_id, None).await?;
    let id = target_id(Scope::Series, event_id, probe.recurring_event_id.as_deref())?;
    match (&payload.start, &payload.end) {
        (None, None) => {}
        (Some(start), Some(end)) => {
            let read_tz = read_zone(start, probe.start.as_ref());
            let master = get_event(client, account_id, calendar_id, &id, read_tz.as_deref()).await?;
            let (s, e) = master_times(&id, &master, read_tz.as_deref(), start, end)?;
            body["start"] = s;
            body["end"] = e;
        }
        _ => return Err(fail("a series time change needs both start and end")),
    }
    Ok((id, body))
}

/// The id a delete goes to: the given one, or the series read from Google.
pub(super) async fn delete_target(
    client: &reqwest::Client,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    scope: Scope,
) -> Result<String, String> {
    if scope == Scope::Instance {
        return Ok(event_id.to_string());
    }
    let probe = get_event(client, account_id, calendar_id, event_id, None).await?;
    target_id(Scope::Series, event_id, probe.recurring_event_id.as_deref())
}

#[cfg(test)]
#[path = "gcalendar_series_tests.rs"]
mod tests;
