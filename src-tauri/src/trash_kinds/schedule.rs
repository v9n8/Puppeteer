//! Schedule in the Trash (`schedules.deleted_at`). It never fires there: the
//! loop only reads live ones (`schedules::list`) and its claim needs a live row.
//! It has no files; a purge drops the row and, by the foreign key, its run
//! history (`schedule_firings`), which stays while it is in the Trash.

use std::path::Path;

use chrono::{DateTime, Local, TimeZone, Utc};
use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::db::Db;
use crate::schedules::{catch_up, next_run, parse_stamp, stamp, Timing};

const TABLE: &str = "schedules";

/// Schedules in the Trash.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT s.id, s.name, s.project_id, p.name AS project_name, s.deleted_at, s.created_at, s.timing \
         FROM schedules s LEFT JOIN projects p ON p.id = s.project_id \
         WHERE s.deleted_at IS NOT NULL ORDER BY s.deleted_at DESC, s.id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|r| TrashItem {
            kind: TrashKind::Schedule,
            id: r.get("id"),
            name: r.get("name"),
            project_id: r.get("project_id"),
            project_name: r.get("project_name"),
            deleted_at: r.get("deleted_at"),
            created_at: r.get("created_at"),
            detail: timing_detail(r.get("timing")),
        })
        .collect())
}

/// The stored timing as `Timing` JSON (the shape `list_schedules` sends), when
/// it parses: the Trash words it in the UI language (`trashTimingText`).
fn timing_detail(raw: &str) -> Option<String> {
    serde_json::from_str::<Timing>(raw).ok().and_then(|t| serde_json::to_string(&t).ok())
}

/// Moves a live one to the Trash; `false` when there is none to move.
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    shared::stamp(db, TABLE, id).await
}

pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    restore_at(db, id, &Local::now()).await
}

/// Takes it out of the Trash as it was (on or off, same timing). An enabled one
/// keeps a slot still ahead, so the toast's Undo does not push an interval's
/// run back; a slot that passed is recomputed from `now`, like `runner::reanchor`:
/// what came due while it was in the Trash is dropped, not fired on the next
/// tick, and written as missed in the run history; a `once` that passed
/// meanwhile comes back switched off.
pub(crate) async fn restore_at<Tz: TimeZone>(db: &Db, id: &str, now: &DateTime<Tz>) -> Result<(), String> {
    let row = sqlx::query("SELECT enabled, proposed, timing, next_run_at FROM schedules WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| shared::NOT_IN_TRASH.to_string())?;
    let enabled = row.get::<i64, _>("enabled") != 0;
    let proposed = row.get::<i64, _>("proposed") != 0;
    let stored = row.get::<Option<String>, _>("next_run_at");
    let ahead = stored.as_deref().and_then(parse_stamp).is_some_and(|t| t > now.with_timezone(&Utc));
    let timing = serde_json::from_str::<Timing>(row.get::<&str, _>("timing")).ok();
    let recompute = enabled && !proposed && !ahead;
    let dropped = if recompute { stored.clone() } else { None };
    let (enabled, next_run_at) = if recompute {
        let next = timing.as_ref().and_then(|t| next_run(t, now));
        (next.is_some(), next.map(stamp))
    } else {
        (enabled, stored)
    };
    let r = sqlx::query(
        "UPDATE schedules SET deleted_at = NULL, enabled = ?, next_run_at = ?, updated_at = ?
         WHERE id = ? AND deleted_at IS NOT NULL",
    )
    .bind(enabled)
    .bind(next_run_at)
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    catch_up::record_dropped(db, id, timing.as_ref(), dropped.as_deref(), now, catch_up::MISSED_IN_TRASH).await;
    Ok(())
}

/// Deletes one in the Trash for good; a live one is refused.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    let r = sqlx::query("DELETE FROM schedules WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    Ok(PurgeOutcome::default())
}

/// Emits the event its screen refetches on.
pub(crate) fn changed(app: &AppHandle) {
    crate::schedules::commands::changed(app);
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
