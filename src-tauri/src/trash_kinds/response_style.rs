//! Response style in the Trash (`response_styles.deleted_at`). A stub until TB-09 fills it.

use std::path::Path;

use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem};
use crate::db::Db;

/// Response styles in the Trash.
pub(crate) async fn list(_db: &Db) -> Result<Vec<TrashItem>, String> {
    Ok(Vec::new())
}

/// Moves a live one to the Trash; `false` when there is none to move.
// Called by the delete command once TB-09 wires it.
#[allow(dead_code)]
pub(crate) async fn trash(_db: &Db, _id: &str) -> Result<bool, String> {
    Err(shared::NOT_SUPPORTED.to_string())
}

pub(crate) async fn restore(_db: &Db, _id: &str) -> Result<(), String> {
    Err(shared::NOT_SUPPORTED.to_string())
}

/// Deletes one in the Trash for good; `app_data` holds its files, if any.
pub(crate) async fn purge(_db: &Db, _app_data: &Path, _id: &str) -> Result<PurgeOutcome, String> {
    Err(shared::NOT_SUPPORTED.to_string())
}

/// Emits the event its screen refetches on.
pub(crate) fn changed(_app: &AppHandle) {}
