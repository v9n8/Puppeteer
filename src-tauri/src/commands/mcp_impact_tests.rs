use super::*;
use crate::trash_kinds::mcp_server;

/// `jira` is on in projects Alpha and Beta; sessions r1, r2 (Alpha) and r3 (Gamma)
/// switched it themselves; `slack` is a claude.ai connector; `idle` is used nowhere.
async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('pa', 'Alpha', '/a', 'c'), ('pb', 'Beta', '/b', 'c'), ('pg', 'Gamma', '/g', 'c')",
        "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'pa', 'session', 'c'), ('r2', 'pa', 'session', 'c'), ('r3', 'pg', 'session', 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('jira', 'jira', 'stdio', 'jira-mcp', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('idle', 'idle', 'stdio', 'idle-mcp', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, enabled, created_at) VALUES ('slack', 'claude_ai_Slack', 'claudeai', 1, 'c')",
        "INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('pa', 'jira', 'c'), ('pb', 'jira', 'c')",
        "INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES \
            ('r1', 'server:jira', 0, 'c'), ('r2', 'server:jira', 1, 'c'), ('r3', 'server:jira', 1, 'c'), ('r3', 'server:idle', 0, 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn delete_plan(db: &Db, id: &str) -> Result<ImpactPlan, String> {
    plan_delete(&mut db.acquire().await.unwrap(), id).await
}

async fn disable_plan(db: &Db, id: &str) -> Result<ImpactPlan, String> {
    plan_disable(&mut db.acquire().await.unwrap(), id).await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

const LINKS: &str = "SELECT COUNT(*) FROM project_mcp_servers WHERE server_id = 'jira'";
const OVERRIDES: &str = "SELECT COUNT(*) FROM run_mcp_overrides WHERE server_key = 'server:jira'";
const TRASHED: &str = "SELECT COUNT(*) FROM mcp_servers WHERE id = 'jira' AND deleted_at IS NOT NULL";
const ENABLED: &str = "SELECT enabled FROM mcp_servers WHERE id = 'jira'";

/// (id, label, project, action, detail, count param) of each item, for one assert.
fn rows(plan: &ImpactPlan) -> Vec<(String, String, Option<String>, ImpactAction, Option<String>, Option<String>)> {
    plan.items
        .iter()
        .map(|i| (i.id.clone(), i.label.clone(), i.project_id.clone(), i.action.clone(), i.detail_key.clone(), i.params.get("count").cloned()))
        .collect()
}

fn s(v: &str) -> String {
    v.to_string()
}

#[tokio::test]
async fn delete_preview_lists_linked_projects_and_overrides_by_project() {
    let db = test_db().await;
    let plan = delete_plan(&db, "jira").await.unwrap();
    assert_eq!((plan.op.as_str(), plan.target_label.as_str()), (OP_DELETE, "jira"));
    assert!(plan.restore_note, "it goes to the Trash; a restore does not re-link");
    assert!(!plan.blocked);
    let unbind = Some(s("mcp.impact.unbind"));
    let clear = Some(s("mcp.impact.clearOverrides"));
    assert_eq!(
        rows(&plan),
        vec![
            (s("pa"), s("Alpha"), Some(s("pa")), ImpactAction::Unbind, unbind.clone(), None),
            (s("pb"), s("Beta"), Some(s("pb")), ImpactAction::Unbind, unbind, None),
            (s("pa:overrides"), s("Alpha"), Some(s("pa")), ImpactAction::Clear, clear.clone(), Some(s("2"))),
            (s("pg:overrides"), s("Gamma"), Some(s("pg")), ImpactAction::Clear, clear, Some(s("1"))),
        ]
    );
    assert!(delete_plan(&db, "nope").await.unwrap_err().starts_with("MCP server not found"));
    // Nothing uses it: the UI keeps its old flow.
    assert!(delete_plan(&db, "idle").await.unwrap().items.len() == 1, "only r3's own switch");
}

#[tokio::test]
async fn disable_preview_lists_the_same_rows_as_notices() {
    let db = test_db().await;
    let plan = disable_plan(&db, "jira").await.unwrap();
    assert_eq!(plan.op, OP_DISABLE);
    assert!(!plan.restore_note);
    let off = ImpactAction::Notice { reason_key: s("mcp.impact.offInProject") };
    let idle = ImpactAction::Notice { reason_key: s("mcp.impact.overridesIdle") };
    assert_eq!(
        rows(&plan),
        vec![
            (s("pa"), s("Alpha"), Some(s("pa")), off.clone(), None, None),
            (s("pb"), s("Beta"), Some(s("pb")), off, None, None),
            (s("pa:overrides"), s("Alpha"), Some(s("pa")), idle.clone(), None, Some(s("2"))),
            (s("pg:overrides"), s("Gamma"), Some(s("pg")), idle, None, Some(s("1"))),
        ]
    );
}

#[tokio::test]
async fn a_stale_fingerprint_writes_nothing() {
    let db = test_db().await;
    let delete_fp = delete_plan(&db, "jira").await.unwrap().fingerprint;
    let disable_fp = disable_plan(&db, "jira").await.unwrap().fingerprint;
    // Another window links one more project after the preview.
    sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('pg', 'jira', 'c')")
        .execute(&db)
        .await
        .unwrap();
    let err = apply_delete(&db, "jira", Some(&delete_fp)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    let err = apply_disable(&db, "jira", Some(&disable_fp)).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!((count(&db, LINKS).await, count(&db, OVERRIDES).await), (3, 3));
    assert_eq!((count(&db, TRASHED).await, count(&db, ENABLED).await), (0, 1));
}

#[tokio::test]
async fn delete_with_the_right_fingerprint_unbinds_and_clears_overrides() {
    let db = test_db().await;
    let preview = delete_plan(&db, "jira").await.unwrap();
    let (applied, moved) = apply_delete(&db, "jira", Some(&preview.fingerprint)).await.unwrap();
    assert!(moved);
    assert_eq!(applied, preview);
    assert_eq!((count(&db, LINKS).await, count(&db, OVERRIDES).await, count(&db, TRASHED).await), (0, 0, 1));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM run_mcp_overrides WHERE server_key = 'server:idle'").await, 1, "other servers untouched");
    // In the Trash it is planned no more, and a restore brings the server back without its links.
    assert!(delete_plan(&db, "jira").await.is_err());
    mcp_server::restore(&db, "jira").await.unwrap();
    assert_eq!((count(&db, LINKS).await, count(&db, OVERRIDES).await, count(&db, TRASHED).await), (0, 0, 0));
}

#[tokio::test]
async fn disable_keeps_project_links_and_overrides() {
    let db = test_db().await;
    let preview = disable_plan(&db, "jira").await.unwrap();
    let applied = apply_disable(&db, "jira", Some(&preview.fingerprint)).await.unwrap();
    assert_eq!(applied, preview);
    assert_eq!((count(&db, ENABLED).await, count(&db, LINKS).await, count(&db, OVERRIDES).await), (0, 2, 3));
}

#[tokio::test]
async fn disable_refuses_a_connector_row() {
    let db = test_db().await;
    assert!(disable_plan(&db, "slack").await.is_err());
    assert!(apply_disable(&db, "slack", None).await.is_err());
    assert_eq!(count(&db, "SELECT enabled FROM mcp_servers WHERE id = 'slack'").await, 1);
}

#[tokio::test]
async fn no_fingerprint_still_applies() {
    let db = test_db().await;
    apply_disable(&db, "jira", None).await.unwrap();
    assert_eq!(count(&db, ENABLED).await, 0);
    let (_, moved) = apply_delete(&db, "jira", None).await.unwrap();
    assert!(moved);
    assert_eq!((count(&db, LINKS).await, count(&db, TRASHED).await), (0, 1));
}

/// Another writer commits between the plan's reads and the unbinds: the delete waits for it
/// (BEGIN IMMEDIATE) instead of failing with "database is locked".
#[tokio::test]
async fn a_delete_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    app.exec("INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('jira', 'jira', 'stdio', 'jira-mcp', 1, 'c')").await;

    let (_, moved) = app.under_concurrent_writer(apply_delete(&app.db, "jira", None)).await.unwrap();
    assert!(moved);
    app.close().await;
}
