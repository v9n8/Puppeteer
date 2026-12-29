//! MCP requests served by the broker.
//!
//! The MCP config handed to the Claude / Codex CLI ends up on their command line
//! (`--mcp-config <json>`, `-c mcp_servers.*`) and in process environments —
//! both readable by any process of the same user, the agent's own shell
//! included. So the config carries references only, and no secret ever goes
//! back in a reply (AU-09):
//!
//! - `mcp` with `op:"exec"`: `sidecar-proxy/puppeteer-mcp-launch.mjs env <id>`
//!   asks the app to start a user stdio server. The app runs the command saved
//!   for that server, with the server's secret env in that child's env only,
//!   and relays its stdio (`exec`). The request names the server, never a
//!   command. Any other `mcp` request is denied.
//! - HTTP / SSE servers and the conductor get their headers injected by the
//!   loopback proxy (`proxy::mcp`); the built-in Google server's calls get the
//!   account's access token there too (`proxy::google`). So a `google` request
//!   is denied: no token ever goes back to a client.
//!
//! Fail-closed like the rest of the broker: no live run, a request naming a
//! project other than the run's own, a server that is not in the run's set
//! (`run_mcp`) or any lookup error → deny.
//! Every request is audited without the secret.

use super::exec::{self, Creds, Granted, McpCommand};
use super::{audit, ApproverResolver, BrokerRequest, BrokerResponse};
use crate::commands::mcp::McpServer;
use crate::db::Db;

/// `server` value that selects the conductor's loopback MCP server.
pub const CONDUCTOR_SERVER: &str = "@conductor";
/// A non-exec `mcp` request (the pre-AU-09 env / headers fetch).
pub const NOT_EXEC: &str = "MCP servers start through the Puppeteer launcher; their headers come from the Puppeteer proxy";
/// A `google` request (the pre-AU-09 access-token fetch).
pub const GOOGLE_VIA_PROXY: &str = "Google API calls go through the Puppeteer proxy";

/// Whether `tool` is served here rather than by the command-policy path.
pub fn handles(tool: &str) -> bool {
    matches!(tool, "google" | "mcp")
}

pub async fn process(
    req: BrokerRequest,
    db: &Db,
    resolver: &dyn ApproverResolver,
    granted: &mut Option<Granted>,
) -> BrokerResponse {
    let run_id = req.run_id.clone().unwrap_or_else(|| "?".into());
    let target = match req.tool.as_str() {
        "google" => req.account.clone().unwrap_or_else(|| "default".into()),
        _ => req.server.clone().unwrap_or_default(),
    };
    let argv = [req.tool.clone(), target];
    let deny = |reason: &str| {
        audit::audit_request(&run_id, &req.tool, &argv, "deny", Some(reason));
        BrokerResponse::deny(reason)
    };

    // Only a run that is alive right now, and only for the project that run
    // was started in — the request's own `project_id` is just a claim (any
    // same-user process can send one).
    match req.run_id.as_deref().and_then(|r| resolver.run_project(r)) {
        None => return deny("no live run for this request"),
        Some(p) if p != req.project_id => return deny("run does not belong to this project"),
        Some(_) => {}
    }

    if req.tool == "google" {
        return deny(GOOGLE_VIA_PROXY);
    }
    if !req.exec.is_exec() {
        return deny(NOT_EXEC);
    }
    let cmd = match stdio_command(&req, db).await {
        Ok(cmd) => cmd,
        Err(reason) => return deny(&reason),
    };
    let resp = exec::grant(granted, req, Creds::Mcp(cmd));
    let decision = if resp.decision == "allow" { "allow" } else { "deny" };
    audit::audit_request(&run_id, "mcp", &argv, decision, resp.reason.as_deref());
    resp
}

/// A user server that is enabled and in run `run_id`'s set (its project's,
/// with the session's own switches), as saved.
pub async fn server_for_run(db: &Db, project_id: &str, run_id: &str, id: &str) -> Result<McpServer, String> {
    let on = crate::commands::run_mcp::run_uses_server(db, project_id, run_id, id)
        .await
        .map_err(|_| "MCP server lookup failed".to_string())?;
    if !on {
        return Err("MCP server is not enabled for this session".into());
    }
    let sql = format!("SELECT {} FROM mcp_servers WHERE id = ? AND deleted_at IS NULL", crate::commands::mcp::SELECT_COLS);
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|_| "MCP server lookup failed".to_string())?
        .ok_or("MCP server is not enabled for this session")?;
    Ok(crate::commands::mcp::row_to_server(&row))
}

/// What the app runs for `req.server`: the saved command (an installed `npx`
/// package launches its bin directly, as in the run's config) and the
/// server's secret env. The request's own command, if any, plays no part.
async fn stdio_command(req: &BrokerRequest, db: &Db) -> Result<McpCommand, String> {
    let id = match req.server.as_deref() {
        Some(CONDUCTOR_SERVER) => return Err("the conductor is not a stdio server".into()),
        Some(id) if !id.is_empty() => id,
        _ => return Err("missing server".into()),
    };
    match req.exec.cwd.as_deref().map(std::path::Path::new) {
        Some(p) if p.is_absolute() && p.is_dir() => {}
        _ => return Err("cwd is not a directory".into()),
    }
    let run_id = req.run_id.as_deref().unwrap_or_default();
    let server = server_for_run(db, &req.project_id, run_id, id).await?;
    let command = server.command.clone().unwrap_or_default();
    if server.transport != "stdio" || command.trim().is_empty() {
        return Err("MCP server is not a stdio server".into());
    }
    let (command, args) =
        crate::commands::mcp_packages::direct_launch(&command, &server.args).unwrap_or((command, server.args.clone()));
    let env = crate::commands::mcp_secret_reads::stored(id.to_string()).await?.env;
    Ok(McpCommand { command, args, env })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::broker::approver::{Approver, FixedApprover};
    use async_trait::async_trait;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::Arc;

    /// Run `r1` is live in project `p1`.
    struct Live;
    #[async_trait]
    impl ApproverResolver for Live {
        async fn resolve(&self, _run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
            Some(Arc::new(FixedApprover(true)))
        }
        fn run_project(&self, run_id: &str) -> Option<String> {
            (run_id == "r1").then(|| "p1".to_string())
        }
    }
    struct Ended;
    #[async_trait]
    impl ApproverResolver for Ended {
        async fn resolve(&self, _run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
            None
        }
    }

    async fn db() -> Db {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c'), ('p2', 'b', '/b', 'c')",
            "INSERT INTO mcp_servers (id, name, transport, enabled, created_at) VALUES
                ('on', 'on', 'http', 1, 'c'), ('off', 'off', 'http', 0, 'c'), ('spare', 'spare', 'http', 1, 'c')",
            "INSERT INTO mcp_servers (id, name, transport, command, args, enabled, created_at) VALUES
                ('io', 'io', 'stdio', '/bin/echo', '[\"--stdio\"]', 1, 'c')",
            "INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', 'on', 'c'), ('p1', 'off', 'c'), ('p1', 'io', 'c')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        pool
    }

    fn req(json: &str) -> BrokerRequest {
        serde_json::from_str(json).unwrap()
    }

    fn cwd() -> String {
        serde_json::Value::from(std::env::temp_dir().to_string_lossy().into_owned()).to_string()
    }

    /// `op:"exec"` for server `server` (a JSON value or nothing).
    fn exec_req(project: &str, run: &str, server: &str) -> BrokerRequest {
        req(&format!(
            r#"{{"op":"exec","project_id":"{project}","run_id":"{run}","tool":"mcp","argv":[],"cwd":{}{server}}}"#,
            cwd()
        ))
    }

    /// A denial carries nothing but its decision and reason.
    fn assert_denied(resp: &BrokerResponse) {
        assert_eq!(resp.decision, "deny");
        let v = serde_json::to_value(resp).unwrap();
        let mut keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["decision", "reason"]);
    }

    async fn run(r: BrokerRequest, db: &Db, resolver: &dyn ApproverResolver) -> (BrokerResponse, bool) {
        let mut granted = None;
        let resp = process(r, db, resolver, &mut granted).await;
        (resp, granted.is_some())
    }

    #[tokio::test]
    async fn nothing_is_served_outside_a_live_run() {
        let db = db().await;
        for r in [
            req(r#"{"project_id":"p1","run_id":"r1","tool":"google","argv":[]}"#),
            exec_req("p1", "r1", r#","server":"io""#),
            exec_req("p1", "r1", r#","server":"@conductor""#),
        ] {
            let (resp, granted) = run(r, &db, &Ended).await;
            assert_denied(&resp);
            assert!(!granted);
        }
    }

    /// The pre-AU-09 env / headers fetch (no `op:"exec"`) gets nothing, for a
    /// user server and for the conductor alike.
    #[tokio::test]
    async fn a_non_exec_mcp_request_is_denied() {
        let db = db().await;
        for json in [
            r#"{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"io"}"#,
            r#"{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"on"}"#,
            r#"{"project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"@conductor"}"#,
        ] {
            let (resp, granted) = run(req(json), &db, &Live).await;
            assert_denied(&resp);
            assert_eq!(resp.reason.as_deref(), Some(NOT_EXEC));
            assert!(!granted);
        }
    }

    #[tokio::test]
    async fn only_an_enabled_stdio_server_of_the_run_is_started() {
        let db = db().await;
        for (server, why) in [
            (r#","server":"off""#, "MCP server is not enabled for this session"),
            (r#","server":"nope""#, "MCP server is not enabled for this session"),
            // On app-wide, but not in the project's set.
            (r#","server":"spare""#, "MCP server is not enabled for this session"),
            ("", "missing server"),
            // HTTP servers go through the proxy; the conductor has no command.
            (r#","server":"on""#, "MCP server is not a stdio server"),
            (r#","server":"@conductor""#, "the conductor is not a stdio server"),
        ] {
            let (resp, granted) = run(exec_req("p1", "r1", server), &db, &Live).await;
            assert_denied(&resp);
            assert_eq!(resp.reason.as_deref(), Some(why), "{server}");
            assert!(!granted);
        }
        let bad_cwd = req(r#"{"op":"exec","project_id":"p1","run_id":"r1","tool":"mcp","argv":[],"server":"io","cwd":"rel"}"#);
        assert_eq!(run(bad_cwd, &db, &Live).await.0.reason.as_deref(), Some("cwd is not a directory"));
        let (resp, granted) = run(exec_req("p1", "r1", r#","server":"io""#), &db, &Live).await;
        assert_eq!(serde_json::to_value(&resp).unwrap(), serde_json::json!({ "decision": "allow" }));
        assert!(granted);
    }

    /// The session's own switches (UX-27) decide over the project's.
    #[tokio::test]
    async fn a_server_the_session_switched_off_is_denied() {
        let db = db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')")
            .execute(&db)
            .await
            .unwrap();
        crate::commands::run_mcp::set_override(&db, "r1", "server:io", Some(false)).await.unwrap();
        let (resp, _) = run(exec_req("p1", "r1", r#","server":"io""#), &db, &Live).await;
        assert_denied(&resp);
        assert_eq!(resp.reason.as_deref(), Some("MCP server is not enabled for this session"));
    }

    #[tokio::test]
    async fn a_run_cannot_claim_another_project() {
        let db = db().await;
        sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p2', 'io', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for r in [
            // `io` is enabled for p2, but r1 is p1's run.
            exec_req("p2", "r1", r#","server":"io""#),
            req(r#"{"project_id":"p2","run_id":"r1","tool":"google","argv":[]}"#),
            // Unknown run.
            exec_req("p1", "r9", r#","server":"io""#),
        ] {
            let (resp, granted) = run(r, &db, &Live).await;
            assert_denied(&resp);
            assert!(!granted);
        }
    }

    /// The built-in Google server's old token fetch gets no token, whatever
    /// the switches and accounts: its calls go through the proxy.
    #[tokio::test]
    async fn a_google_request_never_gets_a_token() {
        let db = db().await;
        crate::commands::settings::set_setting(&db, "feature.integrations.google", "true").await.unwrap();
        sqlx::query("INSERT INTO google_accounts (id, label, email, is_default, created_at) VALUES ('g1', 'main', 'a@x', 1, 'c')")
            .execute(&db)
            .await
            .unwrap();
        for json in [
            r#"{"project_id":"p1","run_id":"r1","tool":"google","argv":[]}"#,
            r#"{"project_id":"p1","run_id":"r1","tool":"google","argv":[],"account":"main","refresh":true}"#,
            r#"{"op":"exec","project_id":"p1","run_id":"r1","tool":"google","argv":[],"cwd":"/"}"#,
        ] {
            let (resp, granted) = run(req(json), &db, &Live).await;
            assert_denied(&resp);
            assert_eq!(resp.reason.as_deref(), Some(GOOGLE_VIA_PROXY));
            assert!(!granted);
        }
    }

    /// `env <id> -- env` end to end over the broker socket: the app runs the
    /// saved command with the saved args and the secret env, never the
    /// request's command; the secret is in the child's env and in no byte the
    /// client gets (a server printing its env shows `****`). Unix: the fake
    /// server is a `sh` script.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_saved_command_runs_with_its_secret_env_and_nothing_leaks() {
        use crate::runs::broker::exec::tests::{exchange, exec_config, tool_dir};
        use crate::runs::broker::tests::{connect, test_socket_label, StaticResolver};
        use crate::runs::broker::{start_broker, BrokerConfig};
        const SECRET: &str = "mcp-env-FIXTURE-au09-0123456789";
        // A saved env value that appears in a reply: the JSON-RPC stream is relayed unchanged.
        const REGION: &str = "ap-northeast-1-FIXTURE";
        let db = db().await;
        let id = format!("io-{}", uuid::Uuid::new_v4().simple());
        let dir = tool_dir(&[(
            "fake-mcp",
            "[ \"$API_KEY\" = \"$(/bin/cat \"$0.want\")\" ] && echo key-ok\necho \"args=$*\"\nprintf '{\"result\":\"%s\"}\\n' \"$REGION\"\n/usr/bin/env >&2",
        )]);
        let script = std::path::Path::new(&dir).join("fake-mcp");
        std::fs::write(script.with_extension("want"), SECRET).unwrap();
        sqlx::query("INSERT INTO mcp_servers (id, name, transport, command, args, enabled, created_at) VALUES (?, 'fake', 'stdio', ?, '[\"--stdio\"]', 1, 'c')")
            .bind(&id)
            .bind(script.to_string_lossy().into_owned())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', ?, 'c')")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
        let env = std::collections::HashMap::from([
            ("API_KEY".to_string(), SECRET.to_string()),
            ("REGION".to_string(), REGION.to_string()),
        ]);
        crate::secrets::set_mcp_secrets(&id, &env, &Default::default()).unwrap();
        let resolver = Arc::new(StaticResolver(Arc::new(FixedApprover(false))));
        let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec: exec_config() })
            .await
            .unwrap();
        let line = format!(
            r#"{{"op":"exec","project_id":"p1","run_id":"r1","tool":"mcp","argv":["env"],"command":"env","server":"{id}","cwd":{},"env":{{"PUPPETEER_PROXY_TOKEN":"x","PUPPETEER_BROKER_AUTH":"x","LD_PRELOAD":"/evil.so"}}}}"#,
            cwd()
        );
        let reply = exchange(connect(&handle.path).await, &line).await;
        assert_eq!(reply.decision, "allow");
        let out = reply.stdout();
        assert!(out.contains("key-ok"), "{out}");
        assert!(out.contains("args=--stdio\n"), "{out}");
        assert!(out.contains(&format!("{{\"result\":\"{REGION}\"}}\n")), "stdout byte for byte: {out}");
        let err: Vec<u8> = reply.frames.iter().filter(|f| f.kind == crate::runs::broker::exec::frame::STDERR).flat_map(|f| f.payload.clone()).collect();
        let err = String::from_utf8_lossy(&err);
        assert!(err.contains("API_KEY=****\n") && err.contains("REGION=****\n"), "stderr redacted: {err}");
        assert!(!reply.env.contains_key("LD_PRELOAD") && !reply.env.contains_key("PUPPETEER_PROXY_TOKEN"));
        assert!(!reply.env.contains_key("PUPPETEER_BROKER_AUTH"));
        assert_eq!(reply.exit(), Some(serde_json::json!({ "code": 0, "signal": null })));
        assert!(!String::from_utf8_lossy(&reply.raw).contains(SECRET));
        let _ = std::fs::remove_dir_all(dir);
    }
}
