//! Rows that name a project without a foreign key (`notes.project_id`, see
//! `0001_init.sql`). Purging the project would leave them pointing at an id
//! that no longer exists, so the purge moves them to "no project" first: they
//! stay in the general lists.

use crate::db::Db;

/// Detach notes from project `id` (`project_id = NULL`).
pub(crate) async fn detach_project_refs(db: &Db, id: &str) -> Result<(), sqlx::Error> {
    let notes = sqlx::query("UPDATE notes SET project_id = NULL WHERE project_id = ?")
        .bind(id)
        .execute(db)
        .await?
        .rows_affected();
    if notes > 0 {
        tracing::info!(event = "project_purge_detached", project_id = id, notes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::db::Db;

    async fn db_with(rows: &[&str]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in rows {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    const ROWS: &[&str] = &[
        "INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('p1', 'shop', '/w/shop', 'c', 'd')",
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'other', '/w/other', 'c')",
        "INSERT INTO notes (id, title, project_id, position, created_at, updated_at) VALUES \
         ('n1', 'a', 'p1', 0, 'c', 'c'), ('n2', 'b', 'p1', 1, 'c', 'c'), ('n3', 'c', 'p1', 2, 'c', 'c'), \
         ('n4', 'd', 'p2', 3, 'c', 'c')",
        // Rows already in the Trash point at the project too; a purge detaches them as well.
        "INSERT INTO notes (id, title, project_id, position, created_at, updated_at, deleted_at) VALUES \
         ('n5', 'e', 'p1', 4, 'c', 'c', 'd')",
    ];

    #[tokio::test]
    async fn purge_moves_the_projects_notes_to_no_project() {
        let db = db_with(ROWS).await;
        crate::commands::projects::purge_project_inner(
            &db,
            &crate::runs::new_registry(),
            None,
            "p1",
        )
        .await
        .unwrap();
        let dangling: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes WHERE project_id = 'p1'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(dangling, 0, "no note points at the purged project");
        let trashed: Option<String> = sqlx::query_scalar("SELECT project_id FROM notes WHERE id = 'n5'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(trashed, None, "a trashed note is detached too");

        // "No project" rows show in the general lists; other projects keep theirs.
        let notes = crate::commands::notes::list_notes_inner(&db, None, None)
            .await
            .unwrap();
        let mut by_id: Vec<(String, Option<String>)> = notes
            .into_iter()
            .filter(|n| n.id != "n5")
            .map(|n| (n.id, n.project_id))
            .collect();
        by_id.sort();
        let p2 = Some("p2".to_string());
        assert_eq!(
            by_id,
            [
                ("n1".into(), None),
                ("n2".into(), None),
                ("n3".into(), None),
                ("n4".into(), p2)
            ]
        );
    }

    #[tokio::test]
    async fn a_refused_purge_detaches_nothing() {
        let db = db_with(ROWS).await;
        assert!(crate::commands::projects::purge_project_inner(
            &db,
            &crate::runs::new_registry(),
            None,
            "p2"
        )
        .await
        .is_err());
        let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes WHERE project_id = 'p2'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(kept, 1);
    }
}
