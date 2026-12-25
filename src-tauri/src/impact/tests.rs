use super::*;
use crate::db::Db;
use sqlx::{Row, SqliteConnection};

// Shared with src/lib/__tests__/impactPlan.test.mjs: one file pins the JSON
// shape (and the fingerprint) the UI reads.
const FIXTURE: &str = include_str!("../../../src/lib/__tests__/fixtures/impact-plan.json");

fn item(id: &str) -> ImpactItem {
    ImpactItem::new(ImpactKind::Run, id, format!("Session {id}"), ImpactAction::Clear)
}

fn plan_of(items: Vec<ImpactItem>) -> ImpactPlan {
    let mut plan = ImpactPlan::new("demo", "Work");
    for item in items {
        plan.push(item);
    }
    plan.finish()
}

fn fixture_plan() -> ImpactPlan {
    let mut plan = ImpactPlan::new("delete_account", "Work").restore_note(true);
    plan.push(
        ImpactItem::new(
            ImpactKind::Project,
            "p-a",
            "Project A",
            ImpactAction::Move { from: "Work".into(), to: "Personal".into() },
        )
        .project("p-a")
        .detail("impact.detail.sample"),
    );
    plan.push(ImpactItem::new(ImpactKind::Run, "r-1", "12 sessions", ImpactAction::Clear).project("p-a").param("count", "12"));
    plan.push(ImpactItem::new(ImpactKind::Setting, "default_account", "Default account", ImpactAction::Unbind));
    plan.push(ImpactItem::new(ImpactKind::Schedule, "s-1", "Daily", ImpactAction::Pause));
    plan.push(
        ImpactItem::new(
            ImpactKind::Run,
            "r-live",
            "Live session",
            ImpactAction::Refuse { reason_key: "impact.reason.liveRun".into() },
        )
        .project("p-b"),
    );
    plan.push(
        ImpactItem::new(
            ImpactKind::McpServer,
            "m-1",
            "Docs server",
            ImpactAction::Notice { reason_key: "impact.reason.sample".into() },
        )
        .project("p-c")
        .param("b", "2")
        .param("a", "1"),
    );
    plan.finish()
}

#[test]
fn fingerprint_ignores_item_order() {
    let items = vec![item("a"), item("b").project("p"), item("c").param("k", "v")];
    let mut reversed = items.clone();
    reversed.reverse();
    assert_eq!(fingerprint(&items), fingerprint(&reversed));
    assert!(!fingerprint(&items).is_empty());
}

#[test]
fn fingerprint_changes_with_any_field() {
    let base = ImpactItem::new(ImpactKind::Run, "r", "Run", ImpactAction::Move { from: "A".into(), to: "B".into() })
        .project("p")
        .detail("d")
        .param("k", "v");
    let mut variants = Vec::new();
    let mut v = base.clone();
    v.kind = ImpactKind::Schedule;
    variants.push(v);
    let mut v = base.clone();
    v.id = "r2".into();
    variants.push(v);
    let mut v = base.clone();
    v.label = "Run 2".into();
    variants.push(v);
    variants.push(base.clone().project("q"));
    let mut v = base.clone();
    v.action = ImpactAction::Clear;
    variants.push(v);
    let mut v = base.clone();
    v.action = ImpactAction::Move { from: "A".into(), to: "C".into() };
    variants.push(v);
    variants.push(base.clone().detail("e"));
    variants.push(base.clone().param("k", "w"));
    let original = fingerprint(std::slice::from_ref(&base));
    for (i, variant) in variants.iter().enumerate() {
        assert_ne!(fingerprint(std::slice::from_ref(variant)), original, "variant {i} kept the fingerprint");
    }
}

#[test]
fn fingerprint_of_empty_is_stable() {
    assert_eq!(ImpactPlan::new("a", "b").fingerprint, fingerprint(&[]));
    assert_eq!(plan_of(vec![]).fingerprint, fingerprint(&[]));
    assert_ne!(fingerprint(&[]), fingerprint(&[item("a")]));
}

#[test]
fn check_fingerprint_none_is_ok() {
    assert_eq!(check_fingerprint(&plan_of(vec![item("a")]), None), Ok(()));
}

#[test]
fn check_fingerprint_match_is_ok() {
    let plan = plan_of(vec![item("a")]);
    assert_eq!(check_fingerprint(&plan, Some(&fingerprint(&[item("a")]))), Ok(()));
}

#[test]
fn check_fingerprint_mismatch_is_impact_changed() {
    let plan = plan_of(vec![item("a")]);
    let err = check_fingerprint(&plan, Some("stale")).unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
}

#[test]
fn finish_blocks_on_refuse() {
    let refuse = ImpactItem::new(ImpactKind::Run, "r", "Live", ImpactAction::Refuse { reason_key: "k".into() });
    assert!(plan_of(vec![item("a"), refuse]).blocked);
}

#[test]
fn finish_without_refuse_is_not_blocked() {
    let notice = ImpactItem::new(ImpactKind::Project, "p", "P", ImpactAction::Notice { reason_key: "k".into() });
    assert!(!plan_of(vec![item("a"), notice]).blocked);
}

#[test]
fn ensure_applicable_refuses_blocked_plan() {
    let refuse = ImpactItem::new(ImpactKind::Run, "r", "Live", ImpactAction::Refuse { reason_key: "impact.reason.liveRun".into() });
    let plan = plan_of(vec![item("a"), refuse]);
    let err = ensure_applicable(&plan, None).unwrap_err();
    assert!(err.starts_with("impact_blocked:"), "{err}");
    assert!(err.contains("impact.reason.liveRun"), "{err}");
    let err = ensure_applicable(&plan, Some("stale")).unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(ensure_applicable(&plan_of(vec![item("a")]), None), Ok(()));
}

#[test]
fn fixture_matches_serialised_plan() {
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(serde_json::to_value(fixture_plan()).unwrap(), fixture);
}

#[test]
fn fixture_round_trips() {
    let parsed: ImpactPlan = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(parsed, fixture_plan());
}

#[test]
fn should_emit_only_off_desktop() {
    assert!(!should_emit(Origin::Desktop));
    for origin in [Origin::Remote, Origin::Mcp, Origin::Import, Origin::Sync] {
        assert!(should_emit(origin), "{origin:?}");
    }
}

#[test]
fn applied_payload_shape() {
    let plan = fixture_plan();
    let payload = applied_payload(&plan);
    let keys: Vec<&str> = payload.as_object().expect("an object").keys().map(String::as_str).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["count", "items", "op", "target_label"]);
    assert_eq!(payload["count"], plan.items.len());
    assert_eq!(payload["items"].as_array().map(Vec::len), Some(plan.items.len()));
    assert_eq!(payload["op"], "delete_account");
}

// A sample operation in the shape every wired operation follows: read-only
// plan, then re-plan + check + write inside one transaction.

async fn sample_db(rows: &[(&str, &str)]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::query("CREATE TABLE refs (id TEXT PRIMARY KEY, label TEXT NOT NULL, target TEXT)").execute(&db).await.unwrap();
    for (id, target) in rows {
        insert_ref(&db, id, target).await;
    }
    db
}

async fn insert_ref(db: &Db, id: &str, target: &str) {
    sqlx::query("INSERT INTO refs (id, label, target) VALUES (?, ?, ?)")
        .bind(id)
        .bind(format!("Ref {id}"))
        .bind(target)
        .execute(db)
        .await
        .unwrap();
}

async fn plan_detach(conn: &mut SqliteConnection, target: &str) -> Result<ImpactPlan, String> {
    let rows = sqlx::query("SELECT id, label FROM refs WHERE target = ? ORDER BY id")
        .bind(target)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    let mut plan = ImpactPlan::new("detach", target);
    for row in rows {
        plan.push(ImpactItem::new(ImpactKind::Setting, row.get::<String, _>("id"), row.get::<String, _>("label"), ImpactAction::Clear));
    }
    Ok(plan.finish())
}

async fn detach(db: &Db, target: &str, expected: Option<&str>) -> Result<ImpactPlan, String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let plan = plan_detach(&mut tx, target).await?;
    ensure_applicable(&plan, expected)?;
    sqlx::query("UPDATE refs SET target = NULL WHERE target = ?")
        .bind(target)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(plan)
}

async fn attached(db: &Db, target: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM refs WHERE target = ?").bind(target).fetch_one(db).await.unwrap()
}

async fn preview(db: &Db, target: &str) -> ImpactPlan {
    let mut conn = db.acquire().await.unwrap();
    plan_detach(&mut conn, target).await.unwrap()
}

#[tokio::test]
async fn sample_op_stale_fingerprint_writes_nothing() {
    let db = sample_db(&[("a", "t"), ("b", "t")]).await;
    let shown = preview(&db, "t").await;
    insert_ref(&db, "c", "t").await;
    let err = detach(&db, "t", Some(&shown.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(attached(&db, "t").await, 3);
}

#[tokio::test]
async fn sample_op_fresh_fingerprint_applies() {
    let db = sample_db(&[("a", "t"), ("b", "t"), ("x", "other")]).await;
    let shown = preview(&db, "t").await;
    let applied = detach(&db, "t", Some(&shown.fingerprint)).await.unwrap();
    assert_eq!(applied.items.len(), 2);
    assert_eq!(attached(&db, "t").await, 0);
    assert_eq!(attached(&db, "other").await, 1);
}

#[tokio::test]
async fn sample_op_none_fingerprint_applies() {
    let db = sample_db(&[("a", "t")]).await;
    detach(&db, "t", None).await.unwrap();
    assert_eq!(attached(&db, "t").await, 0);
}
