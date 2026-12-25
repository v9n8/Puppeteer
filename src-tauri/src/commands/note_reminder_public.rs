//! Public deadline reminders of secret notes. A secret note's deadline is
//! sealed with its title, so the app only knows it once the vault was read
//! since the start. A note whose owner turns on its public deadline reminder
//! (the sealed `public_reminder` flag) is the one deliberate exception to
//! "nothing readable in SQLite": the local table `secret_note_public_reminders`
//! (migration 0075) holds one row per such note with an open deadline, an
//! opaque handle (sha256 of a fixed prefix and the note id) and the deadline,
//! nothing else, so the reminder fires while the vault is locked.
//!
//! The table is derived data: every vault read or change rebuilds it from the
//! sealed notes ([`reconcile`]); it is emptied when this device has no vault,
//! never backed up and never synced. Nothing here is logged but a fixed code.

use super::note_reminder_marks as marks;
use super::note_reminders::{is_open, ReminderSource};
use super::secret_vault::{changed_synced, local_only, unlocked, FEATURE};
use crate::db::Db;
use crate::secret_vault::{self as vault, SecretNoteMeta};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, State, Webview};

/// Hashed before the note id. It has no newline, while a mark key hashes
/// `id + "\n" + deadline`, so a handle never equals a mark key.
const HANDLE_PREFIX: &str = "puppeteer-public-deadline:v1:";
/// The only thing logged when the table could not be brought in line.
const E_SYNC: &str = "public_reminder_sync_failed";

/// The opaque handle of secret note `note_id`: 64 lowercase hex digits.
pub(crate) fn handle(note_id: &str) -> String {
    hex::encode(Sha256::digest(format!("{HANDLE_PREFIX}{note_id}").as_bytes()))
}

/// The "already reminded" mark of a public reminder, which knows only the handle.
pub(crate) fn public_mark(handle: &str, due_key: &str) -> String {
    marks::mark_key(handle, due_key)
}

fn is_handle(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn due_key(due_date: &str, due_time: Option<&str>) -> String {
    match due_time {
        Some(t) => format!("{due_date} {t}"),
        None => due_date.to_string(),
    }
}

type Due = (String, Option<String>);

/// The row each sealed note calls for (flag on, deadline set, not done):
/// handle → (deadline, note id).
fn wanted(metas: &[SecretNoteMeta]) -> HashMap<String, (Due, &str)> {
    metas
        .iter()
        .filter(|m| m.public_reminder && is_open(&m.work))
        .filter_map(|m| Some((handle(&m.id), ((m.work.due_date.clone()?, m.work.due_time.clone()), m.id.as_str()))))
        .collect()
}

/// Make the table equal to what `metas` (every note of the open vault) call
/// for; writes nothing when it already is. A deadline reminded through the
/// unlocked path before its note went public keeps counting as reminded.
pub(crate) async fn reconcile(db: &Db, metas: &[SecretNoteMeta]) -> Result<(), String> {
    let want = wanted(metas);
    rewrite_rows(db, &want).await.map_err(|_| E_SYNC.to_string())?;
    let marked = marks::marked_keys(db).await.map_err(|_| E_SYNC.to_string())?;
    for (h, ((date, time), id)) in &want {
        let due = due_key(date, time.as_deref());
        let public = public_mark(h, &due);
        if marked.contains(&marks::mark_key(id, &due)) && !marked.contains(&public) {
            marks::insert_mark(db, &public).await.map_err(|_| E_SYNC.to_string())?;
        }
    }
    Ok(())
}

async fn rewrite_rows(db: &Db, want: &HashMap<String, (Due, &str)>) -> Result<(), sqlx::Error> {
    // Reads, then writes: take the write lock first so another writer is waited for (WAL).
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT handle, due_date, due_time FROM secret_note_public_reminders")
            .fetch_all(&mut *tx)
            .await?;
    let have: HashMap<String, Due> = rows.into_iter().map(|(h, date, time)| (h, (date, time))).collect();
    for h in have.keys().filter(|h| !want.contains_key(*h)) {
        sqlx::query("DELETE FROM secret_note_public_reminders WHERE handle = ?").bind(h).execute(&mut *tx).await?;
    }
    for (h, (due, _)) in want.iter().filter(|(h, (due, _))| have.get(*h) != Some(due)) {
        sqlx::query(
            "INSERT INTO secret_note_public_reminders (handle, due_date, due_time) VALUES (?, ?, ?) \
             ON CONFLICT(handle) DO UPDATE SET due_date = excluded.due_date, due_time = excluded.due_time",
        )
        .bind(h)
        .bind(&due.0)
        .bind(&due.1)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// [`reconcile`] after a vault read or change. A failure never undoes the
/// sealed change: it logs the fixed code and the next vault read repairs it.
pub(crate) async fn sync(db: &Db, metas: &[SecretNoteMeta]) {
    if reconcile(db, metas).await.is_err() {
        tracing::warn!(code = E_SYNC, "public deadline reminders not updated");
    }
}

/// Empty the table when this device has no vault (`Some(false)`); not known
/// (`None`) or a vault (`Some(true)`) keeps it.
pub(crate) async fn forget_without_vault(db: &Db, vault_exists: Option<bool>) {
    if vault_exists != Some(false) {
        return;
    }
    if sqlx::query("DELETE FROM secret_note_public_reminders").execute(db).await.is_err() {
        tracing::warn!(code = E_SYNC, "public deadline reminders not cleared");
    }
}

/// Every row as a reminder source of kind `secret_public` (id = handle, no
/// title), except the handles in `skip` (notes the unlocked cache reminds).
pub(crate) async fn sources(
    db: &Db,
    skip: &HashSet<String>,
    marked: &HashSet<String>,
) -> Result<Vec<ReminderSource>, String> {
    let rows: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT handle, due_date, due_time FROM secret_note_public_reminders ORDER BY due_date, due_time")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter(|(h, _, _)| !skip.contains(h))
        .map(|(h, due_date, due_time)| {
            let reminded = marked.contains(&public_mark(&h, &due_key(&due_date, due_time.as_deref())));
            ReminderSource { kind: "secret_public", id: h, title: None, due_date, due_time, status: None, reminded }
        })
        .collect())
}

/// Whether `handle` still has the deadline `due_key` in the table.
pub(crate) async fn is_listed(db: &Db, handle: &str, due_key: &str) -> Result<bool, String> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM secret_note_public_reminders WHERE handle = ? \
         AND (CASE WHEN due_time IS NULL THEN due_date ELSE due_date || ' ' || due_time END) = ?",
    )
    .bind(handle)
    .bind(due_key)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(found.is_some())
}

/// The id of the note of `metas` whose handle is `wanted`.
fn target(metas: &[SecretNoteMeta], wanted: &str) -> Option<String> {
    metas.iter().find(|m| handle(&m.id) == wanted).map(|m| m.id.clone())
}

/// Turn a secret note's public deadline reminder on or off. Same reach as the
/// other vault commands; the table follows through the vault's change.
#[tauri::command]
pub async fn secret_note_set_public_reminder(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    id: String,
    on: bool,
) -> Result<SecretNoteMeta, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let m = unlocked(true, |d, dek| vault::set_public_reminder(d, dek, &id, on))?;
    changed_synced(&app, db.inner()).await;
    Ok(m)
}

/// The note a clicked public reminder names, once the vault is open: the id of
/// the current note whose handle is `handle`, else `null` (also for anything
/// that is not a handle, without opening the vault).
#[tauri::command]
pub async fn secret_note_reminder_target(
    webview: Webview,
    db: State<'_, Db>,
    handle: String,
) -> Result<Option<String>, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    if !is_handle(&handle) {
        return Ok(None);
    }
    let metas = unlocked(false, |d, dek| vault::list(d, dek))?;
    Ok(target(&metas, &handle))
}

#[cfg(test)]
#[path = "note_reminder_public_tests.rs"]
mod tests;
