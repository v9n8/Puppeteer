//! Rows that name a project without a foreign key (`notes.project_id`,
//! `slack_threads.project_id`, see `0001_init.sql`). Purging the project would
//! leave them pointing at an id that no longer exists, so the purge moves them
//! to "no project" first: they stay in the general lists.

use crate::db::Db;

/// Detach notes and threads from project `id` (`project_id = NULL`).
pub(crate) async fn detach_project_refs(db: &Db, id: &str) -> Result<(), sqlx::Error> {
    let notes = sqlx::query("UPDATE notes SET project_id = NULL WHERE project_id = ?")
        .bind(id)
        .execute(db)
        .await?
        .rows_affected();
    let threads = sqlx::query("UPDATE slack_threads SET project_id = NULL WHERE project_id = ?")
        .bind(id)
        .execute(db)
        .await?
        .rows_affected();
    if notes + threads > 0 {
        tracing::info!(
            event = "project_purge_detached",
            project_id = id,
            notes,
            threads
        );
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
        "INSERT INTO slack_threads (id, project_id, created_at, updated_at, deleted_at) VALUES ('t3', 'p1', 'c', 'c', 'd')",
        "INSERT INTO slack_threads (id, project_id, created_at, updated_at) VALUES \
         ('t1', 'p1', 'c', 'c'), ('t2', 'p2', 'c', 'c')",
    ];

    #[tokio::test]
    async fn purge_moves_the_projects_notes_and_threads_to_no_project() {
        let db = db_with(ROWS).await;
        crate::commands::projects::purge_project_inner(
            &db,
            &crate::runs::new_registry(),
            None,
            "p1",
        )
        .await
        .unwrap();
        let dangling: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM notes WHERE project_id = 'p1') \
             + (SELECT COUNT(*) FROM slack_threads WHERE project_id = 'p1')",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(dangling, 0, "no note / thread points at the purged project");
        let trashed: Vec<Option<String>> =
            sqlx::query_scalar("SELECT project_id FROM notes WHERE id = 'n5' UNION ALL SELECT project_id FROM slack_threads WHERE id = 't3'")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            trashed,
            [None, None],
            "trashed note / thread are detached too"
        );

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
                ("n4".into(), p2.clone())
            ]
        );
        let threads = crate::slack_threads::store::list(&db, None, None)
            .await
            .unwrap();
        let mut by_id: Vec<(String, Option<String>)> = threads
            .into_iter()
            .filter(|t| t.id != "t3")
            .map(|t| (t.id, t.project_id))
            .collect();
        by_id.sort();
        assert_eq!(by_id, [("t1".into(), None), ("t2".into(), p2)]);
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

    #[tokio::test]
    async fn a_thread_cannot_be_linked_to_a_trashed_project() {
        let db = db_with(ROWS).await;
        let err = crate::slack_threads::store::check_project(&db, "p1")
            .await
            .unwrap_err();
        assert_eq!(err.code, "project_trashed");
        assert!(err.detail.contains("shop"), "{}", err.detail);
        assert!(crate::slack_threads::store::check_project(&db, "p2")
            .await
            .is_ok());
        let err = crate::slack_threads::store::check_project(&db, "nope")
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid_project");
    }
}
