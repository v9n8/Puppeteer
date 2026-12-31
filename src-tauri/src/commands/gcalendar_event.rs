//! Guests, organizer and Google reminders of a calendar event (read side).
//!
//! Every field is optional on the wire: a partial guest or reminder entry must
//! never fail the parse of a whole events page (that would blank a calendar).

use serde::{Deserialize, Serialize};

use super::ReminderOverride;

#[derive(Deserialize)]
pub(super) struct AttendeeEntry {
    #[serde(default)]
    email: Option<String>,
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
    #[serde(default, rename = "responseStatus")]
    response_status: Option<String>,
    #[serde(default)]
    organizer: bool,
    #[serde(default, rename = "self")]
    is_self: bool,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    resource: bool,
    #[serde(default)]
    comment: Option<String>,
    #[serde(default, rename = "additionalGuests")]
    additional_guests: i64,
}

#[derive(Deserialize)]
pub(super) struct OrganizerEntry {
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RemindersEntry {
    #[serde(default, rename = "useDefault")]
    use_default: bool,
    #[serde(default)]
    overrides: Vec<ReminderOverrideEntry>,
}

#[derive(Deserialize)]
pub(super) struct ReminderOverrideEntry {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    minutes: i64,
}

/// One guest of an event. Carries every field an edit must send back, since
/// Google's PATCH replaces the whole attendee list.
#[derive(Serialize)]
pub struct CalAttendee {
    pub email: String,
    pub display_name: Option<String>,
    /// "needsAction" | "declined" | "tentative" | "accepted"; "needsAction" when Google omits it.
    pub response_status: String,
    pub organizer: bool,
    pub is_self: bool,
    pub optional: bool,
    /// A room or other resource, not a person.
    pub resource: bool,
    pub comment: Option<String>,
    pub additional_guests: i64,
}

/// The event's Google reminders (popup / email sent by Google itself).
#[derive(Serialize)]
pub struct CalReminders {
    pub use_default: bool,
    pub overrides: Vec<ReminderOverride>,
}

/// The guest-related fields of a `CalEvent`.
pub(super) struct People {
    pub attendees: Vec<CalAttendee>,
    pub organizer_email: Option<String>,
    /// `response_status` of the calendar owner's own entry, if they are a guest.
    pub self_response: Option<String>,
}

pub(super) fn people(entries: Vec<AttendeeEntry>, organizer: Option<OrganizerEntry>) -> People {
    // A guest without an email can be neither shown by name nor sent back.
    let attendees: Vec<CalAttendee> = entries
        .into_iter()
        .filter_map(|a| {
            Some(CalAttendee {
                email: a.email.filter(|e| !e.is_empty())?,
                display_name: a.display_name,
                response_status: a
                    .response_status
                    .unwrap_or_else(|| "needsAction".to_string()),
                organizer: a.organizer,
                is_self: a.is_self,
                optional: a.optional,
                resource: a.resource,
                comment: a.comment,
                additional_guests: a.additional_guests,
            })
        })
        .collect();
    let self_response = attendees
        .iter()
        .find(|a| a.is_self)
        .map(|a| a.response_status.clone());
    People {
        attendees,
        organizer_email: organizer.and_then(|o| o.email),
        self_response,
    }
}

pub(super) fn reminders(r: RemindersEntry) -> CalReminders {
    let overrides = r
        .overrides
        .into_iter()
        .filter_map(|o| {
            Some(ReminderOverride {
                method: o.method?,
                minutes: o.minutes,
            })
        })
        .collect();
    CalReminders {
        use_default: r.use_default,
        overrides,
    }
}

#[cfg(test)]
#[path = "gcalendar_event_tests.rs"]
mod tests;
