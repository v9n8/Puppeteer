//! Deadline reminders of notes (NT-07b). The main window plans them
//! (src/components/NoteReminder.vue with src/lib/noteReminders.ts): it lists
//! the notes with a deadline here, and hands each one that comes due to
//! [`note_reminder_fire`], which re-checks it, shows the OS notification and,
//! only once the OS accepted it, marks the deadline as reminded so it fires once.
//! The notification title is the fixed label of the kind; the body is built
//! here from the stored note, never from free text the caller passes.
//!
//! Regular notes keep the mark in `notes.reminded_for`. Secret notes are
//! sealed, so the vault commands copy only their id and work fields into an
//! in-memory cache ([`refresh_secret`]) each time the vault is open; it holds
//! no title, outlives a lock and is lost on exit. Their marks are opaque
//! hashes in SQLite (`note_reminder_marks`), so they survive a restart. The
//! deliberate exception: a note whose owner turned on its public deadline
//! reminder also has an opaque handle and its deadline in SQLite on this
//! device (`note_reminder_public`), listed as kind `secret_public` so it fires
//! while the vault is locked; once the vault was read the cache reminds it
//! instead. While the vault stays locked after a start,
//! [`note_reminder_locked_fire`] says once that the other secret deadlines are
//! waiting. Nothing here is logged: no title, no secret entry. Reminders Off
//! (lead [`LEAD_OFF`]) is the frontend not scheduling at all; nothing here
//! reads the lead. List and fire answer the vault's own windows only.

use super::note_reminder_marks as marks;
use super::note_reminder_public::{self as public, handle, public_mark};
use crate::db::Db;
use crate::note_work::NoteWork;
use serde::Serialize;
use sqlx::Row;
use std::collections::HashSet;
use std::future::Future;
use std::sync::{LazyLock, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, State, Webview};

/// Minutes before a timed deadline, or [`LEAD_OFF`]; parsed by the frontend only (`parseLeadSetting`).
pub const LEAD_SETTING: &str = "notes.reminder_lead_minutes";
/// The lead value that means no note reminder at all (`REMINDER_OFF` in src/lib/noteReminders.ts);
/// the scheduler is then not mounted.
pub const LEAD_OFF: &str = "off";
/// Emitted to the main window when a reminder is clicked; payload
/// `{ kind: "note" | "secret" | "secret_public", id }` (a handle for `secret_public`).
pub const CLICKED_EVENT: &str = "note-reminder-clicked";

/// The answer of [`note_reminder_fire`] when the note no longer matches what was planned.
const STALE: &str = "stale";
/// The answer when the OS refused the notification: nothing is marked, the next pass retries.
const NOTIFY_FAILED: &str = "notify_failed";
/// A regular note without a title is named by its first line, cut to this many characters.
const TITLE_MAX_CHARS: usize = 80;
/// Caps of the labels the frontend passes (fixed i18n text, a deadline label).
const LABEL_MAX_CHARS: usize = 64;
const LOCKED_BODY_MAX_CHARS: usize = 200;

/// A note with a deadline that is not done, as the scheduler plans it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReminderSource {
    /// "note" | "secret" | "secret_public" (a public deadline reminder: `id` is its opaque handle)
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
    /// Its public deadline reminder is on.
    public: bool,
}

/// The secret notes seen at the last vault read. `loaded`: the vault was read
/// since the app started; `dirty`: that read is not pruned against the marks yet.
#[derive(Default)]
struct SecretCache {
    dues: Vec<SecretDue>,
    loaded: bool,
    dirty: bool,
}

impl SecretCache {
    fn refresh(&mut self, metas: &[crate::secret_vault::SecretNoteMeta]) {
        self.dues = metas
            .iter()
            .map(|m| SecretDue { id: m.id.clone(), work: m.work.clone(), public: m.public_reminder })
            .collect();
        self.loaded = true;
        self.dirty = true;
    }

    /// Each open deadline with its key.
    fn open(&self) -> impl Iterator<Item = (&SecretDue, String)> {
        self.dues.iter().filter(|d| is_open(&d.work)).filter_map(|d| Some((d, d.work.due_key()?)))
    }

    fn sources(&self, marked: &HashSet<String>) -> Vec<ReminderSource> {
        self.open()
            .filter_map(|(d, due)| {
                Some(ReminderSource {
                    kind: "secret",
                    id: d.id.clone(),
                    title: None,
                    due_date: d.work.due_date.clone()?,
                    due_time: d.work.due_time.clone(),
                    status: d.work.status.clone(),
                    reminded: reminded(marked, &d.id, &due),
                })
            })
            .collect()
    }

    /// Whether `id` still has the open deadline `due`.
    fn is_due(&self, id: &str, due: &str) -> bool {
        self.open().any(|(d, k)| d.id == id && k == due)
    }

    /// Both marks of every open deadline (a public reminder writes the handle's).
    fn open_marks(&self) -> HashSet<String> {
        self.open().flat_map(|(d, due)| [marks::mark_key(&d.id, &due), public_mark(&handle(&d.id), &due)]).collect()
    }

    /// What the locked-vault notice waits for: notes with a public reminder fire on their own.
    fn waiting(&self, marked: &HashSet<String>, today: &str) -> Option<String> {
        let dues = self
            .open()
            .filter(|(d, due)| !d.public && !marked.contains(&public_mark(&handle(&d.id), due)))
            .filter_map(|(d, due)| Some((marks::mark_key(&d.id, &due), d.work.due_date.as_deref()?)));
        marks::latest_waiting(dues, marked, today)
    }

    /// The handles of every cached note: their public rows are reminded from here.
    fn handles(&self) -> HashSet<String> {
        self.dues.iter().map(|d| handle(&d.id)).collect()
    }

    fn is_public(&self, id: &str) -> bool {
        self.dues.iter().any(|d| d.id == id && d.public)
    }
}

/// A secret deadline counts as reminded whichever path showed it: the note's mark or its handle's.
fn reminded(marked: &HashSet<String>, id: &str, due: &str) -> bool {
    marked.contains(&marks::mark_key(id, due)) || marked.contains(&public_mark(&handle(id), due))
}

/// What the reminders keep in memory: the secret cache, the deadlines being
/// shown right now (two passes never show one twice) and whether the
/// locked-vault reminder was shown since the start.
#[derive(Default)]
struct ReminderState {
    secret: SecretCache,
    in_flight: HashSet<(String, String, String)>,
    locked_shown: bool,
}

static STATE: LazyLock<Mutex<ReminderState>> = LazyLock::new(Mutex::default);

fn lock(state: &Mutex<ReminderState>) -> MutexGuard<'_, ReminderState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Replace the secret notes the reminders know with `metas` (the vault is open).
/// Called by the vault commands; keeps only ids and work fields.
pub fn refresh_secret(metas: &[crate::secret_vault::SecretNoteMeta]) {
    lock(&STATE).secret.refresh(metas);
}

/// The local date, `YYYY-MM-DD` (the form of `due_date`).
fn local_today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// A deadline that is still to be reminded: set, and not done.
pub(super) fn is_open(work: &NoteWork) -> bool {
    work.due_date.is_some() && work.status.as_deref() != Some("done")
}

/// The title, else the first non-blank line of the content, at most [`TITLE_MAX_CHARS`].
pub(crate) fn display_title(title: &str, content: &str) -> Option<String> {
    let line = Some(title.trim())
        .filter(|t| !t.is_empty())
        .or_else(|| content.lines().map(str::trim).find(|l| !l.is_empty()))?;
    Some(line.chars().take(TITLE_MAX_CHARS).collect())
}

/// One line of notification text: control characters (newlines, ESC…) become
/// spaces, direction marks and bidi overrides are dropped, whitespace runs
/// (line / paragraph separators included) collapse, at most `max_chars` characters.
fn clean_line(text: &str, max_chars: usize) -> String {
    let spoof = |c: char| {
        matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    let spaced: String =
        text.chars().filter(|c| !spoof(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max_chars).collect()
}

async fn regular_sources(db: &Db) -> Result<Vec<ReminderSource>, String> {
    // The content is only needed to name a note without a title.
    let rows = sqlx::query(
        "SELECT id, title, CASE WHEN trim(title) = '' THEN content ELSE '' END AS content, \
         due_date, due_time, priority, status, reminded_for FROM notes \
         WHERE deleted_at IS NULL AND due_date IS NOT NULL AND (status IS NULL OR status <> 'done') \
         ORDER BY due_date, due_time",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let work = NoteWork::from_row(row);
            let due = work.due_key()?;
            let reminded_for: Option<String> = row.get("reminded_for");
            Some(ReminderSource {
                kind: "note",
                id: row.get("id"),
                title: display_title(&row.get::<String, _>("title"), &row.get::<String, _>("content")),
                due_date: work.due_date?,
                due_time: work.due_time,
                status: work.status,
                reminded: reminded_for.as_deref() == Some(due.as_str()),
            })
        })
        .collect())
}

/// Notes with a deadline that is not done: regular ones while Notes is on, the
/// cached secret ones and the public deadline reminders while the vault is on.
#[tauri::command]
pub async fn note_reminders_list(webview: Webview, db: State<'_, Db>) -> Result<Vec<ReminderSource>, String> {
    super::secret_vault::local_only(&webview)?;
    note_reminders_list_inner(db.inner()).await
}

pub async fn note_reminders_list_inner(db: &Db) -> Result<Vec<ReminderSource>, String> {
    // The store in memory only: the scheduler is no user action and must not prompt for the Keychain.
    public::forget_without_vault(db, crate::secrets::vault_header_loaded()).await;
    list_with(db, &STATE, &local_today()).await
}

async fn list_with(db: &Db, state: &Mutex<ReminderState>, today: &str) -> Result<Vec<ReminderSource>, String> {
    let mut out = Vec::new();
    if crate::features::is_on(db, super::notes::FEATURE).await {
        out = regular_sources(db).await?;
    }
    if crate::features::is_on(db, super::secret_vault::FEATURE).await {
        let marked = marks::marked_keys(db).await?;
        let (sources, prune, cached) = {
            let mut st = lock(state);
            let prune = std::mem::take(&mut st.secret.dirty)
                .then(|| (st.secret.open_marks(), st.secret.waiting(&marked, today)));
            (st.secret.sources(&marked), prune, st.secret.handles())
        };
        // A new vault read: forget the marks of deadlines gone since, store what is waiting.
        if let Some((keep, waiting)) = prune {
            let saved = match marks::prune(db, &keep).await {
                Ok(()) => marks::set_waiting_until(db, waiting.as_deref()).await,
                Err(e) => Err(e),
            };
            if let Err(e) = saved {
                lock(state).secret.dirty = true;
                return Err(e);
            }
        }
        out.extend(sources);
        out.extend(public::sources(db, &cached, &marked).await?);
    }
    Ok(out)
}

/// The name of regular note `id` (its title, else its first line), re-read
/// while it still has the open deadline `due` not reminded yet. `Err("stale")`
/// when it changed since the plan or went to the Trash; `Ok(None)` when it has neither title nor text.
async fn due_regular_title(db: &Db, id: &str, due: &str) -> Result<Option<String>, String> {
    let row = sqlx::query(
        "SELECT title, CASE WHEN trim(title) = '' THEN content ELSE '' END AS content FROM notes \
         WHERE id = ? AND deleted_at IS NULL AND due_date IS NOT NULL \
         AND (CASE WHEN due_time IS NULL THEN due_date ELSE due_date || ' ' || due_time END) = ? \
         AND (status IS NULL OR status <> 'done') AND reminded_for IS NOT ?",
    )
    .bind(id)
    .bind(due)
    .bind(due)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or(STALE)?;
    Ok(display_title(&row.get::<String, _>("title"), &row.get::<String, _>("content")))
}

/// Mark the regular note `id` as reminded for `due`, in one statement, only
/// while it still has that deadline, is not done and was not reminded for it.
/// `updated_at` stays: a reminder is not an edit. `false` when nothing matched.
async fn claim_regular(db: &Db, id: &str, due: &str) -> Result<bool, String> {
    let done = sqlx::query(
        "UPDATE notes SET reminded_for = ? WHERE id = ? AND deleted_at IS NULL AND due_date IS NOT NULL \
         AND (CASE WHEN due_time IS NULL THEN due_date ELSE due_date || ' ' || due_time END) = ? \
         AND (status IS NULL OR status <> 'done') AND reminded_for IS NOT ?",
    )
    .bind(due)
    .bind(id)
    .bind(due)
    .bind(due)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() > 0)
}

/// A reminder the frontend planned: the note, its deadline key and the labels
/// it translated (the kind's fixed title and the deadline label).
struct Planned<'a> {
    kind: &'a str,
    id: &'a str,
    due: &'a str,
    heading: &'a str,
    deadline: &'a str,
}

/// Holds `(kind, id, due)` in the in-flight set while one fire shows it.
struct InFlight<'a> {
    state: &'a Mutex<ReminderState>,
    entry: (String, String, String),
}

impl<'a> InFlight<'a> {
    fn enter(state: &'a Mutex<ReminderState>, kind: &str, id: &str, due: &str) -> Option<Self> {
        let entry = (kind.to_string(), id.to_string(), due.to_string());
        // No guard unless this call inserted the entry: dropping one removes it,
        // and its `Drop` takes the lock again.
        let entered = lock(state).in_flight.insert(entry.clone());
        if entered { Some(Self { state, entry }) } else { None }
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        lock(self.state).in_flight.remove(&self.entry);
    }
}

/// Re-check the planned note, build its text, `show` it and mark the deadline
/// only after the OS accepted it. `Err("stale")` (nothing shown) when the note
/// is gone, done, has another deadline, was reminded for this one or another
/// pass is showing it; `Err("notify_failed")` (nothing marked) when `show` failed.
async fn fire_inner<F, Fut>(
    db: &Db,
    state: &Mutex<ReminderState>,
    today: &str,
    planned: Planned<'_>,
    show: F,
) -> Result<&'static str, String>
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let kind = match planned.kind {
        "note" => {
            crate::features::require(db, super::notes::FEATURE).await?;
            "note"
        }
        "secret" => {
            crate::features::require(db, super::secret_vault::FEATURE).await?;
            "secret"
        }
        "secret_public" => {
            crate::features::require(db, super::secret_vault::FEATURE).await?;
            "secret_public"
        }
        other => return Err(format!("unknown note kind: {other}")),
    };
    let (id, due) = (planned.id, planned.due);
    // Both secret kinds hold the handle, so a cached and a public pass never show one deadline twice.
    let (flight_kind, flight_id) = match kind {
        "note" => ("note", id.to_string()),
        "secret" => ("secret", handle(id)),
        _ => ("secret", id.to_string()),
    };
    let _in_flight = InFlight::enter(state, flight_kind, &flight_id, due).ok_or(STALE)?;
    let deadline = clean_line(planned.deadline, LABEL_MAX_CHARS);
    let public_key = public_mark(&flight_id, due);
    let body = if kind == "note" {
        let title = due_regular_title(db, id, due).await?.map(|t| clean_line(&t, TITLE_MAX_CHARS));
        match title {
            Some(t) if !t.is_empty() => format!("{t} · {deadline}"),
            _ => deadline,
        }
    } else {
        let listed = if kind == "secret" {
            let is_due = lock(state).secret.is_due(id, due);
            is_due && !marks::is_marked(db, &marks::mark_key(id, due)).await?
        } else {
            public::is_listed(db, id, due).await?
        };
        if !listed || marks::is_marked(db, &public_key).await? {
            return Err(STALE.into());
        }
        // The vault title never leaves the vault: the deadline only.
        deadline
    };
    if show(clean_line(planned.heading, LABEL_MAX_CHARS), body).await.is_err() {
        return Err(NOTIFY_FAILED.into());
    }
    match kind {
        "note" => {
            // No match now = the note changed while it was shown; it was shown all the same.
            claim_regular(db, id, due).await?;
        }
        "secret" => {
            marks::insert_mark(db, &marks::mark_key(id, due)).await?;
            let is_public = lock(state).secret.is_public(id);
            if is_public {
                marks::insert_mark(db, &public_key).await?;
            }
            let marked = marks::marked_keys(db).await?;
            let waiting = lock(state).secret.waiting(&marked, today);
            marks::set_waiting_until(db, waiting.as_deref()).await?;
        }
        // Only the handle is known: the notice of the other secret deadlines stays as stored.
        _ => marks::insert_mark(db, &public_key).await?,
    }
    Ok(kind)
}

/// The click payload: the kind and the id the reminder was planned with (never a title or deadline).
fn clicked(kind: &str, id: String) -> Clicked {
    let kind = match kind {
        "secret" => "secret",
        "secret_public" => "secret_public",
        _ => "note",
    };
    Clicked { kind, id }
}

/// Show the reminder of a note whose deadline came due. `heading` is the
/// kind's fixed, translated title; `deadline` the translated deadline label.
/// The body is the note's stored name (cleaned, capped) and `deadline`; a
/// secret note's is `deadline` only. The click raises the main window and
/// emits [`CLICKED_EVENT`] to it.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn note_reminder_fire(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    kind: String,
    id: String,
    due_date: String,
    due_time: Option<String>,
    heading: String,
    deadline: String,
) -> Result<(), String> {
    super::secret_vault::local_only(&webview)?;
    let due = NoteWork { due_date: Some(due_date), due_time, ..NoteWork::default() }.due_key().unwrap_or_default();
    let clicked = clicked(&kind, id.clone());
    let planned = Planned { kind: &kind, id: &id, due: &due, heading: &heading, deadline: &deadline };
    fire_inner(db.inner(), &STATE, &local_today(), planned, |title, body| {
        super::notifications::show_clickable_checked(app, title, body, "note reminder", move |app| {
            let _ = app.emit_to("main", CLICKED_EVENT, clicked);
        })
    })
    .await
    .map(|_| ())
}

/// Show the one "secret note deadlines are waiting" reminder of this app
/// start: only while the vault was not read since the start, a secret deadline
/// not reminded yet falls on today or later, and it was not shown yet.
async fn locked_fire_inner<F, Fut>(
    db: &Db,
    state: &Mutex<ReminderState>,
    today: &str,
    heading: &str,
    body: &str,
    show: F,
) -> Result<(), String>
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    crate::features::require(db, super::secret_vault::FEATURE).await?;
    let may_show = |st: &ReminderState| !st.secret.loaded && !st.locked_shown;
    let allowed = may_show(&lock(state));
    if !allowed || !marks::waiting_until(db).await?.is_some_and(|until| until.as_str() >= today) {
        return Err(STALE.into());
    }
    {
        let mut st = lock(state);
        if !may_show(&st) {
            return Err(STALE.into());
        }
        st.locked_shown = true;
    }
    if show(clean_line(heading, LABEL_MAX_CHARS), clean_line(body, LOCKED_BODY_MAX_CHARS)).await.is_err() {
        // Not shown: a later pass may try again.
        lock(state).locked_shown = false;
        return Err(NOTIFY_FAILED.into());
    }
    Ok(())
}

/// The locked-vault reminder; `heading` / `body` are fixed translated labels.
/// A click only raises the main window: behind the lock there is no note to open.
#[tauri::command]
pub async fn note_reminder_locked_fire(
    app: AppHandle,
    db: State<'_, Db>,
    heading: String,
    body: String,
) -> Result<(), String> {
    locked_fire_inner(db.inner(), &STATE, &local_today(), &heading, &body, |title, body| {
        super::notifications::show_clickable_checked(app, title, body, "note reminder", |_| {})
    })
    .await
}

#[cfg(test)]
#[path = "note_reminders_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "note_reminders_public_kind_tests.rs"]
mod public_kind_tests;
