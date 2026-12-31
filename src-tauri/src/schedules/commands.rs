//! Tauri commands of the Schedules screen, behind [`FEATURE`]. None is
//! reachable from the phone Controller.

use super::firings::{FiringPage, FiringQuery};
use super::{Schedule, ScheduleInput, Timing, CHANGED_EVENT, FEATURE};
use crate::db::Db;
use chrono::Local;
use tauri::{AppHandle, Emitter, State};

pub(crate) fn changed(app: &AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
    // The pin checks read schedules: the Config health page follows the change.
    crate::config_health::request_scan(app, "schedules_changed");
}

#[tauri::command]
pub async fn list_schedules(db: State<'_, Db>) -> Result<Vec<Schedule>, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let mut list = super::list(db.inner()).await?;
    super::issues::attach(db.inner(), &mut list).await;
    super::blocked::mark(db.inner(), &mut list).await?;
    Ok(list)
}

#[tauri::command]
pub async fn save_schedule(app: AppHandle, db: State<'_, Db>, input: ScheduleInput) -> Result<Schedule, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let saved = super::save(db.inner(), input, &Local::now()).await?;
    changed(&app);
    Ok(saved)
}

/// Moves it to the Trash (the name is kept for the callers): it stops firing
/// until restored.
#[tauri::command]
pub async fn delete_schedule(app: AppHandle, db: State<'_, Db>, id: String) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    if crate::trash_kinds::schedule::trash(db.inner(), &id).await? {
        changed(&app);
        crate::commands::trash::emit_changed(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn set_schedule_enabled(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    enabled: bool,
) -> Result<Schedule, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let saved = super::set_enabled(db.inner(), &id, enabled, &Local::now()).await?;
    changed(&app);
    Ok(saved)
}

/// "Switch this on" on an agent's proposal ([`super::approve`]).
#[tauri::command]
pub async fn approve_schedule(app: AppHandle, db: State<'_, Db>, id: String) -> Result<Schedule, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let saved = super::approve::approve(db.inner(), &id, &Local::now()).await?;
    changed(&app);
    Ok(saved)
}

/// Starts an unattended session on this machine.
#[tauri::command]
pub async fn run_schedule_now(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<super::runner::RunNowOutcome, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let outcome = super::runner::run_now(&app, db.inner(), &id).await;
    changed(&app);
    outcome
}

/// One page of the run history ("Run history" tab).
pub(crate) async fn list_schedule_firings_inner(db: &Db, query: FiringQuery) -> Result<FiringPage, String> {
    crate::features::require(db, FEATURE).await?;
    super::firings::list(db, &query).await
}

#[tauri::command]
pub async fn list_schedule_firings(db: State<'_, Db>, query: FiringQuery) -> Result<FiringPage, String> {
    list_schedule_firings_inner(db.inner(), query).await
}

/// The next `count` (1–10) slots of a timing that may not be saved yet, for
/// the editor's "Next: …" line; RFC 3339 UTC, `[]` when nothing is left.
/// Reads and writes nothing.
#[tauri::command]
pub async fn preview_schedule(db: State<'_, Db>, timing: Timing, count: u32) -> Result<Vec<String>, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    super::timing::preview(&timing, count, &Local::now())
}
