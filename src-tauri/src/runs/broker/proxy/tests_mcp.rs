//! AU-09 proxy routes end to end over loopback: HTTP / SSE MCP servers with
//! their secret headers, the conductor's bearer, Google's access token. Each
//! secret must reach the fake upstream and nothing the client sees.

use std::sync::Arc;

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::Response;

use super::testutil::{fake_plain_upstream, fake_upstream, handler, test_ca, FakeUpstream, OneApprover, Recorder, Seen};
use super::{start_proxy, ProxyConfig, ProxyHandle, UpstreamOptions};
use crate::db::Db;
use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard, BrokerRuns};

const HEADER_SECRET: &str = "mcp-hdr-FIXTURE-au09-5555555555";
const KEY_SECRET: &str = "mcp-key-FIXTURE-au09-6666666666";

/// A proxy with runs of project `p1` (`runs` holds them).
struct Px {
    proxy: ProxyHandle,
    runs: BrokerRuns,
    guards: Vec<BrokerRunGuard>,
}

impl Px {
    async fn new(db: Db, map: &[(&str, String)], ca_pem: Option<&str>, conductor: Option<crate::conductor::ConductorState>) -> Px {
        let runs = new_broker_runs();
        let upstream = UpstreamOptions {
            extra_roots_pem: ca_pem.map(|p| vec![p.as_bytes().to_vec()]).unwrap_or_default(),
            no_proxy: true,
            authority_map: map.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            google_token: Some(|account, refresh| Ok(format!("ya29.FIXTURE-{account}-{refresh}"))),
        };
        let resolver = Arc::new(OneApprover { approver: Recorder::new(false), runs: runs.clone() });
        let proxy = start_proxy(ProxyConfig { db, resolver, runs: runs.clone(), upstream, conductor, app_pushes: Default::default() }).await.unwrap();
        Px { proxy, runs, guards: Vec::new() }
    }

    /// A live run of `project`: `(run id, credential)`.
    fn run(&mut self, project: &str) -> (String, String) {
        let id = format!("pm-{}", uuid::Uuid::new_v4().simple());
        let m = super::creds::mint();
        let ctx = BrokerRunCtx { project_id: Some(project.into()), proxy_digest: Some(m.digest), ..Default::default() };
        self.guards.push(BrokerRunGuard::register(self.runs.clone(), id.clone(), ctx));
        (id, m.credential)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.proxy.base_url())
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap()
}

/// Project `p1` with server `id` (`transport`, `url`) in its set, and its
/// secret headers.
async fn add_server(db: &Db, transport: &str, url: &str) -> String {
    let id = format!("srv-{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO mcp_servers (id, name, transport, url, command, enabled, created_at) VALUES (?, ?, ?, ?, 'x', 1, 'c')")
        .bind(&id)
        .bind(&id)
        .bind(transport)
        .bind(url)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', ?, 'c')").bind(&id).execute(db).await.unwrap();
    let headers = std::collections::HashMap::from([
        ("Authorization".to_string(), format!("Bearer {HEADER_SECRET}")),
        ("X-Api-Key".to_string(), KEY_SECRET.to_string()),
    ]);
    crate::secrets::set_mcp_secrets(&id, &Default::default(), &headers).unwrap();
    id
}

/// The app's real schema, with projects `p1` and `p2`.
async fn db_with_project() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c'), ('p2', 'b', '/b', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

fn echo() -> super::testutil::Handler {
    handler(|s: Seen| async move {
        Response::builder()
            .header("content-type", "application/json")
            .header("mcp-session-id", "sess-1")
            .header("set-cookie", "s=1")
            .body(Body::from(format!("{{\"echo\":{}}}", s.body.len())))
            .unwrap()
    })
}

/// Everything the client got back, headers and body, as text.
async fn seen_by_client(r: reqwest::Response) -> (StatusCode, String) {
    let status = r.status();
    let mut text = format!("{:?}", r.headers());
    text.push_str(&r.text().await.unwrap_or_default());
    (status, text)
}

fn no_secret(text: &str) {
    for s in [HEADER_SECRET, KEY_SECRET, "ya29.FIXTURE"] {
        assert!(!text.contains(s), "{s} in {text}");
    }
}

#[tokio::test]
async fn an_http_mcp_server_gets_its_secret_headers_upstream_only() {
    let ca = test_ca();
    let up = fake_upstream(&ca, echo()).await;
    let db = db_with_project().await;
    let id = add_server(&db, "http", &format!("https://{}/v1/mcp?team=a", up.authority())).await;
    let mut px = Px::new(db, &[], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let r = client()
        .post(px.url(&format!("/mcp/{id}/v1/mcp?team=a")))
        .header("x-puppeteer-proxy", &cred)
        .header("authorization", "Bearer from-the-client")
        .header("mcp-session-id", "sess-1")
        .header("content-type", "application/json")
        .header("cookie", "a=b")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers().get("mcp-session-id").unwrap(), "sess-1");
    assert!(r.headers().get("set-cookie").is_none());
    let (status, text) = seen_by_client(r).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("{\"echo\":46}"), "{text}");
    no_secret(&text);
    let seen = up.requests();
    assert_eq!(seen.len(), 1);
    let s = &seen[0];
    assert_eq!(s.uri, "/v1/mcp?team=a");
    // The server's secret replaces the client's header of the same name.
    assert_eq!(s.auth().as_deref(), Some(format!("Bearer {HEADER_SECRET}").as_str()));
    assert_eq!(s.headers.get_all("authorization").iter().count(), 1);
    assert_eq!(s.headers["x-api-key"], KEY_SECRET);
    assert_eq!(s.headers["mcp-session-id"], "sess-1");
    assert!(s.headers.get("x-puppeteer-proxy").is_none() && s.headers.get("cookie").is_none());
    assert_eq!(&s.body[..], br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
}

#[tokio::test]
async fn mcp_routes_need_the_runs_credential_and_its_server() {
    let ca = test_ca();
    let up = fake_upstream(&ca, echo()).await;
    let db = db_with_project().await;
    let id = add_server(&db, "http", &format!("https://{}/mcp", up.authority())).await;
    let stdio = add_server(&db, "stdio", "").await;
    let other = format!("srv-{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO mcp_servers (id, name, transport, url, enabled, created_at) VALUES (?, 'o', 'http', 'https://x.io', 1, 'c')")
        .bind(&other)
        .execute(&db)
        .await
        .unwrap();
    let mut px = Px::new(db, &[], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let (_, p2_cred) = px.run("p2");
    let path = format!("/mcp/{id}/mcp");
    async fn get(px: &Px, c: Option<&str>, p: &str) -> reqwest::Result<reqwest::Response> {
        let mut b = client().get(px.url(p));
        if let Some(c) = c {
            b = b.header("x-puppeteer-proxy", c);
        }
        b.send().await
    }
    for c in [None, Some("wrong"), Some(p2_cred.as_str())] {
        let (status, text) = seen_by_client(get(&px, c, &path).await.unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{c:?}");
        no_secret(&text);
    }
    // A git credential does not open the MCP routes either.
    let basic = client().get(px.url(&path)).basic_auth("puppeteer", Some(&cred)).send().await.unwrap();
    assert_eq!(basic.status(), StatusCode::FORBIDDEN);
    for (p, why) in [
        (format!("/mcp/{other}/mcp"), "not enabled for this session"),
        (format!("/mcp/{stdio}/"), "not an HTTP server"),
        ("/mcp/nope/".to_string(), "not enabled for this session"),
        ("/mcp/@conductor/mcp".to_string(), "conductor unavailable"),
    ] {
        let (status, text) = seen_by_client(get(&px, Some(&cred), &p).await.unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{p}");
        assert!(text.contains(why), "{p}: {text}");
    }
    // The run ends: its credential stops working.
    px.guards.clear();
    assert_eq!(get(&px, Some(&cred), &path).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert!(up.requests().is_empty(), "no denied request reached the server");
}

#[tokio::test]
async fn a_legacy_sse_endpoint_is_mapped_onto_the_proxy() {
    let ca = test_ca();
    let authority = Arc::new(std::sync::OnceLock::<String>::new());
    let a2 = authority.clone();
    let up: FakeUpstream = fake_upstream(
        &ca,
        handler(move |s: Seen| {
            let host = a2.get().cloned().unwrap_or_default();
            async move {
                if s.uri.starts_with("/sse") {
                    let body = format!("event: endpoint\ndata: https://{host}/messages?sessionId=7\n\n: keepalive\n\n");
                    Response::builder().header("content-type", "text/event-stream").body(Body::from(body)).unwrap()
                } else {
                    Response::builder().status(202).body(Body::empty()).unwrap()
                }
            }
        }),
    )
    .await;
    authority.set(up.authority()).unwrap();
    let db = db_with_project().await;
    let id = add_server(&db, "sse", &format!("https://{}/sse", up.authority())).await;
    let mut px = Px::new(db, &[], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let r = client().get(px.url(&format!("/mcp/{id}/sse"))).header("x-puppeteer-proxy", &cred).send().await.unwrap();
    assert!(r.headers()["content-type"].to_str().unwrap().starts_with("text/event-stream"));
    let body = r.text().await.unwrap();
    assert_eq!(body, format!("event: endpoint\ndata: /mcp/{id}/messages?sessionId=7\n\n: keepalive\n\n"));
    let post = client()
        .post(px.url(&format!("/mcp/{id}/messages?sessionId=7")))
        .header("x-puppeteer-proxy", &cred)
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::ACCEPTED);
    let seen = up.requests();
    assert_eq!(seen[1].uri, "/messages?sessionId=7");
    assert_eq!(seen[1].headers["x-api-key"], KEY_SECRET);
}

#[tokio::test]
async fn the_conductor_gets_the_bearer_of_the_callers_own_session_only() {
    let up = fake_plain_upstream(echo()).await;
    let cst = crate::conductor::ConductorState::new();
    cst.set_port(up.addr.port());
    let mut px = Px::new(db_with_project().await, &[], None, Some(cst.clone())).await;
    let (conductor_run, cred) = px.run("p1");
    let token = cst.register_session(&conductor_run, "p1", 3);
    let (_, plain_cred) = px.run("p1");
    let (elsewhere_run, elsewhere_cred) = px.run("p2");
    // A session registered for p1 under a p2 run's id: the project does not match.
    cst.register_session(&elsewhere_run, "p1", 3);
    let post = |c: &str| client().post(px.url("/mcp/@conductor/mcp")).header("x-puppeteer-proxy", c).body("{}").send();
    let (status, text) = seen_by_client(post(&cred).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!text.contains(&token));
    for c in [&plain_cred, &elsewhere_cred] {
        let (status, text) = seen_by_client(post(c).await.unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(text.contains("not a conductor run"), "{text}");
    }
    let seen = up.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].uri, "/mcp");
    assert_eq!(seen[0].auth().as_deref(), Some(format!("Bearer {token}").as_str()));
}

async fn google_db() -> (Db, String, String) {
    let db = db_with_project().await;
    for (k, v) in [("feature.integrations.google", "true"), ("mcp_builtin_google_enabled", "true")] {
        crate::commands::settings::set_setting(&db, k, v).await.unwrap();
    }
    let (main, work) = (format!("g-{}", uuid::Uuid::new_v4().simple()), format!("g-{}", uuid::Uuid::new_v4().simple()));
    for (id, label, email, default) in [(&main, "main", "a@x.io", 1), (&work, "work", "w@x.io", 0)] {
        sqlx::query("INSERT INTO google_accounts (id, label, email, is_default, created_at) VALUES (?, ?, ?, ?, 'c')")
            .bind(id)
            .bind(label)
            .bind(email)
            .bind(default)
            .execute(&db)
            .await
            .unwrap();
    }
    (db, main, work)
}

#[tokio::test]
async fn google_calls_get_the_accounts_token_upstream_only() {
    let ca = test_ca();
    let up = fake_upstream(
        &ca,
        handler(|s: Seen| async move {
            let status = if s.uri.contains("expired") { 401 } else { 200 };
            Response::builder().status(status).header("content-type", "application/json").body(Body::from("{\"files\":[]}")).unwrap()
        }),
    )
    .await;
    let (db, main, work) = google_db().await;
    let mut px = Px::new(db, &[("www.googleapis.com", up.authority())], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let call = |path: &str, account: Option<&str>, refresh: bool| {
        let mut b = client().get(px.url(path)).header("x-puppeteer-proxy", &cred);
        if let Some(a) = account {
            b = b.header("x-puppeteer-google-account", a);
        }
        if refresh {
            b = b.header("x-puppeteer-refresh", "1");
        }
        b.send()
    };
    let (status, text) = seen_by_client(call("/google/www.googleapis.com/drive/v3/files?q=1", None, false).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("{\"files\":[]}"));
    no_secret(&text);
    call("/google/www.googleapis.com/drive/v3/files", Some("w@x.io"), true).await.unwrap();
    // An upstream 401 goes back as is: the server retries with the refresh header.
    assert_eq!(call("/google/www.googleapis.com/expired", Some("work"), false).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let seen = up.requests();
    assert_eq!(seen[0].uri, "/drive/v3/files?q=1");
    assert_eq!(seen[0].auth(), Some(format!("Bearer ya29.FIXTURE-{main}-false")));
    assert_eq!(seen[1].auth(), Some(format!("Bearer ya29.FIXTURE-{work}-true")));
    assert!(seen.iter().all(|s| s.headers.get("x-puppeteer-proxy").is_none() && s.headers.get("x-puppeteer-google-account").is_none()));
    let (status, text) = seen_by_client(call("/google/www.googleapis.com/x", Some("nope"), false).await.unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("unknown Google account; connected: main, work"), "{text}");
    for bad in ["/google/evil.com/x", "/google/www.googleapis.com.evil.com/x", "/google/www.googleapis.com:444/x"] {
        assert_eq!(call(bad, None, false).await.unwrap().status(), StatusCode::NOT_FOUND, "{bad}");
    }
    assert_eq!(up.requests().len(), 3);
}

#[tokio::test]
async fn google_calls_keep_the_feature_and_session_switches() {
    let ca = test_ca();
    let up = fake_upstream(&ca, echo()).await;
    let (db, _, _) = google_db().await;
    let mut px = Px::new(db.clone(), &[("www.googleapis.com", up.authority())], Some(&ca.ca_pem), None).await;
    let (run, cred) = px.run("p1");
    let call = || client().get(px.url("/google/www.googleapis.com/drive/v3/files")).header("x-puppeteer-proxy", &cred).send();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES (?, 'p1', 'session', 'c')").bind(&run).execute(&db).await.unwrap();
    crate::commands::run_mcp::set_override(&db, &run, "builtin:google", Some(false)).await.unwrap();
    let (status, text) = seen_by_client(call().await.unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("switched off for this session"), "{text}");
    crate::commands::run_mcp::set_override(&db, &run, "builtin:google", None).await.unwrap();
    crate::commands::settings::set_setting(&db, "feature.integrations.google", "false").await.unwrap();
    let (status, text) = seen_by_client(call().await.unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("feature_disabled: integrations.google"), "{text}");
    assert!(up.requests().is_empty());
}

/// Node's `fetch` sends `sec-fetch-mode: cors` (and no `Origin`): served. A
/// browser's `Sec-Fetch-Site` / `-Dest` or an `Origin`: refused before the
/// credential, nothing forwarded.
#[tokio::test]
async fn node_style_requests_are_served_and_browser_ones_refused() {
    let ca = test_ca();
    let up = fake_upstream(&ca, echo()).await;
    let (db, _, _) = google_db().await;
    let id = add_server(&db, "http", &format!("https://{}/mcp", up.authority())).await;
    let mut px = Px::new(db, &[("www.googleapis.com", up.authority())], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let paths = [format!("/mcp/{id}/mcp"), "/google/www.googleapis.com/drive/v3/files".to_string()];
    for p in &paths {
        let r = client().get(px.url(p)).header("x-puppeteer-proxy", &cred).header("sec-fetch-mode", "cors").send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{p}");
    }
    assert_eq!(up.requests().len(), 2);
    for p in &paths {
        for (k, v) in [("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "empty"), ("origin", "https://evil.io")] {
            let r = client().get(px.url(p)).header("x-puppeteer-proxy", &cred).header("sec-fetch-mode", "cors").header(k, v).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{p} {k}");
        }
    }
    assert_eq!(up.requests().len(), 2);
}

/// The built-in Google server's own `gfetch` (real Node `fetch`) and a plain
/// Node `fetch` to an MCP route get through the real proxy.
#[tokio::test]
async fn real_node_fetch_reaches_google_and_mcp_through_the_proxy() {
    let Some(node) = crate::runs::broker::exec::tests::node_bin() else {
        eprintln!("skip: no node on PATH");
        return;
    };
    let ca = test_ca();
    let up = fake_upstream(&ca, echo()).await;
    let (db, main, _) = google_db().await;
    let id = add_server(&db, "http", &format!("https://{}/mcp", up.authority())).await;
    let mut px = Px::new(db, &[("www.googleapis.com", up.authority())], Some(&ca.ca_pem), None).await;
    let (_, cred) = px.run("p1");
    let google = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sidecar-mcp/lib/google.mjs");
    let google = reqwest::Url::from_file_path(std::fs::canonicalize(google).unwrap()).unwrap();
    let script = format!(
        "const {{ gfetch }} = await import('{google}');\n\
         const g = await gfetch('https://www.googleapis.com/drive/v3/files?q=1');\n\
         const m = await fetch(process.env.MCP_URL, {{ method: 'POST', headers: {{ 'x-puppeteer-proxy': process.env.PUPPETEER_PROXY_TOKEN, 'content-type': 'application/json' }}, body: '{{}}' }});\n\
         console.log(g.status + ' ' + m.status);"
    );
    let mut cmd = tokio::process::Command::new(node);
    cmd.args(["--input-type=module", "-e", &script])
        .env("PUPPETEER_PROXY_URL", px.proxy.base_url())
        .env("PUPPETEER_PROXY_TOKEN", &cred)
        .env("GOOGLE_ACCOUNTS", r#"[{"label":"main","email":"a@x.io","default":true}]"#)
        .env("MCP_URL", px.url(&format!("/mcp/{id}/mcp")))
        .env_remove("NODE_OPTIONS")
        .kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(30), cmd.output()).await.expect("node hung").unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), "200 200", "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let seen = up.requests();
    assert_eq!(seen.len(), 2);
    let drive = seen.iter().find(|s| s.uri.starts_with("/drive/")).unwrap();
    assert_eq!(drive.auth(), Some(format!("Bearer ya29.FIXTURE-{main}-false")));
    let mcp = seen.iter().find(|s| s.uri == "/mcp").unwrap();
    assert_eq!(mcp.headers["x-api-key"], KEY_SECRET);
}
