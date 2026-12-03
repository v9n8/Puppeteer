//! Not-linked rows besides the transcripts: data whose session is gone, and
//! the kinds the auto-clean already knows, each through its own planner with
//! the filter in place of "older than N days".

use super::filter::{Scope, Window};
use super::snapshots::SnapshotUse;
use super::{Row, ROW_ORPHAN_ATTACHMENTS, ROW_ORPHAN_SNAPSHOTS};
use crate::storage_cleanup::fs_safe::{newest_mtime, size_of};
use crate::storage_cleanup::{accounts, logs, pastes, sidecar_junk, tasks, trash, Category, Ctx, Item};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

/// Kept: changed within the last hour (its run may not be saved yet).
const KEPT_RECENT: &str = super::unlinked::KEPT_RECENT;
/// Kept: a deleted account's folder that still holds a run's transcript.
pub(super) const KEPT_TRANSCRIPT: &str = "transcript";
/// Kept: a Trash entry that must stay whole (protected, running, or part of a
/// session or project that stays).
pub(super) const KEPT_HELD: &str = "held";

/// Pastes folders and run folders (`<runs>/<id>/`) with no run left.
pub(super) async fn attachments_row(ctx: &Ctx, window: Window, fresh: SystemTime) -> Result<Row, String> {
    let mut row = Row::new(ROW_ORPHAN_ATTACHMENTS);
    for planned in attachments(ctx, window, fresh).await? {
        row.merge(from_category(ROW_ORPHAN_ATTACHMENTS, &planned, Some(KEPT_RECENT)));
    }
    Ok(row)
}

/// What [`attachments_row`] sizes: the pastes folders, then the run folders.
/// One changed at or after `fresh` is kept: its run may not be saved yet.
pub(super) async fn attachments(ctx: &Ctx, window: Window, fresh: SystemTime) -> Result<[Category; 2], String> {
    let pasted = pastes::plan_with(ctx, window, Some(fresh)).await?;
    let runs: HashSet<String> = sqlx::query_scalar("SELECT id FROM runs").fetch_all(&ctx.db).await.map_err(|e| e.to_string())?.into_iter().collect();
    // A path can belong to two project rows (removed, then added again).
    let root = crate::data_root::get();
    let dirs: BTreeSet<PathBuf> = root.runs_dirs_to_scan(&crate::commands::storage::project_paths(&ctx.db).await).into_iter().collect();
    let folders = tokio::task::spawn_blocking(move || {
        let mut found = Category::new(ROW_ORPHAN_ATTACHMENTS);
        for dir in &dirs {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_dir()) || entry.file_name().to_str().is_none_or(|id| runs.contains(id)) {
                    continue;
                }
                let path = entry.path();
                let Some(changed) = newest_mtime(&path).filter(|t| window.contains_time(*t)) else { continue };
                let size = size_of(&path);
                if changed >= fresh {
                    found.kept_items += 1;
                    found.kept_bytes += size.0;
                } else {
                    found.items.push(Item::path(dir, path, size));
                }
            }
        }
        found
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok([pasted, folders])
}

/// Snapshot blobs no `ok` snapshot needs, written within the window.
pub(super) fn unused_snapshots_row(snapshots: &SnapshotUse, window: Window, fresh: SystemTime) -> Row {
    let mut row = Row::new(ROW_ORPHAN_SNAPSHOTS);
    let (blobs, recent) = unused_snapshots(snapshots, window, fresh);
    for _ in 0..recent {
        row.keep(KEPT_RECENT);
    }
    for (_, len) in blobs {
        row.add((len, 1));
    }
    row
}

/// What [`unused_snapshots_row`] sizes, (path, bytes), and how many blobs it
/// keeps because they were written at or after `fresh`.
pub(super) fn unused_snapshots(snapshots: &SnapshotUse, window: Window, fresh: SystemTime) -> (Vec<(PathBuf, u64)>, u64) {
    let (mut blobs, mut recent) = (Vec::new(), 0);
    for (path, len) in snapshots.unused() {
        let Some(changed) = std::fs::metadata(path).and_then(|m| m.modified()).ok().filter(|t| window.contains_time(*t)) else { continue };
        // A capture writes its blobs before its snapshot row.
        if changed >= fresh {
            recent += 1;
        } else {
            blobs.push((path.to_path_buf(), len));
        }
    }
    (blobs, recent)
}

/// [`unused_snapshots`] read from the database and the store: what the
/// Storage tab's row and the manual cleanup take.
pub(in crate::storage_cleanup) async fn unused_snapshot_blobs(ctx: &Ctx, window: Window, fresh: SystemTime) -> Result<(Vec<(PathBuf, u64)>, u64), String> {
    let manifests: Vec<(String, String)> =
        sqlx::query_as("SELECT run_id, manifest_sha FROM run_snapshots WHERE status = 'ok' AND manifest_sha IS NOT NULL")
            .fetch_all(&ctx.db)
            .await
            .map_err(|e| e.to_string())?;
    let store = ctx.app_data.join("snapshots");
    tokio::task::spawn_blocking(move || unused_snapshots(&SnapshotUse::read(&store, manifests), window, fresh))
        .await
        .map_err(|e| e.to_string())
}

pub(super) async fn tasks_row(ctx: &Ctx, scope: &Scope) -> Result<Row, String> {
    let planned = tasks::plan_with(ctx, scope.window, scope.project_id.as_deref()).await?;
    Ok(from_category(planned.id, &planned, None))
}

pub(super) async fn junk_row(ctx: &Ctx, window: Window) -> Result<Row, String> {
    let planned = sidecar_junk::plan_with(ctx, window).await?;
    Ok(from_category(planned.id, &planned, None))
}

pub(super) async fn accounts_row(ctx: &Ctx, window: Window) -> Result<Row, String> {
    let planned = accounts::plan_with(ctx, window).await?;
    Ok(from_category(planned.id, &planned, Some(KEPT_TRANSCRIPT)))
}

pub(super) async fn logs_row(ctx: &Ctx, window: Window) -> Result<Row, String> {
    let planned = logs::plan_with(ctx, window).await?;
    Ok(from_category(planned.id, &planned, None))
}

/// Sessions and projects in the Trash, aged by when they were trashed.
pub(super) async fn trash_row(ctx: &Ctx, scope: &Scope) -> Result<Row, String> {
    let planned = trash::plan_with(ctx, scope.clone()).await?;
    let mut row = from_category(planned.id, &planned, Some(KEPT_HELD));
    // A transcript's copies in other accounts are not counted (`trash`).
    row.estimated = row.file_count > 0;
    Ok(row)
}

/// A planner's category as a row: what it picked, and what it kept for
/// `reason` (`None` for a planner that never keeps anything).
fn from_category(id: &'static str, category: &Category, reason: Option<&str>) -> Row {
    let summary = category.summary();
    let mut row = Row::new(id);
    row.add((summary.bytes, summary.files));
    row.kept_items = category.kept_items;
    row.kept_reason = reason.filter(|_| category.kept_items > 0).map(str::to_string);
    row
}
