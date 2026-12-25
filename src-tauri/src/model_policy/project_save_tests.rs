//! Saving a project's own list: a default the list turns off moves (it used to be
//! refused), the dialog names it first, and a stale plan writes nothing.

use super::*;
use crate::commands::models::fixtures::{memory_db, set};
use crate::impact::ImpactKind;

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn column(db: &Db, id: &str, column: &str) -> Option<String> {
    sqlx::query_scalar(&format!("SELECT {column} FROM projects WHERE id = ?")).bind(id).fetch_one(db).await.unwrap()
}

/// P pins Opus and gpt-5.4; F follows Settings (Opus); the global list is unset (all on).
async fn db() -> Db {
    let db = memory_db().await;
    set(&db, "claude_model", "claude-sonnet-4-6").await;
    exec(
        &db,
        "INSERT INTO projects (id, name, path, created_at, default_model_claude, default_model_codex) VALUES \
         ('p', 'P', '/p', 'c', 'claude-opus-4-8', 'gpt-5.4'), ('f', 'F', '/f', 'c', NULL, NULL)",
    )
    .await;
    db
}

fn list(raw: &str) -> Option<EnabledModels> {
    Some(EnabledModels::parse(Some(raw)))
}

fn item<'a>(plan: &'a ImpactPlan, id: &str) -> &'a ImpactItem {
    plan.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no item {id}: {:?}", plan.items))
}

fn moved(from: &str, to: &str) -> ImpactAction {
    ImpactAction::Move { from: from.into(), to: to.into() }
}

#[tokio::test]
async fn narrowing_the_list_moves_the_project_default() {
    let db = db().await;
    let value = list(r#"{"claude":["claude-haiku-4-5","claude-sonnet-4-6"],"codex":["gpt-5.5"]}"#);
    let plan = preview(&db, "p", value.clone()).await.unwrap();
    assert_eq!((plan.op.as_str(), plan.target_label.as_str()), (OP, "P"));
    let claude = item(&plan, "p:claude");
    assert_eq!((claude.kind, claude.project_id.as_deref()), (ImpactKind::Project, Some("p")));
    assert_eq!(claude.action, moved("claude-opus-4-8", "claude-haiku-4-5"));
    assert_eq!(claude.detail_key.as_deref(), Some("impactModel.move.project_claude"));
    assert_eq!(item(&plan, "p:codex").action, moved("gpt-5.4", "gpt-5.5"));
    assert_eq!(plan.items.len(), 2, "{:?}", plan.items);

    // `session_defaults::validate` refuses this pair; the list save moves it instead.
    assert_eq!(save(&db, "p", value.clone(), Some(&plan.fingerprint)).await.unwrap(), plan);
    assert_eq!(column(&db, "p", "default_model_claude").await.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(column(&db, "p", "default_model_codex").await.as_deref(), Some("gpt-5.5"));
    assert_eq!(column(&db, "p", "enabled_models").await, value.map(|v| v.to_json()));

    // Onto the global default model: the project follows it (NULL).
    exec(&db, "UPDATE projects SET default_model_claude = 'claude-opus-4-8' WHERE id = 'p'").await;
    let onto = list(r#"{"claude":["claude-sonnet-4-6"],"codex":null}"#);
    let plan = preview(&db, "p", onto.clone()).await.unwrap();
    assert_eq!(item(&plan, "p:claude").action, moved("claude-opus-4-8", "claude-sonnet-4-6"));
    save(&db, "p", onto, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(column(&db, "p", "default_model_claude").await, None);

    // Nothing left on: cleared, the project follows Settings.
    exec(&db, "UPDATE projects SET default_model_claude = 'claude-opus-4-8' WHERE id = 'p'").await;
    let none = list(r#"{"claude":[],"codex":null}"#);
    let plan = preview(&db, "p", none.clone()).await.unwrap();
    let cleared = item(&plan, "p:claude");
    assert_eq!((&cleared.action, cleared.detail_key.as_deref()), (&ImpactAction::Clear, Some("impactModel.clear.project_claude")));
    assert_eq!(cleared.params["from"], "claude-opus-4-8");
    save(&db, "p", none, None).await.unwrap();
    assert_eq!(column(&db, "p", "default_model_claude").await, None);

    // Back to following Settings › Model: nothing moves.
    let plan = preview(&db, "p", None).await.unwrap();
    assert!(plan.items.is_empty(), "{:?}", plan.items);
    save(&db, "p", None, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(column(&db, "p", "enabled_models").await, None);
}

#[tokio::test]
async fn stale_fingerprint_and_unknown_project() {
    let db = db().await;
    let value = list(r#"{"claude":["claude-sonnet-4-6"],"codex":null}"#);
    let plan = preview(&db, "p", value.clone()).await.unwrap();
    exec(&db, "UPDATE projects SET default_model_claude = 'claude-haiku-4-5' WHERE id = 'p'").await;
    let err = save(&db, "p", value.clone(), Some(&plan.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(column(&db, "p", "enabled_models").await, None);
    assert_eq!(column(&db, "p", "default_model_claude").await.as_deref(), Some("claude-haiku-4-5"));

    assert_eq!(preview(&db, "nope", value.clone()).await.unwrap_err(), "Project not found");
    assert_eq!(save(&db, "nope", value.clone(), None).await.unwrap_err(), "Project not found");
    exec(&db, "UPDATE projects SET deleted_at = 'c' WHERE id = 'f'").await;
    assert_eq!(save(&db, "f", value, None).await.unwrap_err(), "Project not found");
    assert_eq!(column(&db, "f", "enabled_models").await, None);

    let err = save(&db, "p", list(r#"{"claude":["gpt-5.5"],"codex":null}"#), None).await.unwrap_err();
    assert!(err.contains("not a claude model"), "{err}");
}

#[tokio::test]
async fn follower_and_session_notices() {
    let db = db().await;
    set(&db, "claude_model", "claude-opus-4-8").await;
    for (id, model) in [("s1", "claude-opus-4-8"), ("s2", "claude-opus-4-8"), ("s3", "claude-sonnet-4-6")] {
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at, engine, model) VALUES (?, 'f', 'session', 'c', 'claude', ?)")
            .bind(id)
            .bind(model)
            .execute(&db)
            .await
            .unwrap();
    }
    let plan = preview(&db, "f", list(r#"{"claude":["claude-sonnet-4-6"],"codex":null}"#)).await.unwrap();
    let follows = item(&plan, "f:follows_claude");
    assert_eq!((follows.kind, follows.project_id.as_deref()), (ImpactKind::Project, Some("f")));
    assert!(matches!(&follows.action, ImpactAction::Notice { reason_key } if reason_key == "impactModel.followedOffReason"));
    assert_eq!((follows.detail_key.as_deref(), follows.params["model"].as_str()), (Some("impactModel.followedOff"), "claude-opus-4-8"));
    let sessions = item(&plan, "sessions:f");
    assert_eq!((sessions.kind, sessions.params["n"].as_str(), sessions.params["models"].as_str()), (ImpactKind::Run, "2", "claude-opus-4-8"));
    // No Codex default to follow, nothing moved.
    assert_eq!(plan.items.len(), 2, "{:?}", plan.items);
    // A list that keeps the global model and the sessions' models on has nothing to say.
    let keeps = preview(&db, "f", list(r#"{"claude":["claude-opus-4-8","claude-sonnet-4-6"],"codex":null}"#)).await.unwrap();
    assert!(keeps.items.is_empty(), "{:?}", keeps.items);
}
