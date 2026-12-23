//! Which main session a side chat belongs to, for code outside `side_chat`:
//! a side chat's permission prompt notifies as its main session, and the phone
//! never hears of a side chat.

use crate::db::Db;

/// The main session of side chat `run_id`; None for any other run. A DB error
/// is logged and read as "not a side chat": prompts are rare and the desktop
/// must not lose one over a failed lookup.
pub(crate) async fn main_of_side(db: &Db, run_id: &str) -> Option<String> {
    lookup(db, run_id).await.ok().flatten()
}

/// The main session of side chat `run_id`, or the logged DB error: a caller
/// that must fail closed (the phone) decides what an error means.
pub(crate) async fn lookup(db: &Db, run_id: &str) -> Result<Option<String>, sqlx::Error> {
    let found: Result<Option<Option<String>>, sqlx::Error> =
        sqlx::query_scalar("SELECT side_of_run_id FROM runs WHERE id = ?").bind(run_id).fetch_optional(db).await;
    found.map(Option::flatten).inspect_err(|e| tracing::warn!(event = "side_chat_lookup_failed", run_id, error = %e))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
            "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('main', 'p1', 'session', 'done', 'claude', 'c')",
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id)
             VALUES ('side', 'p1', 'session', 'running', 'codex', 'c', 'main')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    #[tokio::test]
    async fn a_side_chat_names_its_main_session() {
        assert_eq!(main_of_side(&db().await, "side").await.as_deref(), Some("main"));
    }

    #[tokio::test]
    async fn every_open_side_chat_of_a_main_session_names_it() {
        // SE-08 (0077): one main session keeps several open side chats, one per tab.
        let db = db().await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id)
             VALUES ('side2', 'p1', 'session', 'running', 'claude', 'c', 'main')",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(main_of_side(&db, "side").await.as_deref(), Some("main"));
        assert_eq!(main_of_side(&db, "side2").await.as_deref(), Some("main"));
    }

    #[tokio::test]
    async fn a_normal_or_unknown_run_is_no_side_chat() {
        let db = db().await;
        assert_eq!(main_of_side(&db, "main").await, None);
        assert_eq!(main_of_side(&db, "nope").await, None);
    }

    #[tokio::test]
    async fn a_failed_lookup_is_an_error_but_no_side_chat_for_the_desktop() {
        // No migrations: the `runs` table is missing, so the query fails.
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        assert!(lookup(&db, "side").await.is_err());
        assert_eq!(main_of_side(&db, "side").await, None);
    }
}
