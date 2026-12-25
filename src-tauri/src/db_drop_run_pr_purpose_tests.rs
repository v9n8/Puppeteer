//! Migration 0076: `runs.pr_purpose` and the `pr_inbox.guide_prompt` setting are gone from
//! a database that held them, and every run stays, an old guide as a plain PR review.

use crate::db::test_support::db_before;

async fn run_columns(db: &super::Db) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info('runs')").fetch_all(db).await.unwrap()
}

async fn setting(db: &super::Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

#[tokio::test]
async fn the_purpose_column_and_guide_prompt_go_and_every_run_stays() {
    let db = db_before("0076").await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) \
         VALUES ('r1', 'p1', 'shop', '/w/shop', 'o', 'shop', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, input_path, pr_purpose, created_at) VALUES \
         ('review', 'p1', 'r1', 'review_pr', 44, 'done', '/t/pr-44/pr.md', NULL, '2026-01-01'), \
         ('guide', 'p1', 'r1', 'review_pr', 44, 'done', '/t/pr-44/guide.md', 'guide', '2026-01-02')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('pr_inbox.guide_prompt', 'Guide me'), ('pr_inbox.rereview_prompt', 'Again')")
        .execute(&db)
        .await
        .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let columns = run_columns(&db).await;
    assert!(!columns.iter().any(|c| c == "pr_purpose"), "{columns:?}");
    let runs: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, type, input_path FROM runs ORDER BY id").fetch_all(&db).await.unwrap();
    let row = |id: &str, path: &str| (id.to_string(), "review_pr".to_string(), path.to_string());
    assert_eq!(runs, vec![row("guide", "/t/pr-44/guide.md"), row("review", "/t/pr-44/pr.md")]);
    // The PR inbox link's real query sees the old guide as a review too, newest first.
    let linked = crate::pr_inbox::link::load_review_runs(&db, vec!["r1".to_string()]).await.unwrap();
    let linked: Vec<&str> = linked.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(linked, vec!["guide", "review"]);
    assert_eq!(setting(&db, "pr_inbox.guide_prompt").await, None);
    assert_eq!(setting(&db, "pr_inbox.rereview_prompt").await.as_deref(), Some("Again"));
}

#[tokio::test]
async fn a_database_without_guides_or_the_setting_upgrades_too() {
    let db = db_before("0076").await;
    assert!(run_columns(&db).await.iter().any(|c| c == "pr_purpose"));

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert!(!run_columns(&db).await.iter().any(|c| c == "pr_purpose"));
}
