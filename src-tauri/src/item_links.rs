//! Notes ↔ sessions (runs), the `note_runs` table: link (idempotent, the
//! first source wins; an item without a project takes the run's), unlink,
//! the sessions of an item, the items of a session, and the clean-ups on
//! run / project / item delete.
//! Readers join `runs`, so a link whose run is gone is never listed.

use crate::clock::now_rfc3339 as now;
use crate::db::Db;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tauri::{AppHandle, Emitter};

/// Error carried to the FE as `"<code>: <detail>"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodedError {
    pub code: String,
    pub detail: String,
}

impl CodedError {
    pub fn new(code: impl Into<String>, detail: impl Into<String>) -> Self {
        CodedError {
            code: code.into(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for CodedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl From<CodedError> for String {
    fn from(e: CodedError) -> Self {
        e.to_string()
    }
}

#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkRunResult {
    /// false = the link already existed (kept as is).
    pub created: bool,
    /// The item had no project and took the run's.
    pub project_set: bool,
}

/// Broadcast after any write to notes (same event the windows emit);
/// payload `{ kind }`, `kind` omitted = every kind.
pub const ITEM_CHANGED_EVENT: &str = "item:changed";

/// Where a link came from.
pub const SOURCES: [&str; 4] = ["manual", "picker", "created_from_item", "captured"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Note,
}

impl ItemKind {
    pub const ALL: [ItemKind; 1] = [ItemKind::Note];

    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Note => "note",
        }
    }

    /// The items table.
    fn items(self) -> &'static str {
        match self {
            ItemKind::Note => "notes",
        }
    }

    /// The links table.
    fn links(self) -> &'static str {
        match self {
            ItemKind::Note => "note_runs",
        }
    }

    /// The item column of the links table.
    fn col(self) -> &'static str {
        match self {
            ItemKind::Note => "note_id",
        }
    }

    fn label(self) -> &'static str {
        match self {
            ItemKind::Note => "note",
        }
    }
}

/// `COUNT` of an item's links whose run still exists; `alias` is the items
/// table alias of the enclosing query.
pub fn linked_count_sql(kind: ItemKind, alias: &str) -> String {
    format!(
        "(SELECT COUNT(*) FROM {links} l JOIN runs r ON r.id = l.run_id \
         WHERE l.{col} = {alias}.id AND r.deleted_at IS NULL) AS linked_run_count",
        links = kind.links(),
        col = kind.col(),
    )
}

/// A session linked to a note.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItemRunLink {
    pub item_id: String,
    pub run_id: String,
    /// The run's current project.
    pub project_id: String,
    /// `manual` | `picker` | `created_from_item` | `captured`
    pub source: String,
    pub linked_at: String,
    pub title: Option<String>,
    pub run_type: String,
    pub ref_number: Option<i64>,
    pub status: String,
    pub engine: String,
    pub last_activity_at: Option<String>,
}

/// A note linked to a session.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunLinkedItem {
    pub kind: ItemKind,
    pub id: String,
    /// The note's own title ('' when it has none).
    pub title: String,
    /// The note's content.
    pub text: String,
    pub project_id: Option<String>,
    pub linked_at: String,
}

fn internal(e: impl std::fmt::Display) -> CodedError {
    CodedError::new("internal", e.to_string())
}

/// Emit `item:changed` (`kind` None = every kind).
pub fn emit_changed(app: &AppHandle, kind: Option<ItemKind>) {
    #[derive(Clone, Serialize)]
    struct Payload {
        #[serde(skip_serializing_if = "Option::is_none")]
        kind: Option<ItemKind>,
    }
    let _ = app.emit(ITEM_CHANGED_EVENT, Payload { kind });
}

/// Link an item to a run. Re-linking is a no-op (the first source and time
/// are kept). An item without a project takes the run's.
pub async fn link(
    db: &Db,
    kind: ItemKind,
    item_id: &str,
    run_id: &str,
    source: &str,
) -> Result<LinkRunResult, CodedError> {
    if !SOURCES.contains(&source) {
        return Err(CodedError::new(
            "invalid_source",
            format!("unknown link source: {source}"),
        ));
    }
    // A note in the Trash cannot get new links.
    let item: Option<Option<String>> = sqlx::query_scalar(&format!(
        "SELECT project_id FROM {} WHERE id = ? AND deleted_at IS NULL",
        kind.items()
    ))
    .bind(item_id)
    .fetch_optional(db)
    .await
    .map_err(internal)?;
    let item_project = item.ok_or_else(|| {
        CodedError::new(
            "not_found",
            format!("{} not found: {item_id}", kind.label()),
        )
    })?;
    let run_project: String = sqlx::query_scalar("SELECT project_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| CodedError::new("run_not_found", format!("session not found: {run_id}")))?;
    let ts = now();
    let mut tx = db.begin().await.map_err(internal)?;
    let created = sqlx::query(&format!(
        "INSERT OR IGNORE INTO {} ({}, run_id, project_id, source, linked_at) \
         VALUES (?, ?, ?, ?, ?)",
        kind.links(),
        kind.col()
    ))
    .bind(item_id)
    .bind(run_id)
    .bind(&run_project)
    .bind(source)
    .bind(&ts)
    .execute(&mut *tx)
    .await
    .map_err(internal)?
    .rows_affected()
        > 0;
    let project_set = if item_project.is_none() {
        sqlx::query(&format!(
            "UPDATE {} SET project_id = ?, updated_at = ? WHERE id = ? AND project_id IS NULL",
            kind.items()
        ))
        .bind(&run_project)
        .bind(&ts)
        .bind(item_id)
            .execute(&mut *tx)
            .await
            .map_err(internal)?
            .rows_affected()
            > 0
    } else {
        false
    };
    tx.commit().await.map_err(internal)?;
    Ok(LinkRunResult {
        created,
        project_set,
    })
}

/// Remove one link; `false` when there was none.
pub async fn unlink(
    db: &Db,
    kind: ItemKind,
    item_id: &str,
    run_id: &str,
) -> Result<bool, CodedError> {
    let r = sqlx::query(&format!(
        "DELETE FROM {} WHERE {} = ? AND run_id = ?",
        kind.links(),
        kind.col()
    ))
    .bind(item_id)
    .bind(run_id)
    .execute(db)
    .await
    .map_err(internal)?;
    Ok(r.rows_affected() > 0)
}

/// Sessions linked to an item whose run still exists, most recently active
/// first.
pub async fn runs_of_item(
    db: &Db,
    kind: ItemKind,
    item_id: &str,
) -> Result<Vec<ItemRunLink>, CodedError> {
    let rows = sqlx::query(&format!(
        "SELECT l.{col} AS item_id, l.run_id, l.source, l.linked_at, r.project_id, r.title, \
         r.type, r.ref_number, r.status, r.engine, \
         COALESCE(r.last_activity_at, r.finished_at, r.started_at, r.created_at) AS activity \
         FROM {links} l JOIN runs r ON r.id = l.run_id \
         WHERE l.{col} = ? AND r.deleted_at IS NULL \
         ORDER BY activity DESC, l.linked_at DESC",
        col = kind.col(),
        links = kind.links(),
    ))
    .bind(item_id)
    .fetch_all(db)
    .await
    .map_err(internal)?;
    Ok(rows
        .iter()
        .map(|row| ItemRunLink {
            item_id: row.get("item_id"),
            run_id: row.get("run_id"),
            project_id: row.get("project_id"),
            source: row.get("source"),
            linked_at: row.get("linked_at"),
            title: row.get("title"),
            run_type: row.get("type"),
            ref_number: row.get("ref_number"),
            status: row.get("status"),
            engine: row.get("engine"),
            last_activity_at: row.get("activity"),
        })
        .collect())
}

/// Notes linked to a run, most recently linked first; notes in the Trash are
/// left out (their links stay for a restore).
pub async fn items_of_run(db: &Db, run_id: &str) -> Result<Vec<RunLinkedItem>, CodedError> {
    let notes = sqlx::query(
        "SELECT n.id, n.title, n.content AS text, n.project_id, l.linked_at \
         FROM note_runs l JOIN notes n ON n.id = l.note_id \
         WHERE l.run_id = ? AND n.deleted_at IS NULL ORDER BY l.linked_at DESC",
    )
    .bind(run_id)
    .fetch_all(db)
    .await
    .map_err(internal)?;
    Ok(notes
        .iter()
        .map(|row| RunLinkedItem {
            kind: ItemKind::Note,
            id: row.get("id"),
            title: row.get("title"),
            text: row.get("text"),
            project_id: row.get("project_id"),
            linked_at: row.get("linked_at"),
        })
        .collect())
}

/// Drop every note link of a deleted run (on the run delete's transaction);
/// returns how many went.
pub async fn delete_for_run(conn: &mut sqlx::SqliteConnection, run_id: &str) -> Result<u64, sqlx::Error> {
    let mut n = 0;
    for kind in ItemKind::ALL {
        n += sqlx::query(&format!("DELETE FROM {} WHERE run_id = ?", kind.links()))
            .bind(run_id)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    Ok(n)
}

/// Drop every note link of a project's runs (call BEFORE the project
/// row goes: its runs cascade away with it). Returns how many went.
pub async fn delete_for_project(db: &Db, project_id: &str) -> Result<u64, sqlx::Error> {
    let mut n = 0;
    for kind in ItemKind::ALL {
        n += sqlx::query(&format!(
            "DELETE FROM {} WHERE project_id = ?1 \
             OR run_id IN (SELECT id FROM runs WHERE project_id = ?1)",
            kind.links()
        ))
        .bind(project_id)
        .execute(db)
        .await?
        .rows_affected();
    }
    Ok(n)
}

/// Drop the links of deleted items (explicit: a connection without
/// `foreign_keys` would not cascade).
pub async fn delete_for_items<'e, E>(exec: E, kind: ItemKind, id: &str) -> Result<(), sqlx::Error>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(&format!(
        "DELETE FROM {} WHERE {} = ?",
        kind.links(),
        kind.col()
    ))
    .bind(id)
    .execute(exec)
    .await?;
    Ok(())
}

/// Turn an item's capture run (`add_note` with a `run_id`) into a
/// `captured` link. Best-effort: an unknown run is skipped. True = linked.
pub async fn link_captured(db: &Db, kind: ItemKind, item_id: &str, run_id: Option<&str>) -> bool {
    let Some(run_id) = run_id.filter(|r| !r.is_empty()) else {
        return false;
    };
    match link(db, kind, item_id, run_id, "captured").await {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(event = "item_capture_link_failed", kind = kind.as_str(), error = %e);
            false
        }
    }
}

/// An item's current project (after a `captured` link may have set it).
pub async fn project_of(db: &Db, kind: ItemKind, item_id: &str) -> Option<String> {
    sqlx::query_scalar(&format!(
        "SELECT project_id FROM {} WHERE id = ?",
        kind.items()
    ))
    .bind(item_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_support::memory_db;

    async fn insert_run(db: &Db, id: &str, project_id: &str, activity: &str) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, \
             last_activity_at) VALUES (?, ?, 'session', 'done', 'claude', ?, ?, ?)",
        )
        .bind(id)
        .bind(project_id)
        .bind(activity)
        .bind(format!("Run {id}"))
        .bind(activity)
        .execute(db)
        .await
        .unwrap();
    }

    async fn insert_note(db: &Db, id: &str, project_id: Option<&str>) {
        sqlx::query(
            "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at) \
             VALUES (?, 'T', 'body', ?, 0, '2026-01-01', '2026-01-01')",
        )
        .bind(id)
        .bind(project_id)
        .execute(db)
        .await
        .unwrap();
    }

    async fn count(db: &Db, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn links_are_idempotent_and_adopt_the_run_project() {
        let db = memory_db().await;
        insert_run(&db, "r1", "p2", "2026-02-01T00:00:00Z").await;
        insert_run(&db, "r2", "p2", "2026-03-01T00:00:00Z").await;
        insert_note(&db, "n1", None).await;

        let r = link(&db, ItemKind::Note, "n1", "r1", "picker")
            .await
            .unwrap();
        assert!(r.created && r.project_set);
        let project: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM notes WHERE id = 'n1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(project.as_deref(), Some("p2"));
        assert_eq!(
            project_of(&db, ItemKind::Note, "n1").await.as_deref(),
            Some("p2")
        );
        assert_eq!(project_of(&db, ItemKind::Note, "nope").await, None);
        // Re-link: no-op, the first source is kept.
        let r = link(&db, ItemKind::Note, "n1", "r1", "manual")
            .await
            .unwrap();
        assert!(!r.created && !r.project_set);
        link(&db, ItemKind::Note, "n1", "r2", "created_from_item")
            .await
            .unwrap();
        let links = runs_of_item(&db, ItemKind::Note, "n1").await.unwrap();
        let got: Vec<(&str, &str)> = links
            .iter()
            .map(|l| (l.run_id.as_str(), l.source.as_str()))
            .collect();
        assert_eq!(got, [("r2", "created_from_item"), ("r1", "picker")]);
        assert_eq!(links[1].title.as_deref(), Some("Run r1"));

        // A note that has a project keeps it.
        insert_note(&db, "n2", Some("p1")).await;
        let r = link(&db, ItemKind::Note, "n2", "r1", "manual")
            .await
            .unwrap();
        assert!(r.created && !r.project_set);
        assert_eq!(project_of(&db, ItemKind::Note, "n2").await.as_deref(), Some("p1"));
        let items = items_of_run(&db, "r1").await.unwrap();
        let mut ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["n1", "n2"]);
        assert!(items.iter().all(|i| i.kind == ItemKind::Note && i.text == "body"));

        // The list count joins runs.
        let n: i64 = sqlx::query_scalar(&format!(
            "SELECT {} FROM notes n WHERE n.id = 'n1'",
            linked_count_sql(ItemKind::Note, "n")
        ))
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(n, 2);

        // Errors.
        let e = link(&db, ItemKind::Note, "n1", "r1", "bogus")
            .await
            .unwrap_err();
        assert_eq!(e.code, "invalid_source");
        let e = link(&db, ItemKind::Note, "n1", "nope", "manual")
            .await
            .unwrap_err();
        assert_eq!(e.code, "run_not_found");
        let e = link(&db, ItemKind::Note, "nope", "r1", "manual")
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[tokio::test]
    async fn runs_in_the_trash_are_hidden_but_keep_their_links() {
        let db = memory_db().await;
        insert_run(&db, "r1", "p1", "2026-02-01T00:00:00Z").await;
        insert_run(&db, "r2", "p1", "2026-02-02T00:00:00Z").await;
        insert_note(&db, "n1", Some("p1")).await;
        for r in ["r1", "r2"] {
            link(&db, ItemKind::Note, "n1", r, "manual").await.unwrap();
        }
        sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'")
            .execute(&db)
            .await
            .unwrap();
        let links = runs_of_item(&db, ItemKind::Note, "n1").await.unwrap();
        assert_eq!(links.iter().map(|l| l.run_id.as_str()).collect::<Vec<_>>(), ["r2"]);
        let n: i64 = sqlx::query_scalar(&format!(
            "SELECT {} FROM notes n WHERE n.id = 'n1'",
            linked_count_sql(ItemKind::Note, "n")
        ))
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(count(&db, "note_runs").await, 2);
    }

    #[tokio::test]
    async fn notes_in_the_trash_are_hidden_and_cannot_be_linked() {
        let db = memory_db().await;
        insert_run(&db, "r1", "p1", "2026-02-01T00:00:00Z").await;
        insert_run(&db, "r2", "p1", "2026-02-02T00:00:00Z").await;
        insert_note(&db, "n1", Some("p1")).await;
        insert_note(&db, "n2", Some("p1")).await;
        for n in ["n1", "n2"] {
            link(&db, ItemKind::Note, n, "r1", "manual").await.unwrap();
        }
        sqlx::query("UPDATE notes SET deleted_at = 'd' WHERE id = 'n1'")
            .execute(&db)
            .await
            .unwrap();
        let items = items_of_run(&db, "r1").await.unwrap();
        assert_eq!(items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["n2"]);
        let e = link(&db, ItemKind::Note, "n1", "r2", "manual")
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
        assert_eq!(count(&db, "note_runs").await, 2, "the trashed note keeps its link");
    }

    #[tokio::test]
    async fn links_are_cleaned_up_and_hide_missing_runs() {
        let db = memory_db().await;
        insert_run(&db, "r1", "p1", "2026-02-01T00:00:00Z").await;
        insert_run(&db, "r2", "p1", "2026-02-02T00:00:00Z").await;
        insert_run(&db, "r3", "p2", "2026-02-03T00:00:00Z").await;
        insert_note(&db, "n1", Some("p1")).await;
        for r in ["r1", "r2", "r3"] {
            link(&db, ItemKind::Note, "n1", r, "manual").await.unwrap();
        }

        // A run removed behind our back: hidden.
        sqlx::query("DELETE FROM runs WHERE id = 'r1'")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            runs_of_item(&db, ItemKind::Note, "n1").await.unwrap().len(),
            2
        );

        // The run-delete path drops the links.
        let registry = crate::runs::RunRegistry::default();
        crate::commands::runs::delete_run_inner(&db, &registry, "r2")
            .await
            .unwrap();
        assert_eq!(delete_for_run(&mut db.acquire().await.unwrap(), "r1").await.unwrap(), 1);
        assert_eq!(count(&db, "note_runs").await, 1);

        // Project removal (r3 is p2's).
        assert_eq!(delete_for_project(&db, "p2").await.unwrap(), 1);
        assert_eq!(count(&db, "note_runs").await, 0);

        // Unlink + item delete.
        insert_run(&db, "r4", "p1", "2026-02-04T00:00:00Z").await;
        link(&db, ItemKind::Note, "n1", "r4", "manual")
            .await
            .unwrap();
        assert!(unlink(&db, ItemKind::Note, "n1", "r4").await.unwrap());
        assert!(!unlink(&db, ItemKind::Note, "n1", "r4").await.unwrap());
        link(&db, ItemKind::Note, "n1", "r4", "manual")
            .await
            .unwrap();
        delete_for_items(&db, ItemKind::Note, "n1").await.unwrap();
        assert_eq!(count(&db, "note_runs").await, 0);
    }
}
