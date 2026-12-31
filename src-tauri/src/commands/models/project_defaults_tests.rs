//! The catalog repair clears a schedule's pinned model the catalog dropped.

use super::super::catalog::repair_defaults;
use crate::commands::models::fixtures::{add_account, memory_db, scanned};
use crate::db::Db;

async fn project(db: &Db, id: &str, claude_account: Option<&str>) {
    sqlx::query("INSERT INTO projects (id, name, path, created_at, claude_account_id) VALUES (?, ?, ?, 'c', ?)")
        .bind(id)
        .bind(format!("Project {id}"))
        .bind(format!("/{id}"))
        .bind(claude_account)
        .execute(db)
        .await
        .unwrap();
}

async fn schedule(db: &Db, id: &str, project: &str, engine: &str, model: &str, account: Option<&str>, trashed: bool) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, model, account_id, timing, deleted_at, created_at, updated_at) \
         VALUES (?, ?, ?, 'p', ?, ?, ?, '{}', ?, 'c', 'c')",
    )
    .bind(id)
    .bind(project)
    .bind(format!("S-{id}"))
    .bind(engine)
    .bind(model)
    .bind(account)
    .bind(trashed.then_some("d"))
    .execute(db)
    .await
    .unwrap();
}

async fn model_of(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT model FROM schedules WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

/// A dropped model a schedule pinned follows its Project again; a listed one, one on an
/// account never scanned (its own pin or its project's) and one in the Trash stay.
#[tokio::test]
async fn a_scan_clears_schedule_models_the_catalog_dropped() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2"], Some("claude-m1")).await;
    scanned(&db, "codex", &["gpt-a"], Some("gpt-a")).await;
    add_account(&db, "claude", "a2", false).await;
    project(&db, "p1", None).await;
    project(&db, "p2", Some("a2")).await;
    schedule(&db, "s1", "p1", "claude", "claude-gone", None, false).await;
    schedule(&db, "s2", "p1", "claude", "claude-m1", Some("a1"), false).await;
    schedule(&db, "s3", "p1", "codex", " gpt-gone ", None, false).await;
    schedule(&db, "s4", "p1", "claude", "claude-gone", Some("a2"), false).await;
    schedule(&db, "s5", "p2", "claude", "claude-gone", None, false).await;
    schedule(&db, "s6", "p1", "claude", "claude-gone", None, true).await;

    let repaired = repair_defaults(&db).await.unwrap();
    let cleared: Vec<_> = repaired.schedules.iter().map(|c| (c.engine, c.id.as_str(), c.name.as_str(), c.from.as_str())).collect();
    assert_eq!(cleared, [("claude", "s1", "S-s1", "claude-gone"), ("codex", "s3", "S-s3", "gpt-gone")]);
    assert!(repaired.projects.is_empty());
    for (id, want) in [("s1", None), ("s2", Some("claude-m1")), ("s3", None), ("s4", Some("claude-gone")), ("s5", Some("claude-gone")), ("s6", Some("claude-gone"))] {
        assert_eq!(model_of(&db, id).await.as_deref(), want, "{id}");
    }
}
