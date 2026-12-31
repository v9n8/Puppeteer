use crate::db::Db;
use crate::item_links::{self, ItemKind};
use crate::note_work::{NoteWork, NoteWorkPatch};
use serde::Serialize;
use sqlx::Row;
use tauri::{AppHandle, State};
use uuid::Uuid;

/// Every command here is refused while it is off (`features::require`).
pub const FEATURE: &str = "productivity.notes";

/// A single quick note. `title` is a short label (may be empty — the UI falls
/// back to the first line of `content`), `content` is markdown. `project_id`
/// optionally links the note to a project. Sessions (runs) are linked through
/// `note_runs` (see `item_links`); `linked_run_count` counts those whose run
/// still exists. `position` orders the list (ascending: lower value sits
/// higher / top). Drag-and-drop reorder rewrites positions. `work` (deadline,
/// priority, status) is flattened to top-level keys; the reminder mark
/// `reminded_for` stays in the DB.
#[derive(Debug, Serialize, Clone)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub content: String,
    pub project_id: Option<String>,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
    pub linked_run_count: i64,
    #[serde(flatten)]
    pub work: NoteWork,
}

fn row_to_note(row: &sqlx::sqlite::SqliteRow) -> Note {
    Note {
        id: row.get("id"),
        title: row.get("title"),
        content: row.get("content"),
        project_id: row.get("project_id"),
        position: row.get("position"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        linked_run_count: row.get("linked_run_count"),
        work: NoteWork::from_row(row),
    }
}

/// List notes, newest-priority first; notes in the Trash are left out. When
/// `project_id` is `Some`, only notes linked to that project are returned;
/// otherwise all notes are returned.
#[tauri::command]
pub async fn list_notes(
    db: State<'_, Db>,
    project_id: Option<String>,
) -> Result<Vec<Note>, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    list_notes_inner(db.inner(), project_id.as_deref(), None).await
}

/// Escape `%`, `_` and the escape char itself for a `LIKE ... ESCAPE '\'`.
pub(crate) fn like_pattern(query: &str) -> String {
    let mut out = String::with_capacity(query.len() + 2);
    out.push('%');
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// [`list_notes`] plus an optional case-insensitive (ASCII) substring search
/// over title and content. A blank `query` means no search.
pub async fn list_notes_inner(
    db: &Db,
    project_id: Option<&str>,
    query: Option<&str>,
) -> Result<Vec<Note>, String> {
    let query = query.map(str::trim).filter(|q| !q.is_empty());
    let mut sql = format!(
        "SELECT n.id, n.title, n.content, n.project_id, n.position, n.created_at, n.updated_at, \
         n.due_date, n.due_time, n.priority, n.status, {} FROM notes n WHERE n.deleted_at IS NULL",
        item_links::linked_count_sql(ItemKind::Note, "n")
    );
    if project_id.is_some() {
        sql.push_str(" AND n.project_id = ?");
    }
    if query.is_some() {
        sql.push_str(" AND (n.title LIKE ? ESCAPE '\\' OR n.content LIKE ? ESCAPE '\\')");
    }
    sql.push_str(" ORDER BY n.position ASC, n.updated_at DESC");
    let mut q = sqlx::query(&sql);
    if let Some(pid) = project_id {
        q = q.bind(pid);
    }
    if let Some(text) = query {
        let pattern = like_pattern(text);
        q = q.bind(pattern.clone()).bind(pattern);
    }
    let rows = q.fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_note).collect())
}

/// One note by id (from the pool or inside a transaction); one in the Trash is
/// not found.
pub async fn get_note<'e, E: sqlx::SqliteExecutor<'e>>(db: E, id: &str) -> Result<Note, String> {
    let row = sqlx::query(&format!(
        "SELECT n.id, n.title, n.content, n.project_id, n.position, n.created_at, n.updated_at, \
         n.due_date, n.due_time, n.priority, n.status, {} FROM notes n WHERE n.id = ? AND n.deleted_at IS NULL",
        item_links::linked_count_sql(ItemKind::Note, "n")
    ))
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| format!("note not found: {id}"))?;
    Ok(row_to_note(&row))
}

#[tauri::command]
pub async fn add_note(
    db: State<'_, Db>,
    title: String,
    content: String,
    project_id: Option<String>,
    run_id: Option<String>,
) -> Result<Note, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    add_note_inner(db.inner(), &title, &content, project_id, run_id).await
}

pub async fn add_note_inner(
    db: &Db,
    title: &str,
    content: &str,
    project_id: Option<String>,
    run_id: Option<String>,
) -> Result<Note, String> {
    let title = title.trim().to_string();
    let content = content.trim().to_string();
    if title.is_empty() && content.is_empty() {
        return Err("a title or content is required".into());
    }
    let id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    // New notes go to the top (highest priority) by taking a position below the
    // current minimum.
    let min_pos: Option<i64> = sqlx::query("SELECT MIN(position) AS min_pos FROM notes")
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?
        .get("min_pos");
    let position = min_pos.unwrap_or(0) - 1;

    sqlx::query(
        "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&title)
    .bind(&content)
    .bind(&project_id)
    .bind(position)
    .bind(&now)
    .bind(&now)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    // The run it was captured from becomes a `captured` session link.
    let linked = item_links::link_captured(db, ItemKind::Note, &id, run_id.as_deref()).await;
    // A project-less capture took the run's project with the link.
    let project_id = match project_id {
        None if linked => item_links::project_of(db, ItemKind::Note, &id).await,
        other => other,
    };

    Ok(Note {
        id,
        title,
        content,
        project_id,
        position,
        created_at: now.clone(),
        updated_at: now,
        linked_run_count: linked as i64,
        work: NoteWork::default(),
    })
}

#[tauri::command]
pub async fn update_note(
    db: State<'_, Db>,
    id: String,
    title: String,
    content: String,
) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    update_note_inner(db.inner(), &id, &title, &content).await
}

pub async fn update_note_inner(db: &Db, id: &str, title: &str, content: &str) -> Result<(), String> {
    let title = title.trim().to_string();
    let content = content.trim().to_string();
    if title.is_empty() && content.is_empty() {
        return Err("a title or content is required".into());
    }
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("UPDATE notes SET title = ?, content = ?, updated_at = ? WHERE id = ?")
        .bind(&title)
        .bind(&content)
        .bind(&now)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Change a note's work fields: keys absent from `patch` keep their value,
/// `null` clears (see [`NoteWorkPatch`]). An invalid result writes nothing.
#[tauri::command]
pub async fn set_note_fields(db: State<'_, Db>, id: String, patch: NoteWorkPatch) -> Result<Note, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    set_note_fields_inner(db.inner(), &id, &patch).await
}

/// Read, patch and write in one `BEGIN IMMEDIATE` transaction: a concurrent
/// writer (`sidecar-mcp`) is waited for and merged on, never undone. An error
/// drops the transaction, which rolls it back.
pub async fn set_note_fields_inner(db: &Db, id: &str, patch: &NoteWorkPatch) -> Result<Note, String> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let current = get_note(&mut *tx, id).await?;
    if patch.is_empty() {
        return Ok(current);
    }
    let work = current.work.apply(patch)?;
    let now = chrono::Utc::now().to_rfc3339();
    // A changed deadline drops the reminder mark, so the new one is reminded
    // too (even when it goes back to a deadline reminded before). On the
    // right-hand side the columns still hold the old row's values.
    sqlx::query(
        "UPDATE notes SET due_date = ?, due_time = ?, priority = ?, status = ?, updated_at = ?, \
         reminded_for = CASE WHEN due_date IS ? AND due_time IS ? THEN reminded_for ELSE NULL END \
         WHERE id = ?",
    )
    .bind(&work.due_date)
    .bind(&work.due_time)
    .bind(work.priority)
    .bind(&work.status)
    .bind(&now)
    .bind(&work.due_date)
    .bind(&work.due_time)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let note = get_note(&mut *tx, id).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(note)
}

/// Link or unlink a note from a project. Pass `None` to clear the link. Session
/// links are independent of it (a session may live in another project).
#[tauri::command]
pub async fn set_note_project(
    db: State<'_, Db>,
    id: String,
    project_id: Option<String>,
) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    set_note_project_inner(db.inner(), &id, project_id.as_deref()).await
}

pub async fn set_note_project_inner(
    db: &Db,
    id: &str,
    project_id: Option<&str>,
) -> Result<(), String> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("UPDATE notes SET project_id = ?, updated_at = ? WHERE id = ?")
        .bind(project_id)
        .bind(&now)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Moves the note to the Trash; its session links stay for a restore.
#[tauri::command]
pub async fn delete_note(app: AppHandle, db: State<'_, Db>, id: String) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    // Only the Trash is told: the UI broadcasts `item:changed` after its own writes.
    if crate::trash_kinds::note::trash(db.inner(), &id).await? {
        crate::commands::trash::emit_changed(&app);
    }
    Ok(())
}

/// The hard delete, with the session links: a purge from the Trash and
/// "Make secret" (the plaintext must not stay in the Trash).
pub async fn delete_note_inner(db: &Db, id: &str) -> Result<(), String> {
    item_links::delete_for_items(db, ItemKind::Note, id)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM notes WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The Trash purge: like [`delete_note_inner`], but only while the note is
/// still in the Trash. A Restore landing after the caller's Trash check must
/// not lose a live note or its links, so the guarded delete runs first and the
/// links go in the same transaction.
pub(crate) async fn purge_trashed_note(db: &Db, id: &str) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let deleted = sqlx::query("DELETE FROM notes WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if deleted == 0 {
        return Err(crate::trash_kinds::shared::NOT_IN_TRASH.to_string());
    }
    item_links::delete_for_items(&mut *tx, ItemKind::Note, id)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())
}

/// Moves notes to the Trash in a single transaction (a folder delete), so a
/// failure mid-way leaves every note where it was.
#[tauri::command]
pub async fn delete_notes(app: AppHandle, db: State<'_, Db>, ids: Vec<String>) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    if crate::trash_kinds::note::trash_many(db.inner(), &ids).await? > 0 {
        crate::commands::trash::emit_changed(&app);
    }
    Ok(())
}

/// Persist a new order. The frontend sends the full list of ids top-to-bottom;
/// each row's position becomes its index, so the ordering is stable regardless
/// of prior position values. Done in one transaction to avoid partial reorders.
#[tauri::command]
pub async fn reorder_notes(db: State<'_, Db>, ids: Vec<String>) -> Result<(), String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let mut tx = db.inner().begin().await.map_err(|e| e.to_string())?;
    for (index, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE notes SET position = ? WHERE id = ?")
            .bind(index as i64)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
#[path = "notes_fields_tests.rs"]
mod fields_tests;

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("50%_off"), "%50\\%\\_off%");
        assert_eq!(like_pattern("a\\b"), "%a\\\\b%");
    }

    #[tokio::test]
    async fn search_matches_title_or_content_and_respects_project() {
        let db = db().await;
        add_note_inner(&db, "Release plan", "ship it", Some("p1".into()), None).await.unwrap();
        add_note_inner(&db, "", "the release is 50% done", None, None).await.unwrap();
        add_note_inner(&db, "Groceries", "milk", Some("p1".into()), None).await.unwrap();

        let hits = list_notes_inner(&db, None, Some("RELEASE")).await.unwrap();
        assert_eq!(hits.len(), 2, "case-insensitive over title and content");
        let hits = list_notes_inner(&db, Some("p1"), Some("release")).await.unwrap();
        assert_eq!(hits.len(), 1);
        // A literal % is not a wildcard.
        let hits = list_notes_inner(&db, None, Some("50%")).await.unwrap();
        assert_eq!(hits.len(), 1);
        let hits = list_notes_inner(&db, None, Some("%")).await.unwrap();
        assert_eq!(hits.len(), 1);
        // Blank query = plain list.
        assert_eq!(list_notes_inner(&db, None, Some("  ")).await.unwrap().len(), 3);
    }
}
