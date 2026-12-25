//! What every kind of the Trash does the same way: the stamp, the "is it in
//! the Trash" lookup, the restore that refuses a name a live row already uses,
//! and the coded name errors the UI translates (`src/lib/backendError.ts`).
//!
//! `table` is always a constant of a kind file, never user input, so it can be
//! put in the SQL text.

use crate::db::Db;

/// What a kind still without Trash support answers.
pub(crate) const NOT_SUPPORTED: &str = "not supported yet";

/// A restore or purge of a row that is not in the Trash, so one stray call
/// cannot wipe a live item (like `purge_run`).
pub(crate) const NOT_IN_TRASH: &str = "Item is not in the Trash — move it there first";

/// The `deleted_at` stamp: now, in RFC 3339 like the runs' and projects' one.
pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// A restore blocked by a live row with the same name. The detail after the
/// quoted name holds no `'`: the UI takes the name from the first to the last one.
pub(crate) fn name_taken(name: &str) -> String {
    format!(
        "trash_name_taken: '{name}' is already used by an item that is not in the Trash. \
         Rename or delete that one, then restore again."
    )
}

/// A create, rename or import blocked by a row in the Trash with the same name.
// Used once the kind tasks (TB-04…TB-10) check names against the Trash.
#[allow(dead_code)]
pub(crate) fn name_in_trash(name: &str) -> String {
    format!(
        "trash_name_in_trash: '{name}' belongs to an item in the Trash. \
         Restore it or delete it permanently first."
    )
}

/// Moves the live row `id` of `table` to the Trash; `false` when there is no
/// such live row (gone, or in the Trash already).
// Used once the kind tasks (TB-04…TB-10) make their delete commands trash.
#[allow(dead_code)]
pub(crate) async fn stamp(db: &Db, table: &'static str, id: &str) -> Result<bool, String> {
    let sql = format!("UPDATE {table} SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL");
    let r = sqlx::query(&sql)
        .bind(now())
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.rows_affected() > 0)
}

/// Whether the row `id` of `table` is in the Trash (a purge refuses any other).
// Used once the kind tasks (TB-04…TB-10) fill their `purge`.
#[allow(dead_code)]
pub(crate) async fn in_trash(db: &Db, table: &'static str, id: &str) -> Result<bool, String> {
    let sql = format!("SELECT 1 FROM {table} WHERE id = ? AND deleted_at IS NOT NULL");
    let found: Option<i64> = sqlx::query_scalar(&sql)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(found.is_some())
}

/// Takes the row `id` of `table` out of the Trash. `twin_sql` (one `?`, the
/// row's id) returns the row's name when a live row already uses it; the
/// restore is then refused with [`name_taken`]. A row not in the Trash is
/// refused with [`NOT_IN_TRASH`].
// Used once the kind tasks (TB-04…TB-10) fill their `restore`.
#[allow(dead_code)]
pub(crate) async fn restore_checked(
    db: &Db,
    table: &'static str,
    id: &str,
    twin_sql: Option<&str>,
) -> Result<(), String> {
    if let Some(twin_sql) = twin_sql {
        let twin: Option<String> = sqlx::query_scalar(twin_sql)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(name) = twin {
            return Err(name_taken(&name));
        }
    }
    let sql = format!("UPDATE {table} SET deleted_at = NULL WHERE id = ? AND deleted_at IS NOT NULL");
    let r = sqlx::query(&sql).bind(id).execute(db).await.map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(NOT_IN_TRASH.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "t";
    const TWIN: &str = "SELECT t.name FROM t JOIN t o \
                        ON o.id != t.id AND o.deleted_at IS NULL AND o.name = t.name \
                        WHERE t.id = ?";

    async fn scratch_db(rows: &[&str]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE t (id TEXT PRIMARY KEY, name TEXT NOT NULL, deleted_at TEXT)")
            .execute(&db)
            .await
            .unwrap();
        for sql in rows {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    async fn deleted_at(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT deleted_at FROM t WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[test]
    fn now_is_rfc3339() {
        chrono::DateTime::parse_from_rfc3339(&now()).unwrap();
    }

    #[test]
    fn name_errors_are_coded_and_quote_the_whole_name() {
        let taken = name_taken("Bob's style");
        assert!(taken.starts_with("trash_name_taken: 'Bob's style' "), "{taken}");
        assert_eq!(name_taken("x").matches('\'').count(), 2, "no quote after the name");
        let in_trash = name_in_trash("Bob's style");
        assert!(in_trash.starts_with("trash_name_in_trash: 'Bob's style' "), "{in_trash}");
        assert_eq!(name_in_trash("x").matches('\'').count(), 2, "no quote after the name");
    }

    #[tokio::test]
    async fn stamp_moves_once() {
        let db = scratch_db(&["INSERT INTO t (id, name) VALUES ('a', 'A')"]).await;
        assert!(stamp(&db, TABLE, "a").await.unwrap());
        let first = deleted_at(&db, "a").await.expect("stamped");
        chrono::DateTime::parse_from_rfc3339(&first).unwrap();
        assert!(!stamp(&db, TABLE, "a").await.unwrap(), "in the Trash already");
        assert_eq!(deleted_at(&db, "a").await, Some(first), "the first stamp is kept");
        assert!(!stamp(&db, TABLE, "gone").await.unwrap());
    }

    #[tokio::test]
    async fn in_trash_sees_only_stamped_rows() {
        let db = scratch_db(&[
            "INSERT INTO t (id, name) VALUES ('live', 'A')",
            "INSERT INTO t (id, name, deleted_at) VALUES ('trashed', 'B', 'd')",
        ])
        .await;
        assert!(!in_trash(&db, TABLE, "live").await.unwrap());
        assert!(in_trash(&db, TABLE, "trashed").await.unwrap());
        assert!(!in_trash(&db, TABLE, "gone").await.unwrap());
    }

    #[tokio::test]
    async fn restore_checked_clears_the_stamp() {
        let db = scratch_db(&[
            "INSERT INTO t (id, name, deleted_at) VALUES ('a', 'A', 'd')",
            "INSERT INTO t (id, name) VALUES ('b', 'B')",
        ])
        .await;
        restore_checked(&db, TABLE, "a", Some(TWIN)).await.unwrap();
        assert_eq!(deleted_at(&db, "a").await, None);
    }

    #[tokio::test]
    async fn restore_checked_refuses_a_live_twin() {
        let db = scratch_db(&[
            "INSERT INTO t (id, name, deleted_at) VALUES ('old', 'Bob''s', 'd')",
            "INSERT INTO t (id, name) VALUES ('new', 'Bob''s')",
        ])
        .await;
        let err = restore_checked(&db, TABLE, "old", Some(TWIN)).await.unwrap_err();
        assert!(err.starts_with("trash_name_taken: 'Bob's' "), "{err}");
        assert_eq!(deleted_at(&db, "old").await.as_deref(), Some("d"), "stays in the Trash");
        // A trashed twin does not block.
        sqlx::query("UPDATE t SET deleted_at = 'd2' WHERE id = 'new'").execute(&db).await.unwrap();
        restore_checked(&db, TABLE, "old", Some(TWIN)).await.unwrap();
    }

    #[tokio::test]
    async fn restore_of_a_live_row_is_refused() {
        let db = scratch_db(&["INSERT INTO t (id, name) VALUES ('a', 'A')"]).await;
        assert_eq!(restore_checked(&db, TABLE, "a", None).await, Err(NOT_IN_TRASH.to_string()));
        assert_eq!(restore_checked(&db, TABLE, "gone", None).await, Err(NOT_IN_TRASH.to_string()));
    }
}
