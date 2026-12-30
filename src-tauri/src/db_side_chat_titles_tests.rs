//! Migration 0083: the app-made titles of side chats ("<main title> (side chat)")
//! are cleared, open, closed and trashed alike; kept side chats, main sessions
//! and forks keep theirs.

use crate::db::test_support::db_before;

type TitleRow = (String, Option<String>, i64);

async fn titles(db: &super::Db) -> Vec<TitleRow> {
    sqlx::query_as("SELECT id, title, title_auto FROM runs ORDER BY id").fetch_all(db).await.unwrap()
}

#[tokio::test]
async fn old_side_chat_titles_are_cleared_and_kept_sessions_keep_theirs() {
    let db = db_before("0083").await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, title_auto) \
         VALUES ('m', 'p1', 'session', 'done', 'claude', 'c', 'Refactor', 1)",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, side_of_run_id, side_from) \
         VALUES ('s_open', 'p1', 'session', 'done', 'claude', 'c1', 'Refactor (side chat)', 'm', 10)",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, side_of_run_id, side_from, archived_at) \
         VALUES ('s_closed', 'p1', 'session', 'done', 'claude', 'c2', 'Refactor (side chat)', 'm', 10, 'a')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, side_of_run_id, side_from, deleted_at) \
         VALUES ('s_trashed', 'p1', 'session', 'done', 'claude', 'c3', 'Refactor (side chat)', 'm', 10, 'd')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title) \
         VALUES ('t_kept', 'p1', 'session', 'done', 'claude', 'c4', 'Refactor (side chat)')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, forked_from_run_id) \
         VALUES ('u_fork', 'p1', 'session', 'done', 'claude', 'c5', 'Refactor (fork)', 'm')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let side = |id: &str| -> TitleRow { (id.to_string(), None, 0) };
    let titled = |id: &str, title: &str, auto: i64| -> TitleRow { (id.to_string(), Some(title.to_string()), auto) };
    assert_eq!(
        titles(&db).await,
        vec![
            titled("m", "Refactor", 1),
            side("s_closed"),
            side("s_open"),
            side("s_trashed"),
            titled("t_kept", "Refactor (side chat)", 0),
            titled("u_fork", "Refactor (fork)", 0),
        ]
    );
}
