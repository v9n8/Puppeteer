//! Once per app start, `codex-accounts/` is put back in order. A delete that
//! crashed between moving the home aside and removing the row left a
//! `.trash-<id>` folder (`delete.rs`): with the row still there the home is
//! moved back, without it the trash goes. A home with no row at all, untouched
//! for 30 days and not in use, is signed out (its login must not outlive it)
//! and removed. Only real folders named by an account id are ever touched:
//! links, junctions, files and other names are left alone and only logged.
//! No `#[cfg]`: every branch is plain std fs, so its tests run on every OS.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use uuid::Uuid;

use super::delete::{logout_best_effort, HOME_MOVES, LOGOUT_TIMEOUT};
use crate::commands::account_delete::{retry_io, uses_account, FS_GAP, FS_TRIES};
use crate::db::Db;
use crate::runs::account_switch::Engine;
use crate::runs::RunRegistry;
use crate::storage_cleanup::accounts::{canonical, holds_transcript, transcript_paths};
use crate::storage_cleanup::fs_safe;

/// How long a home with no row is kept: past this nobody is coming back for it.
const ORPHAN_MAX_AGE: Duration = Duration::from_secs(30 * 86_400);
const TRASH_PREFIX: &str = ".trash-";

/// What the scan saw of one entry of the root. Only fs and DB facts, no decision.
#[derive(Debug, Default, Clone)]
struct Facts {
    name: String,
    /// A real folder: false for a file, a symlink and a Windows junction.
    is_dir: bool,
    /// Trash: the `home_dir` of the row with the trash's id; `None` without one.
    row_home: Option<String>,
    /// Trash: something is already at `root/<id>`.
    home_taken: bool,
    /// Home: a row has this id, or this folder as its `home_dir`.
    has_row: bool,
    /// Home: a run's transcript lives inside, so that run can still resume.
    holds_transcript: bool,
    /// Time since the newest change inside (links not counted); `None` = unknown.
    age: Option<Duration>,
}

#[derive(Debug, PartialEq)]
enum Action {
    Keep(&'static str),
    /// Move the trash back to the home of account id `.0`.
    Restore(String),
    RemoveTrash,
    /// Sign out the home of account id `.0`, then remove it.
    RemoveOrphan(String),
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Tally {
    pub restored: usize,
    pub removed: usize,
    pub kept: usize,
    pub failed: usize,
}

/// An account id as `create_account` makes it: a lower-case hyphenated UUID.
fn is_account_id(name: &str) -> bool {
    Uuid::parse_str(name).is_ok_and(|id| id.hyphenated().to_string() == name)
}

fn classify(root: &Path, f: &Facts, max_age: Duration) -> Action {
    if !f.is_dir {
        return Action::Keep("not a folder");
    }
    if let Some(id) = f.name.strip_prefix(TRASH_PREFIX).filter(|id| is_account_id(id)) {
        let home = root.join(id);
        return match &f.row_home {
            None => Action::RemoveTrash,
            // Compared as built from `root` on both sides: a row pointing
            // anywhere else (`<root>/../<id>`, another folder) is not ours to fill.
            Some(row_home) if Path::new(row_home) != home => Action::Keep("its row points elsewhere"),
            Some(_) if f.home_taken => Action::Keep("its home exists again"),
            Some(_) => Action::Restore(id.to_string()),
        };
    }
    if !is_account_id(&f.name) {
        return Action::Keep("not an account folder");
    }
    if f.has_row {
        return Action::Keep("live account");
    }
    if f.holds_transcript {
        return Action::Keep("holds a run transcript");
    }
    match f.age {
        Some(age) if age >= max_age => Action::RemoveOrphan(f.name.clone()),
        _ => Action::Keep("recent"),
    }
}

/// Facts of every entry of `root`; none when it can't be read (missing).
fn scan(root: &Path, rows: &[(String, String)], transcripts: &[PathBuf], now: SystemTime) -> Vec<(PathBuf, Facts)> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            tracing::debug!(event = "codex_account_reconcile_skipped", entry = %path.display(), reason = "not UTF-8");
            continue;
        };
        let mut f = Facts { is_dir: entry.file_type().is_ok_and(|t| t.is_dir()), ..Facts::default() };
        if f.is_dir {
            if let Some(id) = name.strip_prefix(TRASH_PREFIX).filter(|id| is_account_id(id)) {
                f.row_home = rows.iter().find(|(row, _)| row == id).map(|(_, home)| home.clone());
                f.home_taken = std::fs::symlink_metadata(root.join(id)).is_ok();
            } else {
                let real = canonical(&path);
                f.has_row = rows.iter().any(|(id, home)| {
                    *id == name || Path::new(home) == path || canonical(Path::new(home)) == real
                });
                f.holds_transcript = holds_transcript(&path, &real, transcripts);
                f.age = fs_safe::newest_mtime(&path).and_then(|t| now.duration_since(t).ok());
            }
        }
        f.name = name;
        out.push((path, f));
    }
    out
}

/// Every account row as `(id, home_dir)`, empty homes included: unlike
/// `account_ids_and_homes`, an error is returned, never read as "no rows".
async fn rows(db: &Db) -> Result<Vec<(String, String)>, String> {
    sqlx::query_as("SELECT id, home_dir FROM codex_accounts")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
}

/// Remove an account folder of `root`, retried for a Windows lock.
async fn remove(root: &Path, path: &Path) -> std::io::Result<()> {
    retry_io(FS_TRIES, FS_GAP, || fs_safe::remove_account_dir(root, path).map_err(std::io::Error::other)).await
}

async fn act(db: &Db, registry: &RunRegistry, root: &Path, path: &Path, action: Action, logout_timeout: Duration) -> Result<Action, std::io::Error> {
    match &action {
        Action::Keep(_) => {}
        Action::Restore(id) => {
            // Under the delete's lock and against the row as it is now: the
            // scan's snapshot may predate a delete that moved this home aside.
            let _moves = HOME_MOVES.lock().await;
            let home = root.join(id);
            let row_home: Option<String> = sqlx::query_scalar("SELECT home_dir FROM codex_accounts WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await
                .map_err(std::io::Error::other)?;
            if row_home.as_deref().map(Path::new) != Some(home.as_path()) {
                return Ok(Action::Keep("its row is gone or points elsewhere"));
            }
            if std::fs::symlink_metadata(&home).is_ok() {
                return Ok(Action::Keep("its home exists again"));
            }
            retry_io(FS_TRIES, FS_GAP, || std::fs::rename(path, &home)).await?;
        }
        Action::RemoveTrash => remove(root, path).await?,
        Action::RemoveOrphan(id) => {
            // A process started since the scan (e.g. from a restored backup) keeps it.
            let live = {
                let runs = registry.lock().await;
                uses_account(runs.values().map(|handles| Engine::Codex.spawned_with(handles)), id)
            };
            if live {
                return Ok(Action::Keep("a live run uses it"));
            }
            if path.join("auth.json").is_file() {
                logout_best_effort(db, path, id, logout_timeout).await;
            }
            remove(root, path).await?;
        }
    }
    Ok(action)
}

/// Reconcile `root`. A DB error stops it before anything is touched: with no
/// rows to compare, every home would look orphaned.
pub(super) async fn reconcile(
    db: &Db,
    registry: &RunRegistry,
    root: &Path,
    max_age: Duration,
    logout_timeout: Duration,
    now: SystemTime,
) -> Result<Tally, String> {
    let rows = rows(db).await?;
    let transcripts = transcript_paths(db).await?;
    let scan_root = root.to_path_buf();
    let entries = tokio::task::spawn_blocking(move || scan(&scan_root, &rows, &transcripts, now))
        .await
        .map_err(|e| e.to_string())?;
    let mut tally = Tally::default();
    for (path, facts) in entries {
        let name = facts.name.clone();
        match act(db, registry, root, &path, classify(root, &facts, max_age), logout_timeout).await {
            Ok(Action::Keep(reason)) => {
                tally.kept += 1;
                tracing::debug!(event = "codex_account_reconcile_skipped", entry = %name, reason);
            }
            Ok(Action::Restore(_)) => tally.restored += 1,
            Ok(_) => tally.removed += 1,
            // Left for the next start (e.g. a file Windows still holds open).
            Err(e) => {
                tally.failed += 1;
                tracing::warn!(event = "codex_account_reconcile_failed", entry = %name, error = %e);
            }
        }
    }
    Ok(tally)
}

/// The startup pass, spawned off the setup path. Never fails the app: a
/// missing data root or `codex-accounts/` is nothing to do, errors are logged.
pub(crate) async fn reconcile_on_start(db: Db, registry: RunRegistry) {
    let Ok(root) = crate::data_root::root_dir().map(|p| p.join("codex-accounts")) else { return };
    match reconcile(&db, &registry, &root, ORPHAN_MAX_AGE, LOGOUT_TIMEOUT, SystemTime::now()).await {
        Ok(t) if t.restored + t.removed + t.failed > 0 => {
            tracing::info!(event = "codex_accounts_reconciled", restored = t.restored, removed = t.removed, kept = t.kept, failed = t.failed);
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(event = "codex_account_reconcile_failed", error = %e),
    }
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
