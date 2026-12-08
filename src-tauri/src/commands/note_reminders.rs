//! Deadline reminders of notes (NT-07b). The main window plans them
//! (src/components/NoteReminder.vue with src/lib/noteReminders.ts): it lists
//! the notes with a deadline here, and hands each one that comes due to
//! [`note_reminder_fire`], which re-checks it, shows the OS notification and
//! marks the deadline as reminded so it fires once.
//!
//! Regular notes keep the mark in `notes.reminded_for` (it survives a restart).
//! Secret notes are sealed, so the vault commands copy only their id and work
//! fields into an in-memory cache ([`refresh_secret`]) each time the vault is
//! open; it holds no title, outlives a lock and is lost on exit, with the
//! marks. Nothing here is logged: no title, no secret entry.

use crate::db::Db;
use crate::note_work::NoteWork;
use serde::Serialize;
use sqlx::Row;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, Emitter, State};

pub const FEATURE: &str = "productivity.note_reminders";
/// Minutes before a timed deadline; parsed by the frontend only (`parseLeadMinutes`).
pub const LEAD_SETTING: &str = "notes.reminder_lead_minutes";
/// Emitted when a reminder is clicked; payload `{ kind: "note" | "secret", id }`.
pub const CLICKED_EVENT: &str = "note-reminder-clicked";

/// The answer of [`note_reminder_fire`] when the note no longer matches what was planned.
const STALE: &str = "stale";
/// A regular note without a title is named by its first line, cut to this many characters.
const TITLE_MAX_CHARS: usize = 80;

/// A note with a deadline that is not done, as the scheduler plans it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReminderSource {
    /// "note" | "secret"
    pub kind: &'static str,
    pub id: String,
    /// Regular note: its title, else its first non-blank line. Secret note: always `None`.
    pub title: Option<String>,
    pub due_date: String,
    pub due_time: Option<String>,
    pub status: Option<String>,
    /// Already reminded for this exact deadline.
    pub reminded: bool,
}

#[derive(Clone, Serialize)]
struct Clicked {
    kind: &'static str,
    id: String,
}

/// A secret note as the cache keeps it: never a title or content.
#[derive(Debug, Clone, Serialize)]
struct SecretDue {
    id: String,
    work: NoteWork,
}

/// The secret notes seen at the last vault read, and the `(id, due_key)` pairs reminded.
#[derive(Default)]
struct SecretCache {
    dues: Vec<SecretDue>,
    marks: HashSet<(String, String)>,
}

impl SecretCache {
    fn refresh(&mut self, metas: &[crate::secret_vault::SecretNoteMeta]) {
        self.dues = metas.iter().map(|m| SecretDue { id: m.id.clone(), work: m.work.clone() }).collect();
    }

    fn sources(&self) -> Vec<ReminderSource> {
        self.dues
            .iter()
            .filter(|d| is_open(&d.work))
            .filter_map(|d| {
                let key = d.work.due_key()?;
                Some(ReminderSource {
                    kind: "secret",
                    id: d.id.clone(),
                    title: None,
                    due_date: d.work.due_date.clone()?,
                    due_time: d.work.due_time.clone(),
                    status: d.work.status.clone(),
                    reminded: self.marks.contains(&(d.id.clone(), key)),
                })
            })
            .collect()
    }

    /// Mark `id` as reminded for `key` when it still has that open deadline, else [`STALE`].
    fn claim(&mut self, id: &str, key: &str) -> Result<(), String> {
        let due = self.dues.iter().find(|d| d.id == id).ok_or(STALE)?;
        if !is_open(&due.work) || due.work.due_key().as_deref() != Some(key) {
            return Err(STALE.into());
        }
        if !self.marks.insert((id.to_string(), key.to_string())) {
            return Err(STALE.into());
        }
        Ok(())
    }
}

static SECRET: LazyLock<Mutex<SecretCache>> = LazyLock::new(Mutex::default);

fn secret_cache() -> std::sync::MutexGuard<'static, SecretCache> {
    SECRET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Replace the secret notes the reminders know with `metas` (the vault is open).
/// Called by the vault commands; keeps only ids and work fields.
pub fn refresh_secret(metas: &[crate::secret_vault::SecretNoteMeta]) {
    secret_cache().refresh(metas);
}

/// A deadline that is still to be reminded: set, and not done.
fn is_open(work: &NoteWork) -> bool {
    work.due_date.is_some() && work.status.as_deref() != Some("done")
}

/// The title, else the first non-blank line of the content, at most [`TITLE_MAX_CHARS`].
fn display_title(title: &str, content: &str) -> Option<String> {
    let line = Some(title.trim())
        .filter(|t| !t.is_empty())
        .or_else(|| content.lines().map(str::trim).find(|l| !l.is_empty()))?;
    Some(line.chars().take(TITLE_MAX_CHARS).collect())
}

async fn regular_sources(db: &Db) -> Result<Vec<ReminderSource>, String> {
    // The content is only needed to name a note without a title.
    let rows = sqlx::query(
        "SELECT id, title, CASE WHEN trim(title) = '' THEN content ELSE '' END AS content, \
         due_date, due_time, priority, status, reminded_for FROM notes \
         WHERE due_date IS NOT NULL AND (status IS NULL OR status <> 'done') \
         ORDER BY due_date, due_time",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let work = NoteWork::from_row(row);
            let key = work.due_key()?;
            let reminded_for: Option<String> = row.get("reminded_for");
            Some(ReminderSource {
                kind: "note",
                id: row.get("id"),
                title: display_title(&row.get::<String, _>("title"), &row.get::<String, _>("content")),
                due_date: work.due_date?,
                due_time: work.due_time,
                status: work.status,
                reminded: reminded_for.as_deref() == Some(key.as_str()),
            })
        })
        .collect())
}

/// Notes with a deadline that is not done: regular ones while Notes is on, the
/// cached secret ones while the vault is on.
#[tauri::command]
pub async fn note_reminders_list(db: State<'_, Db>) -> Result<Vec<ReminderSource>, String> {
    note_reminders_list_inner(db.inner()).await
}

pub async fn note_reminders_list_inner(db: &Db) -> Result<Vec<ReminderSource>, String> {
    crate::features::require(db, FEATURE).await?;
    let mut out = Vec::new();
    if crate::features::is_on(db, super::notes::FEATURE).await {
        out = regular_sources(db).await?;
    }
    if crate::features::is_on(db, super::secret_vault::FEATURE).await {
        out.extend(secret_cache().sources());
    }
    Ok(out)
}

/// Mark the regular note `id` as reminded for `key`, in one statement, only
/// while it still has that deadline, is not done and was not reminded for it.
/// `updated_at` stays: a reminder is not an edit.
async fn claim_regular(db: &Db, id: &str, key: &str) -> Result<(), String> {
    let done = sqlx::query(
        "UPDATE notes SET reminded_for = ? WHERE id = ? AND due_date IS NOT NULL \
         AND (CASE WHEN due_time IS NULL THEN due_date ELSE due_date || ' ' || due_time END) = ? \
         AND (status IS NULL OR status <> 'done') AND reminded_for IS NOT ?",
    )
    .bind(key)
    .bind(id)
    .bind(key)
    .bind(key)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    if done.rows_affected() == 0 {
        return Err(STALE.into());
    }
    Ok(())
}

/// Re-check the note and mark its deadline (`Err("stale")` when it is gone,
/// done, has another deadline or was already reminded for this one).
async fn claim(db: &Db, kind: &str, id: &str, key: &str) -> Result<&'static str, String> {
    crate::features::require(db, FEATURE).await?;
    match kind {
        "note" => {
            crate::features::require(db, super::notes::FEATURE).await?;
            claim_regular(db, id, key).await?;
            Ok("note")
        }
        "secret" => {
            crate::features::require(db, super::secret_vault::FEATURE).await?;
            secret_cache().claim(id, key)?;
            Ok("secret")
        }
        _ => Err(format!("unknown note kind: {kind}")),
    }
}

/// Show the reminder of a note whose deadline came due. `title` / `body` are
/// the text the frontend built (a secret note's carries no title). The click
/// raises the main window and emits [`CLICKED_EVENT`].
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn note_reminder_fire(
    app: AppHandle,
    db: State<'_, Db>,
    kind: String,
    id: String,
    due_date: String,
    due_time: Option<String>,
    title: String,
    body: String,
) -> Result<(), String> {
    let planned = NoteWork { due_date: Some(due_date), due_time, ..NoteWork::default() };
    let key = planned.due_key().unwrap_or_default();
    let kind = claim(db.inner(), &kind, &id, &key).await?;
    super::notifications::show_clickable(app, title, body, "note reminder", move |app| {
        let _ = app.emit(CLICKED_EVENT, Clicked { kind, id });
    });
    Ok(())
}

#[cfg(test)]
#[path = "note_reminders_tests.rs"]
mod tests;
