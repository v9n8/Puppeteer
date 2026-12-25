//! Where a backed-up thread comes from and whether it is translated (DV-91),
//! flattened into the thread entry of a settings backup (`settings_backup.rs`
//! is over the file-size cap, so the logic lives here). A backup written before
//! DV-91 has neither key: the thread is a Slack one and takes the Slack
//! translate default. Also the thread lookups of the import that must see the
//! Trash (importing onto a thread in the Trash brings it back), and what runs
//! after the thread import.

use crate::db::Db;
use crate::slack_threads::sources::{translate_default_from, TRANSLATE_DEFAULT_PREFIX};
use crate::slack_threads::SlackThreadsState;
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadOrigin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    translate: Option<bool>,
}

impl ThreadOrigin {
    /// The stored values of thread `id` (export).
    pub(crate) async fn load(db: &crate::db::Db, id: &str) -> Result<Self, sqlx::Error> {
        let row: Option<(String, i64)> =
            sqlx::query_as("SELECT source, translate FROM slack_threads WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await?;
        Ok(row
            .map(|(source, translate)| ThreadOrigin {
                source: Some(source),
                translate: Some(translate != 0),
            })
            .unwrap_or_default())
    }

    /// Write onto the thread row `id` just inserted by the import. A source this
    /// build does not know is stored as is: no prop turns it on, so it stays
    /// hidden.
    pub(crate) async fn apply(&self, conn: &mut SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
        let source = self.source.as_deref().unwrap_or("slack");
        let translate = match self.translate {
            Some(on) => on,
            None => {
                let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
                    .bind(format!("{TRANSLATE_DEFAULT_PREFIX}{source}"))
                    .fetch_optional(&mut *conn)
                    .await?;
                translate_default_from(source, stored.as_deref())
            }
        };
        sqlx::query("UPDATE slack_threads SET source = ?, translate = ? WHERE id = ?")
            .bind(source)
            .bind(translate)
            .bind(id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }
}

/// The local thread with this key: a live one first, else one in the Trash.
pub(crate) async fn thread_by_key(db: &Db, channel_id: &str, thread_ts: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM slack_threads WHERE channel_id = ? AND thread_ts = ? \
         ORDER BY deleted_at IS NOT NULL LIMIT 1",
    )
    .bind(channel_id)
    .bind(thread_ts)
    .fetch_optional(db)
    .await
}

/// Takes thread `id` out of the Trash, unless a live thread holds its key;
/// `true` when it came back. A job cut short by the trash goes back to
/// `pending` (the same rule as a restore from the Trash), so the queue picks it
/// up again.
pub(crate) async fn revive_thread(db: &Db, id: &str) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "UPDATE slack_threads SET deleted_at = NULL, fetch_status = CASE \
           WHEN fetch_status IN ('fetching', 'translating') THEN 'pending' ELSE fetch_status END \
         WHERE id = ? AND deleted_at IS NOT NULL \
         AND NOT EXISTS (SELECT 1 FROM slack_threads o WHERE o.id <> slack_threads.id \
           AND o.deleted_at IS NULL AND o.channel_id = slack_threads.channel_id \
           AND o.thread_ts = slack_threads.thread_ts)",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Threads in the Trash; the import compares the count before and after.
pub(crate) async fn trashed_thread_count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM slack_threads WHERE deleted_at IS NOT NULL")
        .fetch_one(db)
        .await
        .unwrap_or(0)
}

/// After the thread import. New threads are `pending`: the fetch job pulls them
/// again (files, new replies) and keeps the imported translations of unchanged
/// messages. When a thread came out of the Trash, the Trash screen refetches and
/// the queue resumes, which picks up a revived `pending` thread.
pub(crate) async fn after_thread_import(app: &AppHandle, db: &Db, created: &[String], trashed_before: i64) {
    if let Some(state) = app.try_state::<SlackThreadsState>() {
        for id in created {
            state.enqueue(id, false);
        }
    }
    if trashed_thread_count(db).await == trashed_before {
        crate::slack_threads::emit_all_changed(app);
        return;
    }
    crate::trash_kinds::thread::changed(app);
    crate::commands::runs::notify_trash_changed(app);
}
