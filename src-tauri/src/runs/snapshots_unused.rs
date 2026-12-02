//! Removing chosen blobs that no `ok` snapshot needs (the Storage tab's
//! selective cleanup). Checked again under the store's lock, which a capture
//! holds until its row is written, so a blob just written is never taken.

use super::{plan_cleanup, stored_blobs, STATE};
use crate::db::Db;
use std::path::Path;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Removed {
    pub files: u64,
    pub bytes: u64,
    /// Asked for, but a snapshot needs it now: kept.
    pub needed: u64,
    pub errors: u64,
}

/// Remove the blobs named in `shas` from `store`, except those an `ok`
/// snapshot needs. A blob already gone counts as nothing.
pub(crate) async fn remove(db: &Db, store: &Path, shas: Vec<String>) -> Result<Removed, String> {
    let _held = STATE.lock().await;
    let manifests: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT manifest_sha FROM run_snapshots WHERE status = 'ok' AND manifest_sha IS NOT NULL")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    let store = store.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let blobs = stored_blobs(&store);
        let (_, needed) = plan_cleanup(&store, &manifests, &blobs, u64::MAX);
        let mut removed = Removed::default();
        for sha in shas {
            let Some((path, len)) = blobs.get(&sha) else { continue };
            if needed.contains(&sha) {
                removed.needed += 1;
                continue;
            }
            match std::fs::remove_file(path) {
                Ok(()) => {
                    removed.files += 1;
                    removed.bytes += len;
                }
                Err(e) => {
                    removed.errors += 1;
                    tracing::warn!(event = "snapshot_blob_remove_failed", path = %path.display(), error = %e);
                }
            }
        }
        removed
    })
    .await
    .map_err(|e| e.to_string())
}
