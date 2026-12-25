//! A copy of `data.db` taken before pending migrations run.
//!
//! A data-changing migration that "succeeds" but is wrong would leave the user no way back: the
//! settings backup holds no sessions or usage history. So when an existing database has
//! migrations this build has not applied yet, `init_db` first copies it with `VACUUM INTO` to
//! `data.db.pre-<NNNN>` beside it (NNNN = the smallest pending version), and does not migrate if
//! the copy fails. A new database (no `_sqlx_migrations` table yet) or an up-to-date one is not
//! copied.
//!
//! Only [`KEEP`] copies stay: the one just taken and the newest other one. Storage cleanup never
//! deletes them: it sizes only `data.db` and its `-wal` / `-shm`, and deletes only inside its own
//! sub-folders (logs, pastes, runs, task folders, accounts). Cost, on upgrade starts only: the
//! copy rewrites the whole database, so the start takes longer in proportion to its size, and up
//! to twice its size more sits on disk (three copies for a moment, while a new one is written
//! before the oldest goes).
//!
//! A note made secret after a copy was taken keeps its plain text in that copy until the copy
//! rotates out; the Secret vault is not in `data.db`, and the app data folder is already denied
//! to agents (`secret_paths`).

use crate::db::Db;
use anyhow::{Context, Result};
use sqlx::migrate::Migrator;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Copies kept beside `data.db`; older ones go after a successful copy.
const KEEP: usize = 2;

/// Copies the database to `<db>.pre-<NNNN>` when it has migrations pending. `Ok(None)`: a new
/// or up-to-date database, nothing copied.
pub(crate) async fn before_migrate(pool: &Db, db_path: &Path, migrator: &Migrator) -> Result<Option<PathBuf>> {
    let has_table: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'")
            .fetch_one(pool)
            .await?;
    if has_table == 0 {
        return Ok(None);
    }
    let applied: HashSet<i64> =
        sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();
    let pending = migrator
        .iter()
        .filter(|m| m.migration_type.is_up_migration())
        .map(|m| m.version)
        .filter(|v| !applied.contains(v))
        .min();
    let Some(version) = pending else {
        return Ok(None);
    };
    let target = snapshot_path(db_path, version);
    // VACUUM INTO refuses an existing file: a copy left by an earlier start that never migrated.
    match std::fs::remove_file(&target) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("cannot replace {}", target.display())),
    }
    // Best effort: VACUUM INTO reads through the WAL anyway; this only folds it into data.db first.
    if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(pool).await {
        tracing::warn!(event = "db_snapshot_checkpoint_failed", error = %e);
    }
    let target_text = target.to_str().context("snapshot path is not UTF-8")?;
    if let Err(e) = sqlx::query("VACUUM INTO ?").bind(target_text).execute(pool).await {
        // A half-written copy must not pass for a good one.
        remove_partial(&target);
        return Err(e).with_context(|| format!("VACUUM INTO {}", target.display()));
    }
    let bytes = std::fs::metadata(&target)
        .with_context(|| format!("snapshot {} missing after VACUUM INTO", target.display()))?
        .len();
    tracing::info!(event = "db_snapshot_taken", path = %target.display(), bytes);
    rotate(db_path, KEEP, &target);
    Ok(Some(target))
}

fn snapshot_path(db_path: &Path, version: i64) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(format!(".pre-{version:04}"));
    PathBuf::from(name)
}

fn remove_partial(target: &Path) {
    match std::fs::remove_file(target) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(event = "db_snapshot_partial_remove_failed", path = %target.display(), error = %e),
    }
}

/// Keeps `taken` and the `keep - 1` highest-numbered other `<db>.pre-<digits>` files, deletes the
/// rest. `taken` is never deleted: after an older `data.db` was put back, the copy just taken has
/// a lower number than the ones left from before, yet it is the only copy of what migrates now.
/// Runs after a good copy, so a failed delete is logged, not fatal: migrating is already safe.
fn rotate(db_path: &Path, keep: usize, taken: &Path) {
    let (Some(dir), Some(db_name)) = (db_path.parent(), db_path.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let prefix = format!("{db_name}.pre-");
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(event = "db_snapshot_rotate_failed", path = %dir.display(), error = %e);
            return;
        }
    };
    let mut copies: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name();
            if Some(file_name.as_os_str()) == taken.file_name() {
                return None;
            }
            let name = file_name.into_string().ok()?;
            let digits = name.strip_prefix(&prefix)?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((digits.parse().ok()?, entry.path()))
        })
        .collect();
    copies.sort_unstable_by_key(|(number, _)| std::cmp::Reverse(*number));
    for (_, path) in copies.into_iter().skip(keep.saturating_sub(1)) {
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!(event = "db_snapshot_rotate_failed", path = %path.display(), error = %e);
        }
    }
}

#[cfg(test)]
#[path = "db_snapshot_tests.rs"]
mod tests;
