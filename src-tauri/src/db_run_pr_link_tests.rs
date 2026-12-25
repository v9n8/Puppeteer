//! Migration 0071 (TU-12): a run's PR link columns are added empty, and every change of
//! `runs.flag_id` (any writer, a flag deletion too) stamps `flag_set_at`; writing the
//! same flag again does not.

use crate::db::test_support::db_before;

async fn has_column(db: &super::Db, name: &str) -> bool {
    let sql = "SELECT COUNT(*) FROM pragma_table_info('runs') WHERE name = ?";
    sqlx::query_scalar::<_, i64>(sql).bind(name).fetch_one(db).await.unwrap() == 1
}

async fn set_at(db: &super::Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT flag_set_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn exec(db: &super::Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

const COLUMNS: [&str; 5] = ["flag_set_at", "git_branch", "pr_repo", "pr_number", "pr_url"];

#[tokio::test]
async fn old_runs_get_empty_columns_and_flag_changes_are_stamped() {
    let db = db_before("0071").await;
    for c in COLUMNS {
        assert!(!has_column(&db, c).await, "{c}");
    }
    exec(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')").await;
    exec(
        &db,
        "INSERT INTO runs (id, project_id, type, created_at, flag_id) VALUES
            ('flagged', 'p1', 'session', 'c', 'todo'), ('plain', 'p1', 'session', 'c', NULL),
            ('same', 'p1', 'session', 'c', 'todo'), ('custom', 'p1', 'session', 'c', NULL)",
    )
    .await;

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    for c in COLUMNS {
        assert!(has_column(&db, c).await, "{c}");
    }
    let empty: (Option<String>, Option<String>, Option<String>, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT flag_set_at, git_branch, pr_repo, pr_number, pr_url FROM runs WHERE id = 'flagged'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(empty, (None, None, None, None, None), "no backfill");

    // A change, a NULL → flag and a flag → NULL are stamped; the same flag again is not.
    exec(&db, "UPDATE runs SET flag_id = 'done' WHERE id = 'flagged'").await;
    exec(&db, "UPDATE runs SET flag_id = 'todo' WHERE id = 'plain'").await;
    exec(&db, "UPDATE runs SET flag_id = 'todo' WHERE id = 'same'").await;
    for id in ["flagged", "plain"] {
        let at = set_at(&db, id).await.unwrap_or_else(|| panic!("{id} not stamped"));
        assert!(chrono::DateTime::parse_from_rfc3339(&at).is_ok(), "{at}");
    }
    assert_eq!(set_at(&db, "same").await, None);
    exec(&db, "UPDATE runs SET title = 'x' WHERE id = 'custom'").await;
    assert_eq!(set_at(&db, "custom").await, None, "other columns do not stamp");

    // Deleting a flag clears it from its runs (trigger 0023): that is a change too.
    exec(
        &db,
        "INSERT INTO session_flags (id, project_id, name, color, created_at, updated_at)
         VALUES ('mine', 'p1', 'Mine', 'info', 'c', 'c')",
    )
    .await;
    exec(&db, "UPDATE runs SET flag_id = 'mine' WHERE id = 'custom'").await;
    exec(&db, "UPDATE runs SET flag_set_at = NULL WHERE id = 'custom'").await;
    exec(&db, "DELETE FROM session_flags WHERE id = 'mine'").await;
    let cleared: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT flag_id, flag_set_at FROM runs WHERE id = 'custom'").fetch_one(&db).await.unwrap();
    assert_eq!(cleared.0, None);
    assert!(cleared.1.is_some(), "the deletion stamped the run");
}

/// The app's own setter (`tag_run`, behind `set_run_flag` and Undo) stamps through the trigger.
#[tokio::test]
async fn tag_run_stamps_the_change() {
    use crate::commands::session_flags::{tag_run, tests::{add_run, test_db}};
    let db = test_db().await;
    add_run(&db, "s", "p1", None).await;
    tag_run(&db, "s", Some("done")).await.unwrap();
    assert!(set_at(&db, "s").await.is_some());
}
