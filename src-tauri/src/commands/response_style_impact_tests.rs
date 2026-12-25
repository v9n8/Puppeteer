use super::*;
use crate::commands::response_styles::tests::test_db;
use crate::commands::response_styles::{resolve_run_style, style_change_seed, ResolvedStyle};

async fn add_runs(db: &Db, project: &str, style: &str, n: usize) {
    for _ in 0..n {
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at, style) VALUES (?, ?, 'session', 'claude', 'c', ?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(project)
            .bind(style)
            .execute(db)
            .await
            .unwrap();
    }
}

async fn runs_with(db: &Db, style: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE style = ?").bind(style).fetch_one(db).await.unwrap()
}

/// Global default, p1's default and 3 + 2 sessions use `concise`; one uses `code_review`.
async fn used_db() -> Db {
    let db = test_db().await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('default_style', 'concise')").execute(&db).await.unwrap();
    sqlx::query("UPDATE projects SET default_style = 'concise' WHERE id = 'p1'").execute(&db).await.unwrap();
    add_runs(&db, "p1", "concise", 3).await;
    add_runs(&db, "p2", "concise", 2).await;
    add_runs(&db, "p1", "code_review", 1).await;
    db
}

async fn preview(db: &Db, id: &str) -> Result<ImpactPlan, String> {
    plan_delete(&mut db.acquire().await.unwrap(), id).await
}

#[tokio::test]
async fn preview_lists_setting_projects_and_runs_by_project() {
    let db = used_db().await;
    let plan = preview(&db, "concise").await.unwrap();
    assert_eq!((plan.op.as_str(), plan.target_label.as_str(), plan.blocked), (OP, "Concise", false));
    assert!(plan.restore_note, "a restore from the Trash does not undo the items");
    let rows: Vec<_> = plan
        .items
        .iter()
        .map(|i| (i.kind, i.id.as_str(), i.label.as_str(), i.project_id.as_deref(), i.params.get("count").map(String::as_str)))
        .collect();
    assert_eq!(rows, [
        (ImpactKind::Setting, "default_style", "default_style", None, None),
        (ImpactKind::Project, "p1", "a", Some("p1"), None),
        (ImpactKind::Run, "runs:p1", "a", Some("p1"), Some("3")),
        (ImpactKind::Run, "runs:p2", "b", Some("p2"), Some("2")),
    ]);
    assert!(plan.items.iter().all(|i| i.action == ImpactAction::Clear && i.detail_key.is_some()));
    assert_eq!(plan.items[2].detail_key.as_deref(), Some("impact.detail.style_runs_cleared"));
}

#[tokio::test]
async fn preview_of_an_unused_style_is_empty() {
    let db = used_db().await;
    let plan = preview(&db, "explain_junior").await.unwrap();
    assert!(plan.items.is_empty() && !plan.blocked);
    assert_eq!(preview(&db, "missing").await.unwrap_err(), "Response style not found");
}

#[tokio::test]
async fn delete_leaves_no_run_pointing_at_the_style() {
    let db = used_db().await;
    let plan = preview(&db, "concise").await.unwrap();
    let applied = apply_delete(&db, "concise", Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(applied, plan);
    assert_eq!(runs_with(&db, "concise").await, 0);
    assert_eq!(runs_with(&db, "deleted:Concise").await, 5);
    assert_eq!(runs_with(&db, "code_review").await, 1);
    let setting: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_style'").fetch_one(&db).await.unwrap();
    assert_eq!(setting, "");
    // Cleared, not pinned to "No style": the project follows the global default.
    let p1: Option<String> = sqlx::query_scalar("SELECT default_style FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
    assert_eq!(p1, None);
    // In the Trash, not gone; a second delete finds no live style.
    let trashed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM response_styles WHERE id = 'concise' AND deleted_at IS NOT NULL")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(trashed, 1);
    assert_eq!(preview(&db, "concise").await.unwrap_err(), NOT_FOUND);
}

#[tokio::test]
async fn a_stale_fingerprint_writes_nothing() {
    let db = used_db().await;
    let plan = preview(&db, "concise").await.unwrap();
    add_runs(&db, "p2", "concise", 1).await;
    let err = apply_delete(&db, "concise", Some(&plan.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(runs_with(&db, "concise").await, 6);
    assert!(preview(&db, "concise").await.is_ok());
    let setting: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_style'").fetch_one(&db).await.unwrap();
    assert_eq!(setting, "concise");
    let p1: Option<String> = sqlx::query_scalar("SELECT default_style FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
    assert_eq!(p1.as_deref(), Some("concise"));
}

#[tokio::test]
async fn no_fingerprint_still_deletes() {
    let db = used_db().await;
    let plan = apply_delete(&db, "concise", None).await.unwrap();
    assert_eq!(plan.items.len(), 4);
    assert_eq!(runs_with(&db, "concise").await, 0);
    assert!(apply_delete(&db, DEFAULT_STYLE_KEY, None).await.is_err());
    assert!(apply_delete(&db, "missing", None).await.is_err());
}

#[tokio::test]
async fn resolve_skips_the_deleted_marker() {
    let db = test_db().await;
    let key = |r: Option<ResolvedStyle>| r.map(|s| s.key);
    assert_eq!(resolve_run_style(&db, "p1", None, Some("deleted:Concise")).await, None);
    sqlx::query("UPDATE projects SET default_style = 'code_review' WHERE id = 'p1'").execute(&db).await.unwrap();
    assert_eq!(key(resolve_run_style(&db, "p1", None, Some("deleted:Concise")).await).as_deref(), Some("code_review"));
    assert_eq!(deleted_style_name("deleted:Concise"), Some("Concise"));
    assert_eq!(deleted_style_name("concise"), None);
}

#[test]
fn seed_after_cleanup_names_the_deleted_style() {
    let gone = style_change_seed(Some("deleted:Concise"), None).unwrap();
    assert!(gone.contains("\"Concise\"") && gone.contains("was deleted") && gone.contains("normal style"), "{gone}");
    let none = ResolvedStyle { key: DEFAULT_STYLE_KEY.into(), body: None };
    assert!(style_change_seed(Some("deleted:Concise"), Some(&none)).unwrap().contains("was deleted"));
    let review = ResolvedStyle { key: "code_review".into(), body: Some("Review it.".into()) };
    let next = style_change_seed(Some("deleted:Concise"), Some(&review)).unwrap();
    assert!(next.contains("was deleted") && next.contains("<response-style>") && next.contains("Review it."), "{next}");
    // No marker, no change: still no seed.
    assert_eq!(style_change_seed(None, None), None);
}
