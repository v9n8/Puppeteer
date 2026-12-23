//! The stored side of secret note reminders (migration 0050): which secret
//! deadlines were reminded, and the last date one is still waiting. A mark is
//! an opaque hash of the note id and its deadline key, so a sealed note leaves
//! no title, content or plain id-with-deadline in SQLite. Nothing is logged.

use crate::db::Db;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// The stored mark of secret note `id` reminded for the deadline `due_key`.
pub(crate) fn mark_key(id: &str, due_key: &str) -> String {
    hex::encode(Sha256::digest(format!("{id}\n{due_key}").as_bytes()))
}

pub(crate) async fn marked_keys(db: &Db) -> Result<HashSet<String>, String> {
    let keys: Vec<String> = sqlx::query_scalar("SELECT mark_key FROM secret_note_reminder_marks")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(keys.into_iter().collect())
}

pub(crate) async fn is_marked(db: &Db, key: &str) -> Result<bool, String> {
    let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM secret_note_reminder_marks WHERE mark_key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(found.is_some())
}

pub(crate) async fn insert_mark(db: &Db, key: &str) -> Result<(), String> {
    sqlx::query("INSERT OR IGNORE INTO secret_note_reminder_marks (mark_key, created_at) VALUES (?, ?)")
        .bind(key)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Drop every mark not in `keep` (the keys of the open secret deadlines): a
/// done, deleted or re-dated note no longer needs its mark, so the table stays small.
pub(crate) async fn prune(db: &Db, keep: &HashSet<String>) -> Result<(), String> {
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let keys: Vec<String> = sqlx::query_scalar("SELECT mark_key FROM secret_note_reminder_marks")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    for key in keys.iter().filter(|k| !keep.contains(*k)) {
        sqlx::query("DELETE FROM secret_note_reminder_marks WHERE mark_key = ?")
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())
}

/// The last date (`YYYY-MM-DD`) a secret deadline not reminded yet falls on, as last stored.
pub(crate) async fn waiting_until(db: &Db) -> Result<Option<String>, String> {
    let until: Option<Option<String>> =
        sqlx::query_scalar("SELECT waiting_until FROM secret_note_reminder_state WHERE id = 1")
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(until.flatten())
}

pub(crate) async fn set_waiting_until(db: &Db, until: Option<&str>) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO secret_note_reminder_state (id, waiting_until) VALUES (1, ?) \
         ON CONFLICT(id) DO UPDATE SET waiting_until = excluded.waiting_until",
    )
    .bind(until)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The latest of `dues` (`(mark key, due date)` of open secret deadlines) that is
/// not marked and not before `today`; `None` when nothing is waiting.
pub(crate) fn latest_waiting<'a>(
    dues: impl IntoIterator<Item = (String, &'a str)>,
    marked: &HashSet<String>,
    today: &str,
) -> Option<String> {
    dues.into_iter()
        .filter(|(key, date)| !marked.contains(key) && *date >= today)
        .map(|(_, date)| date)
        .max()
        .map(str::to_string)
}

#[cfg(test)]
#[path = "note_reminder_marks_tests.rs"]
mod tests;
