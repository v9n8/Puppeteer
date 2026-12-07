use super::{backup_servers, mark_reviewed, Proposal};
use crate::commands::mcp::{import_backup_mcp, resolve_run_mcp_servers, row_to_server, McpLaunch, McpServer, SELECT_COLS};
use crate::commands::mcp_effective::servers_on;
use crate::commands::run_mcp::run_uses_server;
use crate::db::Db;
use std::collections::HashSet;

/// `own` is the user's server; `prop` an agent's proposal from session `r1`, which the
/// project has switched on; `orphan` a proposal whose session is gone.
async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
        "INSERT INTO runs (id, project_id, type, created_at, title) VALUES ('r1', 'p1', 'session', 'c', 'Add the fs server')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('own', 'github', 'stdio', 'npx', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, args, env_keys, enabled, created_at, proposed, proposed_run_id, proposed_at)
            VALUES ('prop', 'filesystem', 'stdio', 'npx', '[\"-y\",\"fs\"]', '[\"FS_TOKEN\"]', 0, 'c', 1, 'r1', 't1')",
        "INSERT INTO mcp_servers (id, name, transport, url, enabled, created_at, proposed, proposed_run_id, proposed_at)
            VALUES ('orphan', 'docs', 'http', 'https://x', 0, 'c', 1, 'gone', 't2')",
        "INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', 'own', 'c'), ('p1', 'prop', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn server(db: &Db, id: &str) -> McpServer {
    let row = sqlx::query(&format!("SELECT {SELECT_COLS} FROM mcp_servers WHERE id = ?")).bind(id).fetch_one(db).await.unwrap();
    row_to_server(&row)
}

#[tokio::test]
async fn a_server_created_in_the_app_is_not_a_proposal() {
    let db = test_db().await;
    assert_eq!(server(&db, "own").await.proposal, Proposal::default());
}

#[tokio::test]
async fn a_proposal_reads_with_the_session_that_made_it() {
    let db = test_db().await;
    let s = server(&db, "prop").await;
    assert!(!s.enabled);
    assert_eq!(
        s.proposal,
        Proposal {
            proposed: true,
            proposed_run_id: Some("r1".into()),
            proposed_run_title: Some("Add the fs server".into()),
            proposed_at: Some("t1".into()),
        }
    );
    assert_eq!(s.env_keys, ["FS_TOKEN"]);
    let gone = server(&db, "orphan").await.proposal;
    assert!(gone.proposed && gone.proposed_run_title.is_none());
}

#[tokio::test]
async fn no_run_starts_an_unreviewed_proposal() {
    let db = test_db().await;
    let only_own: HashSet<String> = ["own".to_string()].into();
    assert_eq!(servers_on(&db, None).await.unwrap(), only_own);
    // Switched on for the project, still off app-wide.
    assert_eq!(servers_on(&db, Some("p1")).await.unwrap(), only_own);
    assert!(!run_uses_server(&db, "p1", "r1", "prop").await.unwrap());
    let launch = McpLaunch {
        node_bin: "/opt/node".into(),
        launcher: "/l.mjs".into(),
        broker_sock: "/tmp/b.sock".into(),
        project_id: "p1".into(),
        run_id: "r1".into(),
        proxy_url: None,
    };
    let ids: HashSet<String> = ["prop".to_string(), "orphan".to_string()].into();
    let (config, _) = resolve_run_mcp_servers(&db, &ids, "claude", &launch, None).await;
    assert!(config.is_null(), "{config}");
}

#[tokio::test]
async fn saving_a_proposal_marks_it_reviewed_and_keeps_its_switch() {
    let db = test_db().await;
    mark_reviewed(&db, "prop").await.unwrap();
    let s = server(&db, "prop").await;
    assert!(!s.proposal.proposed && !s.enabled);
    // Where it came from stays readable.
    assert_eq!(s.proposal.proposed_run_id.as_deref(), Some("r1"));
    assert!(server(&db, "orphan").await.proposal.proposed);
}

#[tokio::test]
async fn a_backup_leaves_unreviewed_proposals_out() {
    let db = test_db().await;
    let ids = |list: Vec<McpServer>| list.into_iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids(backup_servers(&db).await.unwrap()), ["own"]);
    mark_reviewed(&db, "prop").await.unwrap();
    let list = backup_servers(&db).await.unwrap();
    assert!(list.iter().all(|s| s.proposal == Proposal::default()), "no session of this machine in the file");
    assert_eq!(ids(list), ["prop", "own"]);
}

// The user's save is the review: `update_mcp_server` clears the flag right after
// its UPDATE (it takes tauri State, so the call site is pinned by source).
#[test]
fn saving_a_server_in_the_app_marks_it_reviewed() {
    let src = include_str!("mcp.rs").replace("\r\n", "\n");
    let body = &src[src.find("pub async fn update_mcp_server(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let update = body.find("UPDATE mcp_servers SET name = ?").expect("the update");
    let hook = body.find("crate::commands::mcp_proposed::mark_reviewed(db.inner(), &payload.id).await?;").expect("the hook");
    assert!(hook > update);
}

/// A backup that brings a server under a proposal's name replaces the proposal with
/// the user's own copy: reviewed from then on. Identical, nothing is written.
#[tokio::test]
async fn a_backup_over_a_proposal_is_the_users_copy() {
    let db = test_db().await;
    let mut server = server(&db, "prop").await;
    server.proposal = Proposal::default();
    import_backup_mcp(&db, "prop", &server, None).await.unwrap();
    assert!(self::server(&db, "prop").await.proposal.proposed, "same launch: unchanged");
    server.args = vec!["-y".into(), "fs-other".into()];
    import_backup_mcp(&db, "prop", &server, None).await.unwrap();
    let after = self::server(&db, "prop").await;
    assert!(!after.proposal.proposed && !after.enabled);
    assert_eq!(after.args, ["-y", "fs-other"]);
}

#[test]
fn a_backup_server_without_the_review_fields_still_reads() {
    let old = r#"{"id":"m1","name":"n","description":"","transport":"stdio","command":"npx","args":[],
        "url":null,"env_keys":[],"header_keys":[],"enabled":true,"created_at":"c"}"#;
    let s: McpServer = serde_json::from_str(old).unwrap();
    assert_eq!(s.proposal, Proposal::default());
    // The fields sit flat next to the others, as the screen reads them.
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["proposed"], false);
    assert!(json["proposed_run_title"].is_null());
}
