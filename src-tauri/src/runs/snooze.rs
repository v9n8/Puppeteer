//! Snooze a session (TU-11): `runs.snoozed_until` sets a session aside until a
//! time the user picked; NULL = not snoozed. History lists it under "Snoozed"
//! only, and it is not unread meanwhile: snoozing clears `unread_at`, so the
//! Dock badge, the unread navigation and the phone need no rule of their own.
//!
//! When the time comes ([`start`], a 30 s check on the wall clock) the snooze is
//! cleared, the session is unread again and one banner names every session that
//! came back in that round. The first check runs at start-up, so a snooze that
//! came due while the app was closed (or the machine slept) fires then.
//! Activity clears it too: a message, a start or a resume, and a turn's end
//! ([`unsnooze_on_activity`]). Every change goes to every window as [`SNOOZE_EVENT`].
//!
//! Like the unread mark it stays on this machine (no settings backup), and the
//! commands are desktop-only: the phone's command gate does not list them.

use std::sync::OnceLock;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::db::Db;

mod notify;

/// Sent to every window when a run's snooze changed.
pub const SNOOZE_EVENT: &str = "run:snooze";

/// How often the due check runs: a snooze fires at most this late.
const TICK: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SnoozePayload {
    pub run_id: String,
    pub project_id: String,
    /// When it comes back; None once it is not snoozed.
    pub snoozed_until: Option<String>,
}

/// What [`set_run_snooze`] changed, with what an Undo needs to put back.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SnoozeChange {
    pub run_id: String,
    pub project_id: String,
    pub snoozed_until: Option<String>,
    /// The snooze it replaced, if any.
    pub previous_until: Option<String>,
    /// It was unread before the snooze cleared the mark.
    pub was_unread: bool,
    /// That mark's stamp, which an Undo writes back as it was (not a mark by hand).
    pub previous_unread_at: Option<String>,
}

/// A snoozed run whose time came, taken off the snooze by [`take_due`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DueRun {
    pub run_id: String,
    pub project_id: String,
    pub title: Option<String>,
    /// The user can open it (the rule of `unread::list_unread`): it becomes
    /// unread and gets a banner. Otherwise its snooze is only cleared.
    pub visible: bool,
}

/// The app, so the message paths (which hold only the database) can tell the
/// windows. Set once at startup; unset in tests, where nothing is emitted.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

fn err(e: sqlx::Error) -> String {
    e.to_string()
}

/// The one stored form of a time. Every value in `snoozed_until` and every
/// "now" it is compared with goes through here, so comparing the strings is
/// comparing the times.
pub(crate) fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Snooze `run_id` until `until_raw` (RFC 3339, any offset; the window sends
/// `Date#toISOString()`). Refused when the time is not after `now`, or the run
/// is not a session the user can open (missing, in the Trash, a worker, a side
/// chat). Clears the unread mark: a snoozed session is not unread.
pub(crate) async fn set_snooze(db: &Db, run_id: &str, until_raw: &str, now: DateTime<Utc>) -> Result<SnoozeChange, String> {
    let until = DateTime::parse_from_rfc3339(until_raw.trim())
        .map_err(|e| format!("Invalid snooze time {until_raw:?}: {e}"))?
        .with_timezone(&Utc);
    let until = stamp(until);
    if until <= stamp(now) {
        return Err("The snooze time must be in the future".to_string());
    }
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT r.project_id, r.snoozed_until, r.unread_at FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.id = ? AND r.deleted_at IS NULL AND p.deleted_at IS NULL \
           AND r.conductor_run_id IS NULL AND r.side_of_run_id IS NULL",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(err)?;
    let Some((project_id, previous_until, unread_at)) = row else {
        return Err("This session cannot be snoozed".to_string());
    };
    sqlx::query("UPDATE runs SET snoozed_until = ?, unread_at = NULL WHERE id = ?")
        .bind(&until)
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    tx.commit().await.map_err(err)?;
    Ok(SnoozeChange {
        run_id: run_id.to_string(),
        project_id,
        snoozed_until: Some(until),
        previous_until,
        was_unread: unread_at.is_some(),
        previous_unread_at: unread_at,
    })
}

/// Take `run_id` off the snooze. Leaves the unread mark alone. Returns the
/// payload to announce, None when it was not snoozed (or no such run).
pub(crate) async fn clear_snooze(db: &Db, run_id: &str) -> Result<Option<SnoozePayload>, String> {
    let project_id: Option<String> =
        sqlx::query_scalar("UPDATE runs SET snoozed_until = NULL WHERE id = ? AND snoozed_until IS NOT NULL RETURNING project_id")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .map_err(err)?;
    Ok(project_id.map(|project_id| SnoozePayload { run_id: run_id.to_string(), project_id, snoozed_until: None }))
}

/// What an Undo put back: the snooze now in place, and the unread mark if it came back.
pub(crate) type Restored = (SnoozePayload, Option<super::unread::UnreadPayload>);

/// Undo a snooze: put back the snooze it replaced (only while that time is still
/// ahead of `now`, else none) and the unread stamp it cleared, exactly as it was,
/// so the run is neither held nor moved in the oldest-first unread order.
/// Returns what to announce; None when there is no such run.
pub(crate) async fn undo_snooze(
    db: &Db,
    run_id: &str,
    previous_until: Option<&str>,
    previous_unread_at: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<Restored>, String> {
    let until = match previous_until {
        Some(raw) => {
            let at = DateTime::parse_from_rfc3339(raw.trim()).map_err(|e| format!("Invalid snooze time {raw:?}: {e}"))?;
            Some(stamp(at.with_timezone(&Utc))).filter(|until| *until > stamp(now))
        }
        None => None,
    };
    if let Some(raw) = previous_unread_at {
        DateTime::parse_from_rfc3339(raw).map_err(|e| format!("Invalid unread time {raw:?}: {e}"))?;
    }
    // A snoozed run is never unread: a restored snooze leaves the mark off.
    let unread_at = if until.is_some() { None } else { previous_unread_at };
    let project_id: Option<String> =
        sqlx::query_scalar("UPDATE runs SET snoozed_until = ?, unread_at = COALESCE(?, unread_at) WHERE id = ? RETURNING project_id")
            .bind(&until)
            .bind(unread_at)
            .bind(run_id)
            .fetch_optional(db)
            .await
            .map_err(err)?;
    Ok(project_id.map(|project_id| {
        let unread = unread_at.map(|at| super::unread::UnreadPayload {
            run_id: run_id.to_string(),
            project_id: project_id.clone(),
            unread: true,
            unread_at: Some(at.to_string()),
            held: false,
        });
        (SnoozePayload { run_id: run_id.to_string(), project_id, snoozed_until: until }, unread)
    }))
}

/// Something happened on `run_id` (a message, a start, a resume, a turn's end):
/// a snoozed session is back, and the windows hear it. True when it was snoozed.
/// A failure only costs the unsnooze, never the message or the turn.
pub(crate) async fn unsnooze_on_activity(db: &Db, run_id: &str) -> bool {
    match clear_snooze(db, run_id).await {
        Ok(Some(payload)) => {
            if let Some(app) = APP.get() {
                emit(app, payload);
            }
            true
        }
        Ok(None) => false,
        Err(e) => {
            tracing::warn!(event = "run_unsnooze_failed", run_id = %run_id, error = %e);
            false
        }
    }
}

/// Every run whose snooze is due at `now`, earliest first, each taken off the
/// snooze. A run snoozed again between the read and the clear keeps its new
/// time and is left out.
pub(crate) async fn take_due(db: &Db, now: DateTime<Utc>) -> Result<Vec<DueRun>, String> {
    let rows: Vec<(String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT r.id, r.project_id, r.snoozed_until, r.title, \
           CASE WHEN p.id IS NOT NULL AND p.deleted_at IS NULL AND r.deleted_at IS NULL AND r.archived_at IS NULL \
             AND r.conductor_run_id IS NULL AND r.side_of_run_id IS NULL THEN 1 ELSE 0 END \
         FROM runs r LEFT JOIN projects p ON p.id = r.project_id \
         WHERE r.snoozed_until IS NOT NULL AND r.snoozed_until <= ? \
         ORDER BY r.snoozed_until, r.id",
    )
    .bind(stamp(now))
    .fetch_all(db)
    .await
    .map_err(err)?;
    let mut due = Vec::with_capacity(rows.len());
    for (run_id, project_id, until, title, visible) in rows {
        if clear_if_unchanged(db, &run_id, &until).await? {
            due.push(DueRun { run_id, project_id, title, visible: visible != 0 });
        }
    }
    Ok(due)
}

/// Clear the snooze of `run_id` only while it is still `until`. True when cleared.
async fn clear_if_unchanged(db: &Db, run_id: &str, until: &str) -> Result<bool, String> {
    let done = sqlx::query("UPDATE runs SET snoozed_until = NULL WHERE id = ? AND snoozed_until = ?")
        .bind(run_id)
        .bind(until)
        .execute(db)
        .await
        .map_err(err)?;
    Ok(done.rows_affected() == 1)
}

/// One round of the due check: clear what is due, make the sessions the user
/// can open unread, and show one banner for them (dropped by the notification
/// pause like any finished-run banner). Archived, trashed and worker runs are
/// only cleared.
async fn fire_due(app: &AppHandle, db: &Db) {
    let due = match take_due(db, Utc::now()).await {
        Ok(due) => due,
        Err(e) => {
            tracing::warn!(event = "run_snooze_check_failed", error = %e);
            return;
        }
    };
    if due.is_empty() {
        return;
    }
    for run in &due {
        emit(app, SnoozePayload { run_id: run.run_id.clone(), project_id: run.project_id.clone(), snoozed_until: None });
    }
    let visible: Vec<&DueRun> = due.iter().filter(|r| r.visible).collect();
    for run in &visible {
        super::unread::mark_due_unread(app, db, &run.run_id).await;
    }
    // Ids only: a session title is the user's text.
    let ids: Vec<&str> = due.iter().map(|r| r.run_id.as_str()).collect();
    tracing::info!(event = "run_snooze_due", run_ids = ?ids, shown = visible.len());
    let Some(first) = visible.first() else {
        return;
    };
    let lang = super::language_prompt::app_language(db).await;
    let titles: Vec<Option<String>> = visible.iter().map(|r| r.title.clone()).collect();
    if let Some((title, body)) = notify::compose(&titles, lang) {
        crate::commands::notifications::show_snooze_notification(
            app.clone(),
            title,
            body,
            notify::open_label(lang).to_string(),
            first.project_id.clone(),
            first.run_id.clone(),
        );
    }
}

/// The due check: a tick every [`TICK`], the first one at once (start-up catch-up).
/// Each tick reads the wall clock, so a machine that slept past a snooze fires it
/// on the first tick after waking. Not part of `schedules::runner`.
pub fn start(app: AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            fire_due(&app, &db).await;
        }
    });
}

fn emit(app: &AppHandle, payload: SnoozePayload) {
    if let Err(e) = app.emit(SNOOZE_EVENT, payload) {
        tracing::warn!(event = "run_snooze_emit_failed", error = %e);
    }
}

#[tauri::command]
pub async fn set_run_snooze(app: AppHandle, db: State<'_, Db>, run_id: String, until: String) -> Result<SnoozeChange, String> {
    let change = set_snooze(db.inner(), &run_id, &until, Utc::now()).await?;
    emit(
        &app,
        SnoozePayload { run_id: change.run_id.clone(), project_id: change.project_id.clone(), snoozed_until: change.snoozed_until.clone() },
    );
    if change.was_unread {
        super::unread::emit(
            &app,
            super::unread::UnreadPayload {
                run_id: change.run_id.clone(),
                project_id: change.project_id.clone(),
                unread: false,
                unread_at: None,
                held: false,
            },
        );
    }
    Ok(change)
}

/// The Undo of a snooze: see [`undo_snooze`]. Returns the snooze now in place.
#[tauri::command]
pub async fn undo_run_snooze(
    app: AppHandle,
    db: State<'_, Db>,
    run_id: String,
    previous_until: Option<String>,
    previous_unread_at: Option<String>,
) -> Result<Option<String>, String> {
    let restored = undo_snooze(db.inner(), &run_id, previous_until.as_deref(), previous_unread_at.as_deref(), Utc::now()).await?;
    let Some((snooze, unread)) = restored else {
        return Ok(None);
    };
    let until = snooze.snoozed_until.clone();
    emit(&app, snooze);
    if let Some(unread) = unread {
        super::unread::emit(&app, unread);
    }
    Ok(until)
}

#[tauri::command]
pub async fn clear_run_snooze(app: AppHandle, db: State<'_, Db>, run_id: String) -> Result<(), String> {
    if let Some(payload) = clear_snooze(db.inner(), &run_id).await? {
        emit(&app, payload);
    }
    Ok(())
}

#[cfg(test)]
#[path = "snooze_tests.rs"]
mod tests;
