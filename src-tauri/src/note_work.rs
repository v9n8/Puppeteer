//! Work fields of a note (NT): deadline (date + optional time), priority and
//! status. Shared by regular notes (columns of migration 0048, commands::notes)
//! and secret notes (sealed with the title in `secret_vault::NotePlain`). Every
//! writer goes through [`NoteWork::apply`] or [`NoteWork::check`], so the rules
//! live in one place; sidecar-mcp/lib/note-fields.mjs mirrors them for MCP.

use serde::{Deserialize, Deserializer, Serialize};
use sqlx::Row;

pub const STATUSES: [&str; 3] = ["todo", "in_progress", "done"];

pub const E_DUE_DATE: &str = "invalid_due_date";
pub const E_DUE_TIME: &str = "invalid_due_time";
pub const E_TIME_NEEDS_DATE: &str = "due_time_needs_date";
pub const E_PRIORITY: &str = "invalid_priority";
pub const E_STATUS: &str = "invalid_status";

/// The four fields as stored. `None` = not set; `status: None` = not a task.
/// Dates and times are local: `YYYY-MM-DD`, `HH:mm` (24 h).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteWork {
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    pub priority: Option<i64>,
    pub status: Option<String>,
}

/// A partial write, per field: key absent = keep, `null` = clear, a value =
/// set. An empty or blank string also clears `due_date`, `due_time` and
/// `status` (for clients that cannot send null).
/// Serializes the same way: an absent key is skipped, `Some(None)` is `null`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NoteWorkPatch {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub due_date: Option<Option<String>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub due_time: Option<Option<String>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub priority: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub status: Option<Option<String>>,
}

/// A key that is present (even `null`) becomes `Some(..)`; an absent key stays
/// `None` through `#[serde(default)]`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

impl NoteWorkPatch {
    pub fn is_empty(&self) -> bool {
        self.due_date.is_none() && self.due_time.is_none() && self.priority.is_none() && self.status.is_none()
    }
}

fn text(change: &Option<Option<String>>, current: &Option<String>) -> Option<String> {
    match change {
        None => current.clone(),
        Some(None) => None,
        Some(Some(s)) if s.trim().is_empty() => None,
        Some(Some(s)) => Some(s.trim().to_string()),
    }
}

/// A real calendar date written `YYYY-MM-DD`.
pub fn valid_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// A time written `HH:mm`, 00:00 to 23:59.
pub fn valid_time(s: &str) -> bool {
    s.len() == 5 && chrono::NaiveTime::parse_from_str(s, "%H:%M").is_ok()
}

impl NoteWork {
    /// `self` with `patch` applied, or the rule the result breaks (the caller
    /// then writes nothing). Clearing the date clears the time.
    pub fn apply(&self, patch: &NoteWorkPatch) -> Result<NoteWork, String> {
        let due_date = text(&patch.due_date, &self.due_date);
        let mut due_time = text(&patch.due_time, &self.due_time);
        if due_date.is_none() && patch.due_time.is_none() {
            due_time = None;
        }
        let out = NoteWork {
            due_date,
            due_time,
            priority: match patch.priority {
                None => self.priority,
                Some(p) => p,
            },
            status: text(&patch.status, &self.status),
        };
        out.check()?;
        Ok(out)
    }

    /// The rules every stored value keeps.
    pub fn check(&self) -> Result<(), String> {
        if let Some(d) = &self.due_date {
            if !valid_date(d) {
                return Err(E_DUE_DATE.into());
            }
        }
        if let Some(t) = &self.due_time {
            if !valid_time(t) {
                return Err(E_DUE_TIME.into());
            }
            if self.due_date.is_none() {
                return Err(E_TIME_NEEDS_DATE.into());
            }
        }
        if let Some(p) = self.priority {
            if !(1..=3).contains(&p) {
                return Err(E_PRIORITY.into());
            }
        }
        if let Some(s) = &self.status {
            if !STATUSES.contains(&s.as_str()) {
                return Err(E_STATUS.into());
            }
        }
        Ok(())
    }

    /// The deadline as one string, `YYYY-MM-DD` or `YYYY-MM-DD HH:mm`: what
    /// `notes.reminded_for` and the secret reminder marks hold.
    pub fn due_key(&self) -> Option<String> {
        self.due_date.as_ref().map(|d| match &self.due_time {
            Some(t) => format!("{d} {t}"),
            None => d.clone(),
        })
    }

    /// The four columns of a `notes` row (selected under their own names).
    pub fn from_row(row: &sqlx::sqlite::SqliteRow) -> NoteWork {
        NoteWork {
            due_date: row.get("due_date"),
            due_time: row.get("due_time"),
            priority: row.get("priority"),
            status: row.get("status"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> NoteWork {
        NoteWork {
            due_date: Some("2026-12-10".into()),
            due_time: Some("17:30".into()),
            priority: Some(1),
            status: Some("todo".into()),
        }
    }

    fn patch(json: &str) -> NoteWorkPatch {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn absent_keeps_null_clears_value_sets() {
        assert_eq!(set().apply(&patch("{}")).unwrap(), set());
        let w = set().apply(&patch(r#"{"priority": 3}"#)).unwrap();
        assert_eq!((w.priority, w.status.as_deref()), (Some(3), Some("todo")));
        let w = set().apply(&patch(r#"{"status": null}"#)).unwrap();
        assert_eq!((w.status, w.priority, w.due_time.as_deref()), (None, Some(1), Some("17:30")));
        let w = set().apply(&patch(r#"{"status": ""}"#)).unwrap();
        assert_eq!(w.status, None);
    }

    #[test]
    fn clearing_the_date_clears_the_time() {
        let w = set().apply(&patch(r#"{"due_date": null}"#)).unwrap();
        assert_eq!((w.due_date, w.due_time), (None, None));
        assert_eq!(set().apply(&patch(r#"{"due_date": "", "due_time": "08:00"}"#)), Err(E_TIME_NEEDS_DATE.into()));
    }

    #[test]
    fn a_time_needs_a_date() {
        assert_eq!(NoteWork::default().apply(&patch(r#"{"due_time": "09:00"}"#)), Err(E_TIME_NEEDS_DATE.into()));
    }

    #[test]
    fn bad_values_are_refused() {
        for (json, err) in [
            (r#"{"due_date": "2026-02-30"}"#, E_DUE_DATE),
            (r#"{"due_date": "2026-13-01"}"#, E_DUE_DATE),
            (r#"{"due_date": "10/12/2026"}"#, E_DUE_DATE),
            (r#"{"due_time": "24:00"}"#, E_DUE_TIME),
            (r#"{"due_time": "9:05"}"#, E_DUE_TIME),
            (r#"{"priority": 0}"#, E_PRIORITY),
            (r#"{"priority": 4}"#, E_PRIORITY),
            (r#"{"status": "blocked"}"#, E_STATUS),
        ] {
            assert_eq!(set().apply(&patch(json)), Err(err.into()), "{json}");
        }
    }

    #[test]
    fn deadline_and_status_never_change_each_other() {
        let w = set().apply(&patch(r#"{"due_date": "2026-12-11", "due_time": null}"#)).unwrap();
        assert_eq!(w.status.as_deref(), Some("todo"));
        let w = set().apply(&patch(r#"{"status": "done"}"#)).unwrap();
        assert_eq!((w.due_date.as_deref(), w.due_time.as_deref()), (Some("2026-12-10"), Some("17:30")));
    }

    #[test]
    fn due_key_joins_date_and_time() {
        assert_eq!(set().due_key().as_deref(), Some("2026-12-10 17:30"));
        let date_only = NoteWork { due_time: None, ..set() };
        assert_eq!(date_only.due_key().as_deref(), Some("2026-12-10"));
        assert_eq!(NoteWork::default().due_key(), None);
    }

    #[test]
    fn old_json_without_the_fields_reads_as_empty() {
        let w: NoteWork = serde_json::from_str("{}").unwrap();
        assert_eq!(w, NoteWork::default());
    }
}
