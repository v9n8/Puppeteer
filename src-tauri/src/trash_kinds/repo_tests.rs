//! Repos in the Trash: hidden from every reader, a link to its runs kept until
//! a purge, and back when its folder is added again.

use super::*;
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

/// Project `p1` ("shop") with `r1` (GitHub `acme/api`) and `r2`, and a review
/// run on `r1`.
async fn shop() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
         ('r1', 'p1', 'api', '/w/shop/api', 'acme', 'api', '2026-01-01'), \
         ('r2', 'p1', 'web', '/w/shop/web', 'acme', 'web', '2026-01-02')",
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, created_at) \
         VALUES ('rev', 'p1', 'r1', 'review_pr', 7, 'done', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn live_ids(db: &Db) -> Vec<String> {
    live_for_project(db, "p1")
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect()
}

async fn run_repo(db: &Db) -> Option<String> {
    sqlx::query_scalar("SELECT repo_id FROM runs WHERE id = 'rev'")
        .fetch_one(db)
        .await
        .unwrap()
}

async fn inbox_ids(db: &Db) -> Vec<String> {
    crate::pr_inbox::link::load_repos(db)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect()
}

async fn repo_rows(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM repos")
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_trashed_repo_is_hidden_and_comes_back() {
    let db = shop().await;
    assert!(trash(&db, "r1").await.unwrap());
    assert!(!trash(&db, "r1").await.unwrap(), "already in the Trash");
    assert!(!trash(&db, "missing").await.unwrap());
    assert_eq!(live_ids(&db).await, ["r2"], "the project screen hides it");
    assert_eq!(repo_rows(&db).await, 2, "the row stays");

    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(
        (item.kind, item.id.as_str(), item.name.as_str()),
        (TrashKind::Repo, "r1", "api")
    );
    assert_eq!(item.detail.as_deref(), Some("/w/shop/api"));
    assert_eq!(
        (item.project_id.as_deref(), item.project_name.as_deref()),
        (Some("p1"), Some("shop"))
    );
    assert_eq!(item.created_at, "2026-01-01");
    chrono::DateTime::parse_from_rfc3339(&item.deleted_at).unwrap();

    restore_item_inner(&db, TrashKind::Repo, "r1")
        .await
        .unwrap();
    assert_eq!(live_ids(&db).await, ["r1", "r2"], "both back, by name");
    assert_eq!(run_repo(&db).await.as_deref(), Some("r1"));
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_trashed_repo_leaves_the_pr_inbox_and_asset_scope_but_keeps_its_runs() {
    let db = shop().await;
    assert_eq!(inbox_ids(&db).await, ["r1", "r2"]);
    assert!(trash(&db, "r1").await.unwrap());

    assert_eq!(inbox_ids(&db).await, ["r2"], "PR inbox repos");
    let mut roots = crate::asset_scope::live_project_roots(&db).await.unwrap();
    roots.sort();
    assert_eq!(roots, ["/w/shop", "/w/shop/web"], "asset scope roots");
    assert_eq!(
        run_repo(&db).await.as_deref(),
        Some("r1"),
        "the run keeps its link while the repo is in the Trash"
    );
}

#[tokio::test]
async fn restore_needs_the_project_back() {
    let db = shop().await;
    assert!(trash(&db, "r1").await.unwrap());
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'")
        .execute(&db)
        .await
        .unwrap();
    let err = restore_item_inner(&db, TrashKind::Repo, "r1")
        .await
        .unwrap_err();
    assert!(err.starts_with("trash_project_in_trash: 'shop' "), "{err}");
    assert_eq!(err.matches('\'').count(), 2, "no quote after the name");
    assert_eq!(live_ids(&db).await, ["r2"], "still in the Trash");
    assert_eq!(
        restore_item_inner(&db, TrashKind::Repo, "r2").await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live repo of a trashed project is not in the Trash"
    );

    sqlx::query("UPDATE projects SET deleted_at = NULL WHERE id = 'p1'")
        .execute(&db)
        .await
        .unwrap();
    restore_item_inner(&db, TrashKind::Repo, "r1")
        .await
        .unwrap();
    assert_eq!(live_ids(&db).await, ["r1", "r2"]);
    assert_eq!(
        restore_item_inner(&db, TrashKind::Repo, "r1").await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
}

#[tokio::test]
async fn purge_refuses_live_and_unlinks_runs() {
    let db = shop().await;
    let app_data = std::env::temp_dir();
    assert_eq!(
        purge_item_inner(&db, &app_data, TrashKind::Repo, "r1").await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live repo is never purged"
    );
    assert_eq!(repo_rows(&db).await, 2);

    assert!(trash(&db, "r1").await.unwrap());
    let done = purge_item_inner(&db, &app_data, TrashKind::Repo, "r1")
        .await
        .unwrap();
    assert_eq!(done, PurgeOutcome::default(), "a repo has no files");
    assert_eq!(repo_rows(&db).await, 1);
    assert_eq!(
        run_repo(&db).await,
        None,
        "the foreign key clears the run's link"
    );
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn re_adding_a_trashed_path_revives_it() {
    let db = shop().await;
    assert_eq!(
        revive_at_path(&db, "p1", "/w/shop/api").await.unwrap(),
        None,
        "a live repo is not revived"
    );
    assert!(trash(&db, "r1").await.unwrap());
    assert_eq!(
        revive_at_path(&db, "p1", "/w/shop/other").await.unwrap(),
        None
    );
    assert_eq!(
        revive_at_path(&db, "p2", "/w/shop/api").await.unwrap(),
        None
    );

    assert_eq!(
        revive_at_path(&db, "p1", "/w/shop/api")
            .await
            .unwrap()
            .as_deref(),
        Some("r1")
    );
    assert_eq!(live_ids(&db).await, ["r1", "r2"]);
    assert_eq!(repo_rows(&db).await, 2, "no twin");
    assert_eq!(run_repo(&db).await.as_deref(), Some("r1"));
}

#[tokio::test]
async fn an_import_match_prefers_a_live_repo_and_revives_a_trashed_one() {
    let db = shop().await;
    assert_eq!(
        match_for_import(&db, "p1", "/w/elsewhere", "api").await,
        Ok(Some(false)),
        "matched by name"
    );
    assert_eq!(match_for_import(&db, "p1", "/w/new", "new").await, Ok(None));
    assert!(trash(&db, "r1").await.unwrap());
    assert_eq!(
        match_for_import(&db, "p1", "/w/shop/api", "x").await,
        Ok(Some(true)),
        "matched by path in the Trash"
    );
    assert_eq!(live_ids(&db).await, ["r1", "r2"]);
}

#[tokio::test]
async fn an_import_match_prefers_the_path_then_the_latest_removed() {
    let db = shop().await;
    for sql in [
        "INSERT INTO repos (id, project_id, name, path, created_at) VALUES \
         ('r3', 'p1', 'old', '/w/shop/v2', 'c'), ('r4', 'p1', 'old', '/w/shop/v2', 'c')",
        "UPDATE repos SET deleted_at = '2026-03-01' WHERE id = 'r1'",
        "UPDATE repos SET deleted_at = '2026-01-01' WHERE id = 'r3'",
        "UPDATE repos SET deleted_at = '2026-02-01' WHERE id = 'r4'",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    assert_eq!(
        match_for_import(&db, "p1", "/w/shop/v2", "api").await,
        Ok(Some(true))
    );
    assert_eq!(
        live_ids(&db).await,
        ["r4", "r2"],
        "the path match removed last, not the newer name match `api`"
    );
}
