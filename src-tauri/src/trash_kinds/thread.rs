//! Slack / Telegram / Discord thread in the Trash (`slack_threads.deleted_at`).
//! Its messages, files, session links and `slack-threads/<id>` dir stay until
//! the purge.

use std::path::Path;

use sqlx::Row;
use tauri::{AppHandle, Manager};

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::db::Db;
use crate::slack_threads::{store, SlackThreadsState};

const TABLE: &str = "slack_threads";

/// The title of a live thread holding the same key, which blocks the restore.
const TWIN_SQL: &str = "SELECT t.title FROM slack_threads t JOIN slack_threads o \
     ON o.id <> t.id AND o.deleted_at IS NULL \
     AND o.channel_id = t.channel_id AND o.thread_ts = t.thread_ts \
     WHERE t.id = ? AND t.channel_id IS NOT NULL AND t.thread_ts IS NOT NULL";

/// Threads in the Trash, last deleted first.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT t.id, t.title, t.project_id, p.name AS project_name, t.deleted_at, \
                t.created_at, t.source, t.channel, t.workspace \
         FROM slack_threads t LEFT JOIN projects p ON p.id = t.project_id \
         WHERE t.deleted_at IS NOT NULL ORDER BY t.deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| {
            let title: String = row.get("title");
            let source: String = row.get("source");
            TrashItem {
                kind: TrashKind::Thread,
                id: row.get("id"),
                name: display_title(&title),
                project_id: row.get("project_id"),
                project_name: row.get("project_name"),
                deleted_at: row.get("deleted_at"),
                created_at: row.get("created_at"),
                detail: Some(detail_of(
                    &source,
                    row.get::<Option<&str>, _>("channel"),
                    row.get::<Option<&str>, _>("workspace"),
                )),
            }
        })
        .collect())
}

/// The title as the thread list shows it.
fn display_title(title: &str) -> String {
    match title.trim() {
        "" => store::DEFAULT_TITLE.to_string(),
        t => t.to_string(),
    }
}

/// `"<Slack|Telegram|Discord> · <channel>"`, the workspace when there is no
/// channel, the source alone when there is neither.
fn detail_of(source: &str, channel: Option<&str>, workspace: Option<&str>) -> String {
    let label = match source {
        "slack" => "Slack",
        "telegram" => "Telegram",
        "discord" => "Discord",
        other => other,
    };
    let place = [channel, workspace]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|p| !p.is_empty());
    match place {
        Some(p) => format!("{label} · {p}"),
        None => label.to_string(),
    }
}

/// Moves a live one to the Trash; `false` when there is none to move. The
/// caller drops it from the job queue (`SlackThreadsState::delete`).
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    shared::stamp(db, TABLE, id).await
}

/// Takes it out of the Trash, refused while a live thread holds the same key.
/// A job cut short by the trash runs again (`changed` resumes the queue).
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, Some(TWIN_SQL)).await?;
    sqlx::query(
        "UPDATE slack_threads SET fetch_status = 'pending' \
         WHERE id = ? AND fetch_status IN ('fetching', 'translating')",
    )
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Deletes one in the Trash for good: rows, messages, files, session links and
/// its dir under `app_data`. A dir that cannot be removed is a leftover.
pub(crate) async fn purge(db: &Db, app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    if !shared::in_trash(db, TABLE, id).await? {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    // Restored since the check above: the guarded delete kept it, so keep its dir too.
    if store::delete_rows(db, &[id.to_string()], true).await?.is_empty() {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    let mut outcome = PurgeOutcome::default();
    if let Err(e) = store::try_remove_thread_dir(app_data, id) {
        tracing::warn!(event = "slack_thread_dir_remove_failed", id = %id, error = %e);
        outcome
            .leftovers
            .push(store::thread_dir(app_data, id).to_string_lossy().into_owned());
    }
    Ok(outcome)
}

/// The thread lists reload; a restored `pending` thread is queued again.
pub(crate) fn changed(app: &AppHandle) {
    crate::slack_threads::emit_all_changed(app);
    if let Some(state) = app.try_state::<SlackThreadsState>() {
        let state = state.inner().clone();
        tauri::async_runtime::spawn(async move { state.resume().await });
    }
}

#[cfg(test)]
#[path = "thread_tests.rs"]
mod tests;
