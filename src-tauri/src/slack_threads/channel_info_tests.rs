//! Settings › Channels sources against a tiny Slack stub that counts every request:
//! the list never calls Slack, Validate checks one server only, and no answer, error
//! or log line carries the token.

use super::*;
use crate::slack_threads::tests::{memory_db, Tokens};
use axum::extract::{Path as AxPath, State as AxState};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const GOOD: &str = "xoxp-secret-dv90";
const BAD: &str = "xoxp-secret-revoked";

/// Slack stub: `auth.test` answers for [`GOOD`] only (until revoked); every request is counted.
struct Stub {
    base: String,
    hits: Arc<AtomicUsize>,
    revoked: Arc<AtomicBool>,
}

#[derive(Clone)]
struct StubState {
    hits: Arc<AtomicUsize>,
    revoked: Arc<AtomicBool>,
}

impl Stub {
    async fn start() -> Stub {
        let hits = Arc::new(AtomicUsize::new(0));
        let revoked = Arc::new(AtomicBool::new(false));
        let state = StubState { hits: hits.clone(), revoked: revoked.clone() };
        let app = Router::new().route("/api/:method", get(answer)).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Stub { base, hits, revoked }
    }

    fn cfg(&self) -> Arc<HttpConfig> {
        Arc::new(HttpConfig {
            api_base: format!("{}/api/", self.base),
            trusted_test_origin: Some(self.base.clone()),
            ..Default::default()
        })
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

async fn answer(AxState(s): AxState<StubState>, AxPath(method): AxPath<String>, headers: HeaderMap) -> Json<Value> {
    s.hits.fetch_add(1, Ordering::SeqCst);
    let bearer = headers.get("authorization").and_then(|h| h.to_str().ok()).unwrap_or_default();
    if method == "auth.test" && bearer == format!("Bearer {GOOD}") && !s.revoked.load(Ordering::SeqCst) {
        Json(json!({ "ok": true, "team_id": "T1", "team": "Malme", "url": "https://malme.slack.com/", "user_id": "U1" }))
    } else {
        Json(json!({ "ok": false, "error": "invalid_auth" }))
    }
}

struct Fx {
    db: Db,
    tokens: Tokens,
    lookup: SecretLookup,
    cache: AuthCache,
}

impl Fx {
    async fn new() -> Fx {
        let tokens = Tokens::default();
        Fx { db: memory_db().await, lookup: tokens.lookup(), tokens, cache: AuthCache::default() }
    }

    async fn list(&self) -> Vec<SlackChannelSource> {
        list(&self.db, &self.lookup, &self.cache).await.unwrap()
    }

    async fn validate(&self, stub: &Stub, id: &str) -> Result<SlackChannelCheck, CodedError> {
        let cfg = stub.cfg();
        validate(&self.db, &self.lookup, &cfg, &cfg.token_client(), &self.cache, id, Duration::from_secs(10)).await
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }
}

fn names(s: &SlackChannelSource) -> Vec<&str> {
    s.projects.iter().map(|p| p.name.as_str()).collect()
}

#[tokio::test]
async fn a_source_lists_the_live_projects_that_switched_it_on() {
    let fx = Fx::new().await;
    assert!(fx.list().await.is_empty(), "no Slack MCP server, no source");

    fx.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p3', 'proj3', '/tmp/p3', '2026-01-01')").await;
    fx.tokens.set(&fx.db, "srv1", GOOD).await;
    // Another MCP server without the Slack key is not a channel.
    fx.exec("INSERT INTO mcp_servers (id, name, transport, env_keys, created_at) VALUES ('gh', 'gh', 'stdio', '[\"GITHUB_TOKEN\"]', 'z')").await;
    fx.exec("DELETE FROM project_mcp_servers WHERE server_id = 'srv1' AND project_id = 'p3'").await;
    let l = fx.list().await;
    assert_eq!(l.len(), 1);
    assert_eq!((l[0].server_id.as_str(), names(&l[0]), l[0].all_projects), ("srv1", vec!["proj", "proj2"], false));

    fx.exec("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p3', 'srv1', 'c')").await;
    assert!(fx.list().await[0].all_projects, "on for every live project");

    // A soft-deleted project is neither listed nor counted.
    fx.exec("UPDATE projects SET deleted_at = 'x' WHERE id = 'p3'").await;
    let l = fx.list().await;
    assert_eq!((names(&l[0]), l[0].all_projects), (vec!["proj", "proj2"], true));

    fx.tokens.set(&fx.db, "srv2", GOOD).await;
    fx.exec("DELETE FROM project_mcp_servers WHERE server_id = 'srv2'").await;
    let l = fx.list().await;
    assert_eq!(l.iter().map(|s| s.server_id.as_str()).collect::<Vec<_>>(), ["srv1", "srv2"]);
    assert!(l[1].projects.is_empty() && !l[1].all_projects);
}

#[tokio::test]
async fn a_server_that_is_off_or_holds_no_token_is_listed_and_never_calls_slack() {
    let fx = Fx::new().await;
    let stub = Stub::start().await;
    fx.tokens.set(&fx.db, "off", GOOD).await;
    fx.exec("UPDATE mcp_servers SET enabled = 0 WHERE id = 'off'").await;
    fx.tokens.set(&fx.db, "garbage", "garbage").await;
    let l = fx.list().await;
    let state: Vec<_> = l.iter().map(|s| (s.server_id.as_str(), s.enabled, s.has_token)).collect();
    assert_eq!(state, [("off", false, true), ("garbage", true, false)]);

    for (id, code) in [("off", "server_off"), ("garbage", "no_token"), ("nope", "unknown_server")] {
        assert_eq!(fx.validate(&stub, id).await.unwrap_err().code, code, "{id}");
    }
    fx.exec("INSERT INTO mcp_servers (id, name, transport, env_keys, created_at) VALUES ('gh', 'gh', 'stdio', '[\"GITHUB_TOKEN\"]', 'z')").await;
    assert_eq!(fx.validate(&stub, "gh").await.unwrap_err().code, "not_slack");
    assert_eq!(stub.hits(), 0);
}

#[tokio::test]
async fn the_workspace_comes_from_the_cache_and_listing_never_calls_slack() {
    let fx = Fx::new().await;
    let stub = Stub::start().await;
    fx.tokens.set(&fx.db, "srv1", GOOD).await;
    assert_eq!(fx.list().await[0].team, None);
    assert_eq!(stub.hits(), 0);

    fx.validate(&stub, "srv1").await.unwrap();
    assert_eq!(stub.hits(), 1);
    assert_eq!(fx.list().await[0].team.as_deref(), Some("Malme"));
    assert_eq!(stub.hits(), 1, "listing after a check adds no request");
}

#[tokio::test]
async fn validate_checks_one_server_and_a_bad_token_leaves_the_others_alone() {
    let fx = Fx::new().await;
    let stub = Stub::start().await;
    fx.tokens.set(&fx.db, "good", GOOD).await;
    fx.tokens.set(&fx.db, "bad", BAD).await;
    let ok = fx.validate(&stub, "good").await.unwrap();
    assert_eq!(
        ok,
        SlackChannelCheck { server_id: "good".into(), team: "Malme".into(), team_id: "T1".into(), host: "malme.slack.com".into() }
    );
    assert_eq!(stub.hits(), 1, "one server, one request");

    assert_eq!(fx.validate(&stub, "bad").await.unwrap_err().code, "invalid_auth");
    assert_eq!(fx.validate(&stub, "good").await.unwrap().team, "Malme");
    let teams: Vec<_> = fx.list().await.into_iter().map(|s| s.team).collect();
    assert_eq!(teams, [Some("Malme".to_string()), None]);

    // The same token revoked within the cache's hour: the row no longer names a workspace.
    stub.revoked.store(true, Ordering::SeqCst);
    assert_eq!(fx.validate(&stub, "good").await.unwrap_err().code, "invalid_auth");
    assert_eq!(fx.list().await[0].team, None);
}

#[tokio::test]
async fn a_slack_that_does_not_answer_reads_as_a_network_error_once_the_timeout_passes() {
    let fx = Fx::new().await;
    fx.tokens.set(&fx.db, "srv1", GOOD).await;
    // Accepts the connection and never answers.
    let silent = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://127.0.0.1:{}", silent.local_addr().unwrap().port());
    let cfg = Arc::new(HttpConfig { api_base: format!("{base}/api/"), trusted_test_origin: Some(base), ..Default::default() });
    let started = std::time::Instant::now();
    let e = validate(&fx.db, &fx.lookup, &cfg, &cfg.token_client(), &fx.cache, "srv1", Duration::from_secs(2))
        .await
        .unwrap_err();
    assert_eq!(e.code, "network");
    // The margin is wide so a loaded runner does not fail it.
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    drop(silent);
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn no_answer_error_or_log_line_carries_the_token() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    // A parallel test without a subscriber can switch the callsite off for good; a second
    // registered dispatcher makes its interest the union (see `commands::updates::notes_tests`).
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();

    let fx = Fx::new().await;
    let stub = Stub::start().await;
    fx.tokens.set(&fx.db, "good", GOOD).await;
    fx.tokens.set(&fx.db, "bad", BAD).await;
    let ok = serde_json::to_string(&fx.validate(&stub, "good").await.unwrap()).unwrap();
    let failed = fx.validate(&stub, "bad").await.unwrap_err().to_string();
    let listed = serde_json::to_value(fx.list().await).unwrap();
    let log = String::from_utf8_lossy(&lines.0.lock().unwrap()).to_string();
    assert!(log.contains("slack_channel_validate_failed"), "the failure is logged: {log}");
    for text in [&ok, &failed, &listed.to_string(), &log] {
        assert!(!text.contains("xoxp-"), "{text}");
    }

    let mut keys: Vec<_> = listed[0].as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["allProjects", "enabled", "hasToken", "projects", "serverId", "serverName", "team"]);
}
