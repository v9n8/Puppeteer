//! A rework the conductor asks for is recorded while another connection holds the write
//! lock: it waits for that writer instead of being lost from the routing stats.

use super::*;

#[tokio::test]
async fn a_rework_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    app.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/p1', 'c')").await;
    app.exec(
        "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, model, effort, status, created_at) \
         VALUES ('c', 'p1', 'session', 'claude', 'conductor', NULL, 'opus', 'high', 'done', 'c'), \
                ('w', 'p1', 'session', 'claude', 'worker', 'c', 'sonnet', 'low', 'done', 'c')",
    )
    .await;
    spawned(&app.db, "c", "w", &serde_json::json!({"prompt": "p"}), EffortSource::Unknown).await;
    finished(&app.db, "w").await;

    // `reworked` only logs a failure, so the rows tell whether it was recorded.
    app.under_concurrent_writer(reworked(&app.db, "w")).await;
    let rows: Vec<(String, Option<String>, i64, Option<String>)> =
        sqlx::query_as("SELECT id, rework_of, reworked, status FROM routing_decisions ORDER BY rowid")
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].2, 1, "the closed row is marked");
    assert_eq!((rows[1].1.as_deref(), rows[1].2, rows[1].3.as_deref()), (Some(rows[0].0.as_str()), 0, None));
    app.close().await;
}
