//! A new policy version (a revert in Settings › Routing, a recompute, an app update) is
//! written while another connection holds the write lock: it waits for that writer
//! instead of failing with "database is locked".

use super::*;

#[tokio::test]
async fn a_new_version_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    // The app's start already seeded the table and may have added an app version.
    let (before, table) = current_table(&app.db).await.unwrap();

    let version = app.under_concurrent_writer(create_version(&app.db, "revert", &table, &[])).await.unwrap();
    assert_eq!(version, before + 1);
    let source: String = sqlx::query_scalar("SELECT source FROM routing_policies WHERE version = ?")
        .bind(version)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(source, "revert");
    app.close().await;
}
