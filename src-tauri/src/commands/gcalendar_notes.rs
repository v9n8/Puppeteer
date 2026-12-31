//! Meeting notes of Calendar events: one regular note per event occurrence,
//! linked through `calendar_event_notes` (account, calendar, instance event id).

use crate::db::Db;
use serde::Serialize;
use std::collections::HashMap;
use tauri::State;

/// The panel asks for one event; the cap only bounds the SQL a caller can build.
const MAX_EVENT_IDS: usize = 200;

#[derive(Debug, Serialize)]
pub struct LinkedNote {
    pub note_id: String,
    pub title: String,
}

/// `created` tells the UI to broadcast the new note; `title` is the note's
/// current title (the user may have renamed it).
#[derive(Debug, Serialize)]
pub struct EnsuredNote {
    pub note_id: String,
    pub title: String,
    pub created: bool,
}

#[tauri::command]
pub async fn calendar_event_note_get(
    db: State<'_, Db>,
    account_id: String,
    calendar_id: String,
    event_ids: Vec<String>,
) -> Result<HashMap<String, LinkedNote>, String> {
    crate::commands::gcalendar::require(db.inner()).await?;
    crate::features::require(db.inner(), crate::commands::notes::FEATURE).await?;
    get_inner(db.inner(), &account_id, &calendar_id, &event_ids).await
}

#[tauri::command]
pub async fn calendar_event_note_ensure(
    db: State<'_, Db>,
    account_id: String,
    calendar_id: String,
    event_id: String,
    title: String,
    content: String,
) -> Result<EnsuredNote, String> {
    crate::commands::gcalendar::require(db.inner()).await?;
    crate::features::require(db.inner(), crate::commands::notes::FEATURE).await?;
    ensure_inner(
        db.inner(),
        &account_id,
        &calendar_id,
        &event_id,
        &title,
        &content,
    )
    .await
}

/// Only a caller bug can send blank ids, so a plain error is enough.
fn require_ids(account_id: &str, calendar_id: &str, event_ids: &[&str]) -> Result<(), String> {
    if account_id.trim().is_empty() || calendar_id.trim().is_empty() {
        return Err("an account and a calendar are required".into());
    }
    if event_ids.iter().any(|id| id.trim().is_empty()) {
        return Err("an event id is required".into());
    }
    Ok(())
}

/// The live note linked to each given event; an event whose note is in the
/// Trash or gone is simply absent.
pub(crate) async fn get_inner(
    db: &Db,
    account_id: &str,
    calendar_id: &str,
    event_ids: &[String],
) -> Result<HashMap<String, LinkedNote>, String> {
    if event_ids.len() > MAX_EVENT_IDS {
        return Err(format!("at most {MAX_EVENT_IDS} event ids"));
    }
    let ids: Vec<&str> = event_ids.iter().map(String::as_str).collect();
    require_ids(account_id, calendar_id, &ids)?;
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    let sql = format!(
        "SELECT l.event_id, n.id, n.title FROM calendar_event_notes l
         JOIN notes n ON n.id = l.note_id AND n.deleted_at IS NULL
         WHERE l.account_id = ? AND l.calendar_id = ? AND l.event_id IN ({placeholders})"
    );
    let mut query = sqlx::query_as::<_, (String, String, String)>(&sql)
        .bind(account_id)
        .bind(calendar_id);
    for id in &ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(event_id, note_id, title)| (event_id, LinkedNote { note_id, title }))
        .collect())
}

/// The event's live note, created from `title` / `content` the first time.
/// No transaction: `add_note_inner` cannot join one. Each step is a single
/// statement and the link upsert only replaces a row whose note is not live,
/// so two calls racing on one event end with one row, one note and the same
/// id for both (the losing call drops the note it just made).
pub(crate) async fn ensure_inner(
    db: &Db,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    title: &str,
    content: &str,
) -> Result<EnsuredNote, String> {
    require_ids(account_id, calendar_id, &[event_id])?;
    if let Some(live) = get_inner(db, account_id, calendar_id, &[event_id.to_string()])
        .await?
        .remove(event_id)
    {
        return Ok(EnsuredNote {
            note_id: live.note_id,
            title: live.title,
            created: false,
        });
    }

    let mine = crate::commands::notes::add_note_inner(db, title, content, None, None).await?;
    sqlx::query(
        "INSERT INTO calendar_event_notes (account_id, calendar_id, event_id, note_id, created_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (account_id, calendar_id, event_id) DO UPDATE
           SET note_id = excluded.note_id, created_at = excluded.created_at
           WHERE NOT EXISTS (SELECT 1 FROM notes n
                             WHERE n.id = calendar_event_notes.note_id AND n.deleted_at IS NULL)",
    )
    .bind(account_id)
    .bind(calendar_id)
    .bind(event_id)
    .bind(&mine.id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    let (note_id, winner_title): (String, String) = sqlx::query_as(
        "SELECT l.note_id, COALESCE(n.title, '') FROM calendar_event_notes l
         LEFT JOIN notes n ON n.id = l.note_id
         WHERE l.account_id = ? AND l.calendar_id = ? AND l.event_id = ?",
    )
    .bind(account_id)
    .bind(calendar_id)
    .bind(event_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    if note_id == mine.id {
        return Ok(EnsuredNote {
            note_id,
            title: mine.title,
            created: true,
        });
    }
    // Another call linked its note first; ours has no links and was never shown.
    if let Err(e) = crate::commands::notes::delete_note_inner(db, &mine.id).await {
        tracing::warn!(event = "calendar_event_note_drop_failed", note_id = %mine.id, error = %e);
    }
    Ok(EnsuredNote {
        note_id,
        title: winner_title,
        created: false,
    })
}

#[cfg(test)]
#[path = "gcalendar_notes_tests.rs"]
mod tests;
