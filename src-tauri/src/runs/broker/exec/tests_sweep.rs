//! The broker's end state (AU-09): no reply to any request — raw, as any
//! same-user process could send it, or through `op:"exec"` — carries a
//! secret, and no audit line does either. One sweep over every tool.

use std::sync::Arc;

use super::tests::{contains, exchange, exec_config, link_github, link_gitlab, tool_dir, Reply, GL_PAT, PAT};
use super::ExecConfig;
use crate::db::Db;
use crate::runs::broker::approver::FixedApprover;
use crate::runs::broker::tests::{connect, link_azure, mem_db, test_socket_label, StaticResolver};
use crate::runs::broker::{start_broker, BrokerConfig, BrokerHandle};

const MCP_ENV_SECRET: &str = "mcp-env-FIXTURE-sweep-1111111111";
const MCP_HEADER_SECRET: &str = "mcp-hdr-FIXTURE-sweep-2222222222";
const GOOGLE_REFRESH: &str = "1//google-refresh-FIXTURE-sweep-3333";
const GOOGLE_CLIENT_SECRET: &str = "GOCSPX-FIXTURE-sweep-4444444444";

fn secrets() -> [&'static str; 6] {
    [PAT, GL_PAT, MCP_ENV_SECRET, MCP_HEADER_SECRET, GOOGLE_REFRESH, GOOGLE_CLIENT_SECRET]
}

async fn broker(db: Db, exec: ExecConfig) -> BrokerHandle {
    // An approver that allows everything: no prompt may unlock a secret.
    let resolver = Arc::new(StaticResolver(Arc::new(FixedApprover(true))));
    start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap()
}

/// The app's schema with a stdio server (secret env) and an HTTP server
/// (secret headers) in `p1`'s set, and a connected Google account.
async fn mcp_db(fake_server: &str) -> (Db, String, String) {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let (stdio, http) = (format!("sw-{}", uuid::Uuid::new_v4().simple()), format!("sw-{}", uuid::Uuid::new_v4().simple()));
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')").execute(&db).await.unwrap();
    for (id, transport, command, url) in [(&stdio, "stdio", fake_server, ""), (&http, "http", "", "https://mcp.example.com/mcp")] {
        sqlx::query("INSERT INTO mcp_servers (id, name, transport, command, url, enabled, created_at) VALUES (?, ?, ?, ?, ?, 1, 'c')")
            .bind(id)
            .bind(id)
            .bind(transport)
            .bind(command)
            .bind(url)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', ?, 'c')").bind(id).execute(&db).await.unwrap();
    }
    let env = std::collections::HashMap::from([("API_KEY".to_string(), MCP_ENV_SECRET.to_string())]);
    let headers = std::collections::HashMap::from([("Authorization".to_string(), format!("Bearer {MCP_HEADER_SECRET}"))]);
    crate::secrets::set_mcp_secrets(&stdio, &env, &Default::default()).unwrap();
    crate::secrets::set_mcp_secrets(&http, &Default::default(), &headers).unwrap();
    for (k, v) in [("feature.integrations.google", "true"), ("mcp_builtin_google_enabled", "true")] {
        crate::commands::settings::set_setting(&db, k, v).await.unwrap();
    }
    let gid = format!("g-{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO google_accounts (id, label, email, is_default, created_at) VALUES (?, 'main', 'a@x.io', 1, 'c')")
        .bind(&gid)
        .execute(&db)
        .await
        .unwrap();
    let _ = crate::secrets::set_google_client("client-id.apps.googleusercontent.com", GOOGLE_CLIENT_SECRET);
    let _ = crate::secrets::set_google_account_token(&gid, GOOGLE_REFRESH);
    (db, stdio, http)
}

fn cwd() -> String {
    serde_json::Value::from(std::fs::canonicalize(std::env::temp_dir()).unwrap().to_string_lossy().into_owned()).to_string()
}

fn assert_clean(what: &str, reply: &Reply) {
    for s in secrets() {
        assert!(!contains(&reply.raw, s), "{what}: a reply byte carries {s}");
    }
    let line: serde_json::Value = serde_json::from_slice(reply.raw.split(|b| *b == b'\n').next().unwrap()).unwrap();
    for key in line.as_object().unwrap().keys() {
        assert!(["decision", "reason", "aws_account_label", "azure"].contains(&key.as_str()), "{what}: reply field {key}");
    }
}

#[tokio::test]
async fn no_reply_and_no_audit_line_carries_a_secret() {
    #[derive(Clone, Default)]
    struct Buf(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let buf = Buf::default();
    let sink = buf.clone();
    let subscriber = tracing_subscriber::fmt().with_writer(move || sink.clone()).with_max_level(tracing::Level::INFO).finish();
    // See exec::tests::audit_lines_of_an_exec_carry_no_secret.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();

    // gh / glab / git / aws / az / terraform, with linked accounts.
    let db = mem_db().await;
    link_github(&db).await;
    link_gitlab(&db, "gitlab.com").await;
    let az = link_azure(&db, "p1", true).await;
    let cli = broker(db, exec_config()).await;
    let c = cwd();
    let cli_requests = [
        r#"{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list"],"host":"gitlab.com"}"#.to_string(),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list"],"cwd":{c},"env":{{"GITLAB_HOST":"gitlab.com"}}}}"#),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"cwd":{c}}}"#),
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"github.com"}"#.to_string(),
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["fetch"],"host":"gitlab.com"}"#.to_string(),
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["sts","get-caller-identity"]}"#.to_string(),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["version"]}"#.to_string(),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"terraform","argv":["version"],"cwd":{c}}}"#),
    ];
    for req in &cli_requests {
        let reply = exchange(connect(&cli.path).await, req).await;
        assert_clean(req, &reply);
    }

    // google, mcp (a user stdio server, an HTTP server), mcp @conductor.
    // Its env goes to stderr (redacted); its stdout, the JSON-RPC stream, is not.
    let dir = tool_dir(&[("fake-mcp", "/usr/bin/env >&2")]);
    let fake = std::path::Path::new(&dir).join("fake-mcp").to_string_lossy().into_owned();
    let (db, stdio, http) = mcp_db(&fake).await;
    let mcp = broker(db, exec_config()).await;
    let mut exec_allowed = 0;
    let mcp_requests = [
        r#"{"project_id":"p1","run_id":"r1","tool":"google","argv":[]}"#.to_string(),
        r#"{"project_id":"p1","run_id":"r1","tool":"google","argv":[],"account":"main","refresh":true}"#.to_string(),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"google","argv":[],"cwd":{c}}}"#),
        format!(r#"{{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"{stdio}"}}"#),
        format!(r#"{{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"{http}"}}"#),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"mcp","argv":["env"],"server":"{http}","cwd":{c}}}"#),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"mcp","argv":["env"],"server":"{stdio}","cwd":{c}}}"#),
        r#"{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"@conductor"}"#.to_string(),
        format!(r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"@conductor","cwd":{c}}}"#),
    ];
    for req in &mcp_requests {
        let reply = exchange(connect(&mcp.path).await, req).await;
        assert_clean(req, &reply);
        if reply.decision == "allow" {
            exec_allowed += 1;
            // Only the stdio server is started; its env printed on stderr shows `****`.
            assert!(req.contains(&stdio) && req.contains("\"op\":\"exec\""), "{req}");
            if cfg!(unix) {
                let err: Vec<u8> = reply.frames.iter().filter(|f| f.kind == super::frame::STDERR).flat_map(|f| f.payload.clone()).collect();
                assert!(String::from_utf8_lossy(&err).contains("API_KEY=****"), "{req}");
            }
        }
    }
    assert_eq!(exec_allowed, 1);

    let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("tool=google") && log.contains("tool=mcp") && log.contains("tool=git"), "{log}");
    for s in secrets() {
        assert!(!log.contains(s), "an audit line carries {s}: {log}");
    }
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(az);
}
