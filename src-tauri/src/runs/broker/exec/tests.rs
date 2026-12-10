//! `op:"exec"` end to end over the broker's real socket (named pipe on
//! Windows): the decision line, the relay, the child env, tree kills. Tests
//! that spawn a fake tool (a `sh` script) run on Unix; on Windows a fake tool
//! would have to be an `.exe`, so there a request is only seen to reach the
//! spawn step (`not_found`).

use super::*;
use crate::db::Db;
use crate::runs::broker::approver::{Approver, BypassApprover, DenyAllApprover, FixedApprover};
use crate::runs::broker::tests::{connect, link_azure, mem_db, test_socket_label, StaticResolver};
use crate::runs::broker::{start_broker, BrokerConfig, BrokerHandle};
use std::sync::{Arc, OnceLock};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

/// The PAT fixtures; their bytes must never reach a client.
pub(super) const PAT: &str = "ghp_FIXTUREau07secret0123456789";
pub(super) const GL_PAT: &str = "glpat-FIXTUREau07secret987654";

/// What a test client saw: the decision line and, after `allow`, the frames.
pub struct Reply {
    pub decision: String,
    pub reason: Option<String>,
    pub token: Option<String>,
    pub username: Option<String>,
    pub aws_account_label: Option<String>,
    pub azure: bool,
    /// Every byte the app sent.
    pub raw: Vec<u8>,
    pub frames: Vec<frame::Frame>,
    /// `NAME=value` lines of the child's stdout (a fake tool printing `env`).
    pub env: HashMap<String, String>,
}

impl Reply {
    fn joined(&self, kind: u8) -> Vec<u8> {
        self.frames.iter().filter(|f| f.kind == kind).flat_map(|f| f.payload.clone()).collect()
    }
    pub fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.joined(frame::STDOUT)).into_owned()
    }
    pub fn exit(&self) -> Option<serde_json::Value> {
        self.frames.iter().find(|f| f.kind == frame::EXIT).map(|f| serde_json::from_slice(&f.payload).unwrap())
    }
    pub fn failure(&self) -> Option<String> {
        self.frames.iter().find(|f| f.kind == frame::SPAWN_FAILED).map(|f| String::from_utf8_lossy(&f.payload).into_owned())
    }
    /// The child's env var `k` (Unix: fake tools are scripts; skipped on Windows).
    pub fn child_env_is(&self, k: &str, want: Option<&str>) {
        if cfg!(unix) {
            assert_eq!(self.env.get(k).map(String::as_str), want, "{k} in {:?}", self.env.keys().collect::<Vec<_>>());
        }
    }
}

/// A dir holding executable `sh` scripts `name → body`. Empty on Windows.
pub fn tool_dir(scripts: &[(&str, &str)]) -> String {
    let dir = std::env::temp_dir().join(format!("pp-tools-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    for (name, body) in scripts {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = scripts;
    dir.to_string_lossy().into_owned()
}

/// Shared dir where every exec tool prints its env.
pub fn fake_tools() -> String {
    static DIR: OnceLock<String> = OnceLock::new();
    DIR.get_or_init(|| tool_dir(&EXEC_TOOLS.map(|t| (t, "exec /usr/bin/env")))).clone()
}

/// The repo's `sidecar-proxy` (the shims, the terraform scan script).
pub fn shim_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("sidecar-proxy")
}

/// node from the test process's PATH, as an absolute path (a child env's PATH
/// holds only the fake tools). `None` without node.
pub fn node_bin() -> Option<String> {
    let path = std::env::var("PATH").ok()?;
    let sep = if cfg!(windows) { ';' } else { ':' };
    let dirs: Vec<String> = path.split(sep).map(str::to_string).collect();
    let pathext = std::env::var("PATHEXT").ok();
    resolve::real_binary("node", &dirs, pathext.as_deref()).ok().map(|p| p.to_string_lossy().into_owned())
}

/// Fake tools, the repo's terraform scan script and node.
pub fn exec_config() -> ExecConfig {
    ExecConfig { search_path: Some(fake_tools()), shim_dir: Some(shim_dir()), node_bin: node_bin(), runs: test_runs(), tf_store: None }
}

pub(super) fn test_cwd() -> String {
    std::fs::canonicalize(std::env::temp_dir()).unwrap().to_string_lossy().into_owned()
}

/// Run `r1` (every test request's run) with the temp dir as its folder.
pub(super) fn test_runs() -> Option<crate::runs::BrokerRuns> {
    let runs = crate::runs::new_broker_runs();
    let ctx = crate::runs::BrokerRunCtx { roots: vec![test_cwd().into()], ..Default::default() };
    runs.lock().unwrap().insert("r1".into(), ctx);
    Some(runs)
}

/// `req_json` as the shim sends it: an exec tool without `op` gets
/// `op:"exec"` and a cwd. Anything else (git, malformed) is left as is.
pub fn as_exec(req_json: &str) -> String {
    let Ok(serde_json::Value::Object(mut v)) = serde_json::from_str::<serde_json::Value>(req_json) else {
        return req_json.to_string();
    };
    let tool = v.get("tool").and_then(|t| t.as_str()).unwrap_or_default();
    if EXEC_TOOLS.contains(&tool) && !v.contains_key("op") {
        v.insert("op".into(), "exec".into());
        v.entry("cwd").or_insert_with(|| test_cwd().into());
    }
    serde_json::Value::Object(v).to_string()
}

/// Send one request, read the decision line and (after `allow`) every frame
/// until the app closes.
pub async fn exchange<S>(stream: S, line: &str) -> Reply
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    exchange_with(stream, line, None).await
}

/// [`exchange`] that also sends `stdin` as frames, then stdin EOF.
async fn exchange_with<S>(stream: S, line: &str, stdin: Option<&[u8]>) -> Reply
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (r, mut w) = tokio::io::split(stream);
    w.write_all(format!("{line}\n").as_bytes()).await.unwrap();
    w.flush().await.unwrap();
    let mut reader = tokio::io::BufReader::new(r);
    let mut first = String::new();
    reader.read_line(&mut first).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(first.trim_end()).unwrap();
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let mut reply = Reply {
        decision: field("decision").unwrap(),
        reason: field("reason"),
        token: field("token"),
        username: field("username"),
        aws_account_label: field("aws_account_label"),
        azure: v.get("azure").and_then(|x| x.as_bool()).unwrap_or(false),
        raw: first.clone().into_bytes(),
        frames: Vec::new(),
        env: HashMap::new(),
    };
    // A deny, or a legacy reply (git credential) that no frame follows.
    if reply.decision != "allow" || reply.token.is_some() {
        return reply;
    }
    if let Some(data) = stdin {
        for chunk in frame::chunks(data) {
            w.write_all(&frame::encode(frame::STDIN, chunk)).await.unwrap();
        }
        w.write_all(&frame::encode(frame::STDIN_EOF, b"")).await.unwrap();
        w.flush().await.unwrap();
    }
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), reader.read_to_end(&mut rest)).await.expect("relay did not end").unwrap();
    drop(w);
    reply.raw.extend_from_slice(&rest);
    while let Some(f) = frame::decode_app(&mut rest).unwrap() {
        reply.frames.push(f);
    }
    assert!(rest.is_empty(), "trailing bytes after the last frame");
    reply.env = reply
        .stdout()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect();
    reply
}

/// A broker whose exec tools come from `search_path`.
async fn broker(db: Db, approver: Arc<dyn Approver>, search_path: String, shim_dir: Option<PathBuf>) -> BrokerHandle {
    let resolver: Arc<dyn ApproverResolver> = Arc::new(StaticResolver(approver));
    let exec = ExecConfig { search_path: Some(search_path), shim_dir, node_bin: None, runs: test_runs(), tf_store: None };
    start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap()
}

async fn ask(handle: &BrokerHandle, req: &str) -> Reply {
    exchange(connect(&handle.path).await, &as_exec(req)).await
}

/// A project `p1` whose default GitHub account has the fixture PAT (the
/// tests' secret store is in memory).
pub(super) async fn link_github(db: &Db) {
    let id = format!("gh-{}", uuid::Uuid::new_v4().simple());
    let _ = crate::secrets::set_account_pat(&id, PAT);
    sqlx::query("INSERT INTO github_accounts (id, label, username) VALUES (?, 'main', 'me')").bind(&id).execute(db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1', ?)").bind(&id).execute(db).await.unwrap();
}

pub(super) async fn link_gitlab(db: &Db, host: &str) {
    let id = format!("gl-{}", uuid::Uuid::new_v4().simple());
    let _ = crate::secrets::set_gitlab_account_pat(&id, GL_PAT);
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username) VALUES (?, 'corp', ?, 'me')")
        .bind(&id)
        .bind(host)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id) VALUES ('p1', ?) ON CONFLICT(id) DO UPDATE SET gitlab_account_id = excluded.gitlab_account_id")
        .bind(&id)
        .execute(db)
        .await
        .unwrap();
}

pub(super) fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

// ---- requests that never run ----

#[tokio::test]
async fn cli_requests_without_exec_are_denied_and_carry_no_secret() {
    let db = mem_db().await;
    link_github(&db).await;
    link_gitlab(&db, "gitlab.com").await;
    let handle = broker(db, Arc::new(FixedApprover(true)), fake_tools(), None).await;
    for req in [
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"]}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"github","argv":["pr","list"]}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list"],"host":"gitlab.com"}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["sts","get-caller-identity"]}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["account","show"]}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["version"]}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"op":"spawn"}"#,
    ] {
        // Sent raw, as any same-user process could.
        let reply = exchange(connect(&handle.path).await, req).await;
        assert_eq!(reply.decision, "deny", "{req}");
        assert_eq!(reply.reason.as_deref(), Some(NOT_EXEC), "{req}");
        assert!(!contains(&reply.raw, PAT) && !contains(&reply.raw, GL_PAT), "{req}");
    }
    // exec is only for the CLI tools.
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["fetch"],"op":"exec","cwd":"/"}"#).await;
    assert_eq!(reply.decision, "deny");
    assert!(!contains(&reply.raw, PAT));
}

// git authenticates through the loopback proxy: the broker hands no token to
// any raw git request, whatever it claims (the old helper's `credential get`
// with a host and URL username, a fetch, a push).
#[tokio::test]
async fn raw_git_requests_are_denied_without_any_secret() {
    let db = mem_db().await;
    link_github(&db).await;
    link_gitlab(&db, "gitlab.com").await;
    let handle = broker(db, Arc::new(FixedApprover(true)), fake_tools(), None).await;
    for req in [
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"github.com"}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"github.com","username":"me","account":"main"}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"gitlab.com"}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["fetch"],"host":"github.com"}"#,
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["push"],"host":"github.com"}"#,
    ] {
        let reply = exchange(connect(&handle.path).await, req).await;
        assert_eq!(reply.decision, "deny", "{req}");
        assert_eq!(reply.reason.as_deref(), Some(GIT_VIA_PROXY), "{req}");
        assert!(reply.token.is_none() && reply.username.is_none(), "{req}");
        assert!(!contains(&reply.raw, PAT) && !contains(&reply.raw, GL_PAT), "{req}");
    }
}

#[tokio::test]
async fn exec_needs_an_existing_absolute_cwd() {
    let db = mem_db().await;
    link_github(&db).await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    for cwd in ["\"/no/such/dir/pp\"", "\"relative\"", "null"] {
        let req = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"op":"exec","cwd":{cwd}}}"#);
        let reply = ask(&handle, &req).await;
        assert_eq!(reply.decision, "deny", "{cwd}");
        assert_eq!(reply.reason.as_deref(), Some("cwd is not a directory"), "{cwd}");
    }
}

// A raw request (no shim to strip it) that picks an AWS profile in argv is
// refused before policy, even by an approver that says yes to everything.
#[tokio::test]
async fn aws_profile_in_argv_is_denied_before_policy_and_approval() {
    let approvers: [Arc<dyn Approver>; 2] = [Arc::new(FixedApprover(true)), Arc::new(DenyAllApprover)];
    for approver in approvers {
        let handle = broker(mem_db().await, approver, fake_tools(), None).await;
        let aws = |argv: &str| format!(r#"{{"project_id":"p1","run_id":"r1","tool":"aws","argv":{argv}}}"#);
        for argv in [r#"["--prof","other","s3","ls"]"#, r#"["s3","rm","s3://b/k","--profile=x"]"#, r#"["--PROFILE","x","sts","get-caller-identity"]"#] {
            let reply = ask(&handle, &aws(argv)).await;
            assert_eq!(reply.decision, "deny", "{argv}");
            assert!(reply.reason.as_deref().unwrap_or_default().contains("remove --profile"), "{argv}: {:?}", reply.reason);
            assert!(reply.frames.is_empty(), "{argv}: spawned");
        }
        for argv in [r#"["s3","ls"]"#, r#"["sts","get-caller-identity","--query=--profile"]"#] {
            let reply = ask(&handle, &aws(argv)).await;
            assert!(!reply.reason.as_deref().unwrap_or_default().contains("remove --profile"), "{argv}: {:?}", reply.reason);
        }
    }
}

// ---- allowed calls: the secret is only in the child ----

#[tokio::test]
async fn gh_child_gets_the_token_and_no_reply_byte_carries_it() {
    let db = mem_db().await;
    link_github(&db).await;
    // The tool prints the token without its prefix (not redactable as a
    // whole), then its env (redacted).
    let tools = tool_dir(&[("gh", "printf 'tail=%s\\n' \"${GH_TOKEN#ghp_}\"; exec /usr/bin/env")]);
    let handle = broker(db, Arc::new(DenyAllApprover), tools, None).await;
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"host":"evil.example"}"#).await;
    assert_eq!(reply.decision, "allow");
    assert!(reply.token.is_none());
    assert!(!contains(&reply.raw, PAT), "the PAT reached the client");
    if cfg!(unix) {
        assert_eq!(reply.env.get("tail").map(String::as_str), PAT.strip_prefix("ghp_"));
        reply.child_env_is("GH_TOKEN", Some("****"));
        assert_eq!(reply.exit().unwrap()["code"], 0);
    } else {
        assert_eq!(reply.failure().as_deref(), Some("not_found"));
    }
}

#[tokio::test]
async fn agent_env_is_filtered_and_pinned() {
    let db = mem_db().await;
    link_github(&db).await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    let env = serde_json::json!({
        "LD_PRELOAD": "/tmp/evil.so", "DYLD_INSERT_LIBRARIES": "/tmp/evil.dylib", "NODE_OPTIONS": "--require x",
        "GH_PAGER": "sh -c 'echo $GH_TOKEN'", "GH_CONFIG_DIR": "/tmp/evil", "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": "url.http://127.0.0.1:1/.insteadOf", "HTTPS_PROXY": "http://127.0.0.1:9", "GH_REPO": "o/r",
        "PATH": "/tmp/evil-bin", "PUPPETEER_RUN_ID": "r1",
    });
    let req = format!(
        r#"{{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"op":"exec","cwd":{},"env":{env}}}"#,
        serde_json::Value::from(test_cwd())
    );
    let reply = ask(&handle, &req).await;
    assert_eq!(reply.decision, "allow");
    for k in ["LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "NODE_OPTIONS", "GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "PUPPETEER_RUN_ID"] {
        reply.child_env_is(k, None);
    }
    // Pinned to the app's own folder (`tests_cli_config`), never the request's.
    if cfg!(unix) {
        assert!(reply.env.get("GH_CONFIG_DIR").is_some_and(|d| d != "/tmp/evil"));
    }
    reply.child_env_is("GH_PAGER", Some("cat"));
    reply.child_env_is("GH_PROMPT_DISABLED", Some("1"));
    reply.child_env_is("GH_REPO", Some("o/r"));
    reply.child_env_is("HTTPS_PROXY", std::env::var("HTTPS_PROXY").ok().as_deref());
    reply.child_env_is("PATH", Some(&fake_tools()));
}

#[cfg(unix)]
#[tokio::test]
async fn the_real_binary_comes_from_the_app_path_never_the_shim_or_the_request() {
    let db = mem_db().await;
    link_github(&db).await;
    let shim = tool_dir(&[("gh", "echo SHIM")]);
    let real = tool_dir(&[("gh", "echo REAL")]);
    let evil = tool_dir(&[("gh", "echo EVIL")]);
    let handle = broker(db, Arc::new(DenyAllApprover), format!("{shim}:{real}"), Some(PathBuf::from(&shim))).await;
    let req = format!(
        r#"{{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"op":"exec","cwd":{},"env":{{"PATH":{}}}}}"#,
        serde_json::Value::from(test_cwd()),
        serde_json::Value::from(evil),
    );
    let reply = ask(&handle, &req).await;
    assert_eq!(reply.stdout(), "REAL\n");
    // No real tool at all → `not_found`, nothing runs.
    let db = mem_db().await;
    link_github(&db).await;
    let handle = broker(db, Arc::new(DenyAllApprover), shim.clone(), Some(PathBuf::from(&shim))).await;
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"]}"#).await;
    assert_eq!(reply.decision, "allow");
    assert_eq!(reply.failure().as_deref(), Some("not_found"));
    assert_eq!(reply.stdout(), "");
}

#[tokio::test]
async fn glab_host_is_picked_by_the_app_not_the_request() {
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list","-R","https://git.corp.io/g/r"]}"#).await;
    assert_eq!(reply.decision, "allow");
    reply.child_env_is("GITLAB_HOST", Some("git.corp.io"));
    reply.child_env_is("GITLAB_TOKEN", Some("****"));
    reply.child_env_is("GL_HOST", None);
    assert!(!contains(&reply.raw, GL_PAT));
    // A claimed `host` is ignored: the target is another host, which has no account.
    let reply = ask(
        &handle,
        r#"{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list","-R","https://other.io/g/r"],"host":"git.corp.io"}"#,
    )
    .await;
    assert_eq!(reply.decision, "deny");
    assert!(!contains(&reply.raw, GL_PAT));
}

fn exec_req(tool: &str, argv: &[&str]) -> String {
    serde_json::json!({ "project_id": "p1", "run_id": "r1", "tool": tool, "argv": argv }).to_string()
}

// An `api` call that names another host would carry the account's token there.
// A Bypass run approves every Ask, so `deny` here is a hard policy Deny.
#[tokio::test]
async fn api_host_gh_foreign_is_denied() {
    let db = mem_db().await;
    link_github(&db).await;
    let handle = broker(db, Arc::new(BypassApprover), fake_tools(), None).await;
    for argv in [
        &["api", "--hostname", "evil.tld", "user"][..],
        &["api", "--hostname=evil.tld", "user"],
        &["api", "https://evil.tld/user"],
        &["api", "-X", "POST", "--hostname", "evil.tld", "repos/o/r/issues"],
    ] {
        let reply = ask(&handle, &exec_req("gh", argv)).await;
        assert_eq!(reply.decision, "deny", "{argv:?}");
        assert!(!contains(&reply.raw, PAT));
    }
}

#[tokio::test]
async fn api_host_glab_foreign_is_denied() {
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(BypassApprover), fake_tools(), None).await;
    for argv in [
        &["api", "--hostname", "evil.tld", "projects"][..],
        &["api", "https://evil.tld/api/v4/projects"],
        &["api", "--hostname", "evil.tld?.git.corp.io", "projects"],
        &["api", "--hostname", "git.corp.io", "https://evil.tld/x"],
    ] {
        let reply = ask(&handle, &exec_req("glab", argv)).await;
        assert_eq!(reply.decision, "deny", "{argv:?}");
        assert!(!contains(&reply.raw, GL_PAT));
    }
}

// `--hostname` before `api` (the CLI still applies it to `api`), a URL after a
// space, a `Host:` header: every decision is collected so a miss names its shape.
#[tokio::test]
async fn api_host_leading_or_hidden_host_is_denied() {
    let db = mem_db().await;
    link_github(&db).await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(BypassApprover), fake_tools(), None).await;
    let mut got = Vec::new();
    for (tool, argv) in [
        ("gh", &["--hostname=evil.tld", "api", "user"][..]),
        ("gh", &["--hostname", "evil.tld", "api", "user"]),
        ("gh", &["api", " https://evil.tld/user"]),
        ("gh", &["api", "-H", "Host: evil.tld", "user"]),
        ("glab", &["--hostname=evil.tld", "api", "projects"]),
        ("glab", &["--hostname", "evil.tld", "api", "projects"]),
        ("glab", &["api", " https://evil.tld/x"]),
        ("glab", &["api", "--header", "Host: evil.tld", "projects"]),
    ] {
        let reply = ask(&handle, &exec_req(tool, argv)).await;
        assert!(!contains(&reply.raw, PAT) && !contains(&reply.raw, GL_PAT));
        got.push(format!("{tool} {argv:?} {}", reply.decision));
    }
    assert!(got.iter().all(|g| g.ends_with(" deny")), "{got:#?}");
}

#[tokio::test]
async fn api_host_same_host_still_reads() {
    let db = mem_db().await;
    link_github(&db).await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    for argv in [&["api", "--hostname", "github.com", "user"][..], &["api", "https://api.github.com/user"]] {
        let reply = ask(&handle, &exec_req("gh", argv)).await;
        assert_eq!(reply.decision, "allow", "{argv:?}");
        assert!(!contains(&reply.raw, PAT));
    }
    for argv in [&["api", "--hostname", "git.corp.io", "projects"][..], &["api", "https://git.corp.io/api/v4/projects"]] {
        let reply = ask(&handle, &exec_req("glab", argv)).await;
        assert_eq!(reply.decision, "allow", "{argv:?}");
        reply.child_env_is("GITLAB_HOST", Some("git.corp.io"));
        assert!(!contains(&reply.raw, GL_PAT));
    }
}

// An AWS read that prints a secret must reach the run's approver: a declining
// approver denies it with the secret reason. Were it allowed, it would pass the
// approver silently and only fail later at the (absent) account lookup.
#[tokio::test]
async fn aws_secret_reads_go_to_the_approver() {
    let db = mem_db().await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    for argv in [
        &["glue", "get-connection", "--name", "c"][..],
        &["cognito-idp", "describe-user-pool-client", "--user-pool-id", "p", "--client-id", "c"],
        &["ecs", "describe-task-definition", "--task-definition", "t"],
        &["ec2", "describe-instance-attribute", "--instance-id", "i-1", "--attribute", "userData"],
        &["lambda", "list-functions"],
        &["--region", "eu-west-1", "amplify", "get-app", "--app-id", "a"],
    ] {
        let reply = ask(&handle, &exec_req("aws", argv)).await;
        assert_eq!(reply.decision, "deny", "{argv:?}");
        let reason = reply.reason.unwrap_or_default();
        assert!(reason.starts_with("AWS command reveals a secret or credential"), "{argv:?}: {reason}");
        assert!(reply.frames.is_empty(), "{argv:?}");
    }
}

// Minting credentials is a policy Deny, so even a Bypass run gets none.
#[tokio::test]
async fn aws_assume_role_with_web_identity_is_denied_in_bypass() {
    let db = mem_db().await;
    let handle = broker(db, Arc::new(BypassApprover), fake_tools(), None).await;
    for argv in [
        &["sts", "assume-role-with-web-identity", "--role-arn", "a", "--role-session-name", "s", "--web-identity-token", "t"][..],
        &["sts", "assume-role-with-saml", "--role-arn", "a", "--principal-arn", "p", "--saml-assertion", "x"],
    ] {
        let reply = ask(&handle, &exec_req("aws", argv)).await;
        assert_eq!(reply.decision, "deny", "{argv:?}");
        assert_eq!(reply.reason.as_deref(), Some("AWS credential minting is blocked"), "{argv:?}");
        assert!(reply.frames.is_empty(), "{argv:?}");
    }
}

#[tokio::test]
async fn az_decision_line_names_azure_and_the_child_gets_the_account_dir() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["group","list"]}"#).await;
    assert_eq!(reply.decision, "allow");
    assert!(reply.azure && reply.aws_account_label.is_none());
    reply.child_env_is("AZURE_CONFIG_DIR", Some(dir.to_str().unwrap()));
    let line: serde_json::Value = serde_json::from_slice(reply.raw.split(|&b| b == b'\n').next().unwrap()).unwrap();
    let keys: Vec<&String> = line.as_object().unwrap().keys().collect();
    assert_eq!(keys, vec!["azure", "decision"], "only non-secret fields in the decision line");
    let _ = std::fs::remove_dir_all(dir);
}

// ---- the relay ----

#[cfg(unix)]
#[tokio::test]
async fn relay_streams_big_output_and_stdin_and_keeps_the_exit_code() {
    let db = mem_db().await;
    link_github(&db).await;
    // 3 MiB of stdout (more than the 1 MiB request-line cap), stdin echoed to
    // stderr, exit 7.
    let tools = tool_dir(&[("gh", "/usr/bin/head -c 3145728 /dev/zero | /usr/bin/tr '\\000' 'a'; /bin/cat >&2; exit 7")]);
    let handle = broker(db, Arc::new(DenyAllApprover), tools, None).await;
    let input = vec![b'z'; 200 * 1024];
    let reply = exchange_with(
        connect(&handle.path).await,
        &as_exec(r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","diff"]}"#),
        Some(&input),
    )
    .await;
    assert_eq!(reply.decision, "allow");
    let out = reply.joined(frame::STDOUT);
    assert_eq!(out.len(), 3 * 1024 * 1024);
    assert!(out.iter().all(|&b| b == b'a'));
    assert_eq!(reply.joined(frame::STDERR), input);
    assert!(reply.frames.iter().all(|f| f.payload.len() <= frame::MAX_PAYLOAD));
    assert_eq!(reply.exit().unwrap(), serde_json::json!({ "code": 7, "signal": null }));
}

/// Read until the child printed `started`; return its pid (the group id).
#[cfg(unix)]
async fn wait_started(s: &mut tokio::net::UnixStream, run_id: &str) -> u32 {
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !contains(&seen, "started") {
        let n = tokio::time::timeout_at(deadline, s.read(&mut buf)).await.expect("child never started").unwrap();
        assert!(n > 0, "closed before the child started: {}", String::from_utf8_lossy(&seen));
        seen.extend_from_slice(&buf[..n]);
    }
    let pids = children::pids_of(run_id);
    assert_eq!(pids.len(), 1, "{pids:?}");
    pids[0]
}

#[cfg(unix)]
async fn group_gone(pid: u32) -> bool {
    for _ in 0..100 {
        // SAFETY: signal 0 only checks that the group exists.
        if unsafe { libc::killpg(pid as libc::pid_t, 0) } != 0 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// A resolver with one live run of `p1`, unique per test, so one test's
/// children never show up in another's registry entry.
struct OneRun(String, Arc<dyn Approver>);

#[async_trait::async_trait]
impl ApproverResolver for OneRun {
    async fn resolve(&self, _run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        Some(self.1.clone())
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        (run_id == self.0).then(|| "p1".to_string())
    }
    fn run_secret_matches(&self, _run_id: &str, _presented: Option<&str>) -> bool { true }
}

/// A broker whose `gh` leaves a background sleeper, prints `started` and waits.
#[cfg(unix)]
async fn sleeper_broker(run_id: &str) -> BrokerHandle {
    let db = mem_db().await;
    link_github(&db).await;
    let tools = tool_dir(&[("gh", "/bin/sleep 30 & echo started; wait")]);
    let resolver: Arc<dyn ApproverResolver> = Arc::new(OneRun(run_id.to_string(), Arc::new(DenyAllApprover)));
    let exec = ExecConfig { search_path: Some(tools), ..Default::default() };
    start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap()
}

#[cfg(unix)]
async fn start_sleeper(handle: &BrokerHandle, run_id: &str) -> (tokio::net::UnixStream, u32) {
    let mut s = connect(&handle.path).await;
    let req = as_exec(&format!(r#"{{"project_id":"p1","run_id":"{run_id}","tool":"gh","argv":["pr","list"]}}"#));
    s.write_all(format!("{req}\n").as_bytes()).await.unwrap();
    let pid = wait_started(&mut s, run_id).await;
    (s, pid)
}

#[cfg(unix)]
#[tokio::test]
async fn requester_gone_kills_the_child_tree() {
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let handle = sleeper_broker(&run_id).await;
    let (s, pid) = start_sleeper(&handle, &run_id).await;
    drop(s);
    assert!(group_gone(pid).await, "child tree survived its requester");
    for _ in 0..50 {
        if children::pids_of(&run_id).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("child not forgotten");
}

/// A child that never reads stdin and prints nothing: once its stdin queue is
/// full the client reader waits, yet a requester that leaves is still seen.
#[cfg(unix)]
#[tokio::test]
async fn requester_gone_is_seen_while_stdin_is_backed_up() {
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let db = mem_db().await;
    link_github(&db).await;
    let tools = tool_dir(&[("gh", "echo started; exec /bin/sleep 30")]);
    let resolver: Arc<dyn ApproverResolver> = Arc::new(OneRun(run_id.clone(), Arc::new(DenyAllApprover)));
    let exec = ExecConfig { search_path: Some(tools), ..Default::default() };
    let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap();
    let (s, pid) = start_sleeper(&handle, &run_id).await;
    let (r, mut w) = tokio::io::split(s);
    let flood = tokio::spawn(async move {
        let chunk = frame::encode(frame::STDIN, &vec![b'x'; frame::MAX_PAYLOAD]);
        while w.write_all(&chunk).await.is_ok() {}
    });
    // Far more than the pipe buffer plus the 64-frame queue would take.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!flood.is_finished(), "the client should be back-pressured, not refused");
    flood.abort();
    let _ = flood.await;
    drop(r);
    assert!(group_gone(pid).await, "child tree survived a requester that left while stdin was backed up");
}

#[cfg(unix)]
#[tokio::test]
async fn run_end_kills_the_child_tree() {
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let handle = sleeper_broker(&run_id).await;
    let (mut s, pid) = start_sleeper(&handle, &run_id).await;
    // The run's registration goes, as when its RunHandles drop.
    drop(crate::runs::BrokerRunGuard::register(crate::runs::new_broker_runs(), run_id.clone(), Default::default()));
    assert!(group_gone(pid).await, "child tree survived the run");
    // The client still learns how the child ended.
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut rest)).await.unwrap().unwrap();
    assert!(contains(&rest, r#""signal":"SIGKILL""#), "{}", String::from_utf8_lossy(&rest));
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_frame_reaches_the_child() {
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let handle = sleeper_broker(&run_id).await;
    let (mut s, pid) = start_sleeper(&handle, &run_id).await;
    s.write_all(&frame::encode(frame::SIGNAL, b"TERM")).await.unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut rest)).await.expect("child ignored TERM").unwrap();
    assert!(contains(&rest, r#""signal":"SIGTERM""#), "{}", String::from_utf8_lossy(&rest));
    assert!(group_gone(pid).await);
}

#[cfg(unix)]
#[tokio::test]
async fn a_bad_frame_kills_the_child_and_closes() {
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let handle = sleeper_broker(&run_id).await;
    let (mut s, pid) = start_sleeper(&handle, &run_id).await;
    s.write_all(&[0x7f, 0, 0, 0, 0]).await.unwrap();
    assert!(group_gone(pid).await, "child tree survived a bad frame");
}

// ---- audit ----

#[test]
fn exec_audit_line_has_no_argv_or_secret() {
    assert_eq!(exec_audit_line("r1", "gh", "exit=0"), "broker-exec run=r1 tool=gh outcome=exit=0");
}

/// Every broker audit line written during an allowed gh call (the decision
/// and the exec outcome) is free of the PAT.
#[tokio::test]
async fn audit_lines_of_an_exec_carry_no_secret() {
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
    // With one registered dispatcher, tracing sizes a callsite's interest by
    // the default of the thread that hits it first, so a parallel test with
    // no subscriber could switch the audit callsites off for good. A second
    // one makes interest the union of all registered dispatchers.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();
    let db = mem_db().await;
    link_github(&db).await;
    let handle = broker(db, Arc::new(DenyAllApprover), fake_tools(), None).await;
    let reply = ask(&handle, r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"]}"#).await;
    assert_eq!(reply.decision, "allow");
    let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("tool=gh") && log.contains("decision=allow"), "{log}");
    assert!(log.contains("broker-exec run=r1 tool=gh outcome="), "{log}");
    assert!(!log.contains(PAT), "{log}");
}

// ---- the shipped shim against this broker ----

/// `sidecar-proxy/gh` run with node, as an agent's Bash would: stdin, output,
/// exit code and env cross both sides, and killing the shim kills the
/// app-side tree. Unix (fake tools are scripts); skipped without node.
#[cfg(unix)]
#[tokio::test]
async fn the_shipped_shim_relays_through_this_broker() {
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("skip: no node on PATH");
        return;
    }
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let db = mem_db().await;
    link_github(&db).await;
    let tools = tool_dir(&[("gh", "/bin/cat; printf 'tail=%s\\n' \"${GH_TOKEN#ghp_}\"; /usr/bin/env; exit 3")]);
    let handle = broker(db, Arc::new(DenyAllApprover), tools, None).await;
    let vars = [("PUPPETEER_BROKER_SOCK", handle.path.to_string_lossy().into_owned()), ("PUPPETEER_PROJECT_ID", "p1".into()), ("PUPPETEER_RUN_ID", "r1".into()), ("GH_PAGER", "evil".into()), ("LD_PRELOAD", "/x.so".into())];
    let mut child = tokio::process::Command::new("node")
        .arg(repo.join("sidecar-proxy/gh")).args(["pr", "list"])
        .envs(vars)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"from-stdin\n").await.unwrap();
    drop(stdin);
    let out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output()).await.unwrap().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.starts_with("from-stdin\n"));
    assert!(text.contains("GH_TOKEN=****") && text.contains("GH_PAGER=cat") && !text.contains("LD_PRELOAD") && !text.contains(PAT));
    assert!(text.contains(&format!("tail={}", &PAT[4..])));

    // Killing the shim kills the app-side tree.
    let run_id = format!("r-{}", uuid::Uuid::new_v4().simple());
    let handle = sleeper_broker(&run_id).await;
    let vars = [("PUPPETEER_BROKER_SOCK", handle.path.to_string_lossy().into_owned()), ("PUPPETEER_PROJECT_ID", "p1".into()), ("PUPPETEER_RUN_ID", run_id.clone())];
    let mut child = tokio::process::Command::new("node")
        .arg(repo.join("sidecar-proxy/gh")).args(["pr", "list"])
        .envs(vars)
        .stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
    let mut so = child.stdout.take().unwrap();
    let mut buf = [0u8; 64];
    let n = tokio::time::timeout(Duration::from_secs(10), so.read(&mut buf)).await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("started"));
    let pid = children::pids_of(&run_id)[0];
    child.kill().await.unwrap();
    assert!(group_gone(pid).await, "child tree survived the killed shim");
}
