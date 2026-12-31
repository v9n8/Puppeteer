//! A schedule its own last session keeps blocking: after the second skipped
//! slot in a row the desktop gets one [`BLOCKED_EVENT`], whose notification
//! opens the blocking session. The streak is SH-05's
//! [`firings::skipped_in_a_row`], so any other outcome (a started firing, a
//! "Run now", an error, a missed slot) ends it and the next streak notifies
//! again. Desktop only: the phone gets nothing new.

use super::{firings, Schedule};
use crate::db::Db;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Emitted per schedule whose skip streak just reached [`NOTIFY_AFTER_SKIPS`];
/// the frontend shows the notification (`desktop_notify.schedule`).
pub const BLOCKED_EVENT: &str = "schedule:blocked";
/// Skipped firings in a row that notify, once per streak.
pub const NOTIFY_AFTER_SKIPS: u32 = 2;

/// The [`BLOCKED_EVENT`] payload: `run_id` is the session that blocks the slots.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlockedSchedule {
    pub schedule_id: String,
    pub project_id: String,
    pub name: String,
    pub run_id: String,
}

/// Called by a tick right after it wrote a skip blocked by `run_id`: `Some`
/// when that skip is exactly the [`NOTIFY_AFTER_SKIPS`]th in a row, so a longer
/// streak notifies once. A failed read is logged and notifies nothing: the
/// Schedules row still shows the block.
pub async fn after_skip(db: &Db, schedule_id: &str, project_id: &str, name: &str, run_id: &str) -> Option<BlockedSchedule> {
    match firings::skipped_in_a_row(db, schedule_id).await {
        Ok(n) if n == NOTIFY_AFTER_SKIPS => Some(BlockedSchedule {
            schedule_id: schedule_id.to_string(),
            project_id: project_id.to_string(),
            name: name.to_string(),
            run_id: run_id.to_string(),
        }),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!(event = "schedule_skip_streak_failed", schedule_id = %schedule_id, error = %e);
            None
        }
    }
}

/// Tell the desktop about each blocked schedule. No `RemoteBus` push: nothing
/// new reaches the phone.
pub fn announce(app: &AppHandle, blocked: &[BlockedSchedule]) {
    for b in blocked {
        let _ = app.emit(BLOCKED_EVENT, b);
    }
}

/// Sets [`Schedule::blocked_by_run_id`] on each schedule whose last slot was
/// skipped for a session that still runs. Read apart from `schedules::list`, so
/// the tick's own read never depends on `runs`, and the flag clears by itself
/// when the blocking session ends.
pub async fn mark(db: &Db, schedules: &mut [Schedule]) -> Result<(), String> {
    let blocked: Vec<(String, String)> = sqlx::query_as(
        "SELECT s.id, r.id FROM schedules s JOIN runs r ON r.id = s.last_run_id
         WHERE s.last_status = 'skipped' AND r.status = 'running' AND s.deleted_at IS NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for s in schedules.iter_mut() {
        s.blocked_by_run_id = blocked.iter().find(|(id, _)| *id == s.id).map(|(_, run_id)| run_id.clone());
    }
    Ok(())
}

#[cfg(test)]
#[path = "blocked_tests.rs"]
mod tests;
