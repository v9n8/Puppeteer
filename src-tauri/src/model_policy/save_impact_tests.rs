//! The impact plan of saving the list: it names exactly what the save writes,
//! and a save whose plan changed since the preview writes nothing.

use super::*;
use crate::commands::models::fixtures::{memory_db, set};
use crate::model_policy::save::save_planned;
use crate::model_policy::AliasMap;
use crate::runs::routing::policy;

/// Turns Haiku and every Codex model but gpt-5.5 off.
const LIST: &str = r#"{"claude":["claude-sonnet-4-6","claude-opus-4-8"],"codex":["gpt-5.5"]}"#;

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

async fn project_model(db: &Db, id: &str, engine: &str) -> Option<String> {
    let sql = format!("SELECT default_model_{engine} FROM projects WHERE id = ?");
    sqlx::query_scalar(&sql).bind(id).fetch_one(db).await.unwrap()
}

async fn project(db: &Db, id: &str, column: &str, model: &str) {
    let sql = format!("INSERT INTO projects (id, name, path, created_at, {column}) VALUES (?, ?, ?, 'c', ?)");
    sqlx::query(&sql).bind(id).bind(id.to_uppercase()).bind(format!("/{id}")).bind(model).execute(db).await.unwrap();
}

/// A session of `project` on `model`; `extra` sets more columns (`role = 'worker'`…).
async fn run(db: &Db, id: &str, project: &str, engine: &str, model: &str, extra: Option<&str>) {
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, engine, model) VALUES (?, ?, 'session', 'c', ?, ?)")
        .bind(id)
        .bind(project)
        .bind(engine)
        .bind(model)
        .execute(db)
        .await
        .unwrap();
    if let Some(extra) = extra {
        exec(db, &format!("UPDATE runs SET {extra} WHERE id = '{id}'")).await;
    }
}

/// Defaults on Haiku and gpt-5.4, a routing table, and sessions of P on Haiku.
async fn db() -> Db {
    let db = memory_db().await;
    policy::ensure_seeded(&db).await.unwrap();
    set(&db, "claude_model", "claude-haiku-4-5").await;
    set(&db, "translate_codex_model", "gpt-5.4").await;
    project(&db, "p", "default_model_claude", "claude-haiku-4-5").await;
    project(&db, "q", "default_model_codex", "gpt-5.4").await;
    run(&db, "r1", "p", "claude", "claude-haiku-4-5", None).await;
    run(&db, "r2", "p", "claude", " claude-haiku-4-5 ", None).await;
    run(&db, "w1", "p", "claude", "claude-haiku-4-5", Some("role = 'worker'")).await;
    run(&db, "d1", "p", "claude", "claude-haiku-4-5", Some("deleted_at = 'c'")).await;
    run(&db, "s1", "p", "claude", "claude-sonnet-4-6", None).await;
    db
}

async fn preview(db: &Db, list: &str) -> ImpactPlan {
    save_planned(db, list, true, None).await.unwrap().1
}

fn item<'a>(plan: &'a ImpactPlan, id: &str) -> &'a ImpactItem {
    plan.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no item {id}: {:?}", plan.items))
}

fn moved(from: &str, to: &str) -> ImpactAction {
    ImpactAction::Move { from: from.into(), to: to.into() }
}

#[tokio::test]
async fn preview_matches_what_the_save_writes() {
    let db = db().await;
    let plan = preview(&db, LIST).await;
    assert_eq!((plan.op.as_str(), plan.blocked), (OP, false));
    assert!(plan.target_label.contains("claude-haiku-4-5"), "{}", plan.target_label);

    let claude = item(&plan, "claude_model");
    assert_eq!((claude.kind, claude.project_id.as_deref()), (ImpactKind::Setting, None));
    assert_eq!(claude.action, moved("claude-haiku-4-5", "claude-sonnet-4-6"));
    assert_eq!(claude.detail_key.as_deref(), Some("impactModel.move.claude_model"));
    let p = item(&plan, "p:claude");
    assert_eq!((p.kind, p.project_id.as_deref(), p.label.as_str()), (ImpactKind::Project, Some("p"), "P"));
    assert_eq!(p.detail_key.as_deref(), Some("impactModel.move.project_claude"));
    assert_eq!(item(&plan, "q:codex").action, moved("gpt-5.4", "gpt-5.5"));
    assert_eq!(item(&plan, "translate_codex_model").action, moved("gpt-5.4", "gpt-5.5"));
    let routing = item(&plan, "routing_table");
    assert!(matches!(&routing.action, ImpactAction::Notice { reason_key } if reason_key == "impactModel.routingReason"));
    // The worker (moved at start, CG-07), the trashed run and the run on Sonnet are not counted.
    let sessions = item(&plan, "sessions:p");
    assert_eq!((sessions.kind, sessions.project_id.as_deref()), (ImpactKind::Run, Some("p")));
    assert_eq!((sessions.params["n"].as_str(), sessions.params["models"].as_str()), ("2", "claude-haiku-4-5"));
    assert_eq!(plan.items.len(), 6, "{:?}", plan.items);

    let (moves, applied) = save_planned(&db, LIST, false, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(applied, plan);
    assert_eq!(routing.params["n"], moves.routing.len().to_string());
    assert!(!moves.routing.is_empty());
    for i in &plan.items {
        let ImpactAction::Move { to, .. } = &i.action else { continue };
        match i.kind {
            ImpactKind::Setting => assert_eq!(setting(&db, &i.id).await.as_deref(), Some(to.as_str()), "{}", i.id),
            _ => {
                let (id, engine) = i.id.split_once(':').unwrap();
                // NULL = follows the global default it landed on.
                let global = setting(&db, &format!("{engine}_model")).await.unwrap_or_default();
                assert_eq!(project_model(&db, id, engine).await.unwrap_or(global), *to, "{}", i.id);
            }
        }
    }
}

#[tokio::test]
async fn both_engines_and_clear_items() {
    let db = memory_db().await;
    set(&db, "codex_model", "gpt-5.4").await;
    set(&db, "claude_fallback_model", "claude-opus-4-8").await;
    project(&db, "c", "default_model_codex", "gpt-5.4").await;
    run(&db, "x1", "c", "codex", "gpt-5.4", None).await;
    let list = r#"{"claude":["claude-sonnet-4-6"],"codex":[]}"#;
    let plan = preview(&db, list).await;

    let codex = item(&plan, "codex_model");
    assert_eq!(codex.action, ImpactAction::Clear);
    assert_eq!(codex.detail_key.as_deref(), Some("impactModel.clear.codex_model"));
    assert_eq!(codex.params["from"], "gpt-5.4");
    assert_eq!(item(&plan, "claude_fallback_model").action, moved("claude-opus-4-8", "sonnet"));
    let c = item(&plan, "c:codex");
    assert_eq!((&c.action, c.detail_key.as_deref()), (&ImpactAction::Clear, Some("impactModel.clear.project_codex")));
    let sessions = item(&plan, "sessions:c");
    assert_eq!((sessions.params["n"].as_str(), sessions.params["models"].as_str()), ("1", "gpt-5.4"));

    save_planned(&db, list, false, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(setting(&db, "codex_model").await.as_deref(), Some(""));
    assert_eq!(setting(&db, "claude_fallback_model").await.as_deref(), Some("sonnet"));
    assert_eq!(project_model(&db, "c", "codex").await, None);
}

#[tokio::test]
async fn sessions_already_off_or_workers_are_not_counted() {
    let db = memory_db().await;
    set(&db, SETTING, r#"{"claude":["claude-sonnet-4-6","claude-opus-4-8"],"codex":null}"#).await;
    project(&db, "p", "default_model_claude", "claude-sonnet-4-6").await;
    project(&db, "r", "default_model_claude", "claude-sonnet-4-6").await;
    exec(&db, r#"UPDATE projects SET enabled_models = '{"claude":["claude-sonnet-4-6"],"codex":null}' WHERE id = 'r'"#).await;
    // Off before this save: not caused by it.
    run(&db, "h", "p", "claude", "claude-haiku-4-5", None).await;
    run(&db, "w", "p", "claude", "claude-opus-4-8", Some("role = 'worker'")).await;
    run(&db, "a", "p", "claude", "claude-opus-4-8", Some("archived_at = 'c'")).await;
    run(&db, "o", "p", "claude", "claude-opus-4-8", None).await;
    // R's own list already turns Opus off.
    run(&db, "ro", "r", "claude", "claude-opus-4-8", None).await;
    let plan = preview(&db, r#"{"claude":["claude-sonnet-4-6"],"codex":null}"#).await;
    let sessions: Vec<&ImpactItem> = plan.items.iter().filter(|i| i.kind == ImpactKind::Run).collect();
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0].id, "sessions:p");
    assert_eq!((sessions[0].params["n"].as_str(), sessions[0].params["models"].as_str()), ("1", "claude-opus-4-8"));
    assert_eq!(plan.target_label, "claude-opus-4-8");
}

#[test]
fn turned_off_names_the_models_turned_off() {
    let catalog = |ids: &[&str]| Catalog { ids: ids.iter().map(|s| s.to_string()).collect(), reported_default: None };
    let catalogs = [
        catalog(&["claude-opus-4-8", "claude-sonnet-4-6", "claude-haiku-4-5"]),
        catalog(&["gpt-5.5", "gpt-5.4"]),
    ];
    let new = EnabledModels::parse(Some(r#"{"claude":["claude-sonnet-4-6"],"codex":["gpt-5.5"]}"#));
    // No list before: every model the catalog lists was on.
    assert_eq!(turned_off(&EnabledModels::default(), &new, &catalogs), "claude-haiku-4-5, claude-opus-4-8, gpt-5.4");
    // A list before: only its models were on.
    let old = EnabledModels::parse(Some(r#"{"claude":["claude-sonnet-4-6","claude-opus-4-8"],"codex":["gpt-5.5"]}"#));
    assert_eq!(turned_off(&old, &new, &catalogs), "claude-opus-4-8");
    // An alias the catalog lists is named by the id it runs.
    let aliases: AliasMap = [("opus".to_string(), "claude-opus-4-8".to_string())].into_iter().collect();
    let new = new.with_claude_aliases(aliases.clone());
    let old = EnabledModels::default().with_claude_aliases(aliases);
    assert_eq!(turned_off(&old, &new, &[catalog(&["opus", "claude-opus-4-8"]), catalog(&[])]), "claude-opus-4-8");
    assert_eq!(turned_off(&new, &new, &catalogs), "");
}

#[tokio::test]
async fn a_stale_fingerprint_writes_nothing() {
    let db = db().await;
    let plan = preview(&db, LIST).await;
    // Another default lands on Haiku after the preview.
    project(&db, "z", "default_model_claude", "claude-haiku-4-5").await;
    let err = save_planned(&db, LIST, false, Some(&plan.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(setting(&db, SETTING).await, None);
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(project_model(&db, "z", "claude").await.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(project_model(&db, "p", "claude").await.as_deref(), Some("claude-haiku-4-5"));
    let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routing_policies").fetch_one(&db).await.unwrap();
    assert_eq!(versions, 1);
    // The fresh preview names the new project too, and saves.
    let fresh = preview(&db, LIST).await;
    assert_ne!(fresh.fingerprint, plan.fingerprint);
    save_planned(&db, LIST, false, Some(&fresh.fingerprint)).await.unwrap();
    assert_eq!(project_model(&db, "z", "claude").await, None);
}

#[tokio::test]
async fn no_fingerprint_still_saves() {
    let db = db().await;
    let (moves, plan) = save_planned(&db, LIST, false, None).await.unwrap();
    assert!(!moves.defaults.is_empty() && !plan.items.is_empty());
    assert_eq!(setting(&db, SETTING).await, Some(EnabledModels::parse(Some(LIST)).to_json()));
}

async fn schedule(db: &Db, id: &str, project: &str, engine: &str, model: &str, trashed: bool) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, model, timing, deleted_at, created_at, updated_at) \
         VALUES (?, ?, ?, 'p', ?, ?, '{}', ?, 'c', 'c')",
    )
    .bind(id)
    .bind(project)
    .bind(format!("S-{id}"))
    .bind(engine)
    .bind(model)
    .bind(trashed.then_some("d"))
    .execute(db)
    .await
    .unwrap();
}

async fn schedule_model(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT model FROM schedules WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

/// A schedule pinned to a model the list turns off follows its Project again: named in
/// the preview, cleared by the same save; one still on, or in the Trash, is left alone.
#[tokio::test]
async fn a_schedule_pinned_to_a_model_turned_off_follows_its_project() {
    let db = db().await;
    schedule(&db, "s1", "p", "claude", "claude-haiku-4-5", false).await;
    schedule(&db, "s2", "p", "claude", "claude-sonnet-4-6", false).await;
    schedule(&db, "s3", "q", "codex", " gpt-5.4 ", false).await;
    schedule(&db, "s4", "p", "claude", "claude-haiku-4-5", true).await;
    let plan = preview(&db, LIST).await;
    let s1 = item(&plan, "s1");
    assert_eq!((s1.kind, &s1.action, s1.project_id.as_deref(), s1.label.as_str()), (ImpactKind::Schedule, &ImpactAction::Clear, Some("p"), "S-s1"));
    assert_eq!((s1.detail_key.as_deref(), s1.params["from"].as_str()), (Some("impactModel.clear.schedule"), "claude-haiku-4-5"));
    assert_eq!(item(&plan, "s3").params["from"], "gpt-5.4");
    let named: Vec<&str> = plan.items.iter().filter(|i| i.kind == ImpactKind::Schedule).map(|i| i.id.as_str()).collect();
    assert_eq!(named, ["s1", "s3"]);

    // Pinned after the preview: the save refuses and writes nothing.
    schedule(&db, "s5", "p", "claude", "claude-haiku-4-5", false).await;
    let err = save_planned(&db, LIST, false, Some(&plan.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(schedule_model(&db, "s1").await.as_deref(), Some("claude-haiku-4-5"));

    let fresh = preview(&db, LIST).await;
    save_planned(&db, LIST, false, Some(&fresh.fingerprint)).await.unwrap();
    for (id, want) in [("s1", None), ("s2", Some("claude-sonnet-4-6")), ("s3", None), ("s4", Some("claude-haiku-4-5")), ("s5", None)] {
        assert_eq!(schedule_model(&db, id).await.as_deref(), want, "{id}");
    }
}
