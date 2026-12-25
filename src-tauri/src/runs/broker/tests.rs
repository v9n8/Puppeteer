use super::approver::{Approver, BypassApprover, DenyAllApprover, FixedApprover};
use super::*;
use sqlx::sqlite::SqlitePoolOptions;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A client connection to a test broker, as the shim makes it.
#[cfg(unix)]
pub(super) async fn connect(path: &std::path::Path) -> tokio::net::UnixStream {
    tokio::net::UnixStream::connect(path).await.unwrap()
}

#[cfg(windows)]
pub(super) async fn connect(path: &std::path::Path) -> tokio::net::windows::named_pipe::NamedPipeClient {
    tokio::net::windows::named_pipe::ClientOptions::new().open(path).unwrap()
}

/// Test resolver: always returns the same approver regardless of `run_id`,
/// so the existing round-trip tests exercise the approver branch directly.
/// Their requests come from run `r1`, live in project `p1`.
pub(super) struct StaticResolver(pub(super) Arc<dyn Approver>);

#[async_trait]
impl ApproverResolver for StaticResolver {
    async fn resolve(&self, _run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        Some(self.0.clone())
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        (run_id == "r1").then(|| "p1".to_string())
    }
    fn run_secret_matches(&self, _run_id: &str, _presented: Option<&str>) -> bool { true }
}

pub(super) async fn mem_db() -> Db {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE projects (id TEXT PRIMARY KEY, github_account_id TEXT, github_reviewer_account_id TEXT, gitlab_account_id TEXT, aws_account_id TEXT, azure_account_id TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE runs (id TEXT PRIMARY KEY, project_id TEXT, type TEXT, github_account_id TEXT, conductor_run_id TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE github_accounts (id TEXT PRIMARY KEY, label TEXT, username TEXT, email TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE gitlab_accounts (id TEXT PRIMARY KEY, label TEXT, host TEXT, username TEXT, email TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    for t in ["project_github_accounts", "project_gitlab_accounts", "project_aws_accounts", "project_azure_accounts"] {
        sqlx::query(&format!("CREATE TABLE {t} (project_id TEXT, account_id TEXT, created_at TEXT)"))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "CREATE TABLE aws_accounts (id TEXT PRIMARY KEY, label TEXT, auth_method TEXT, account_id TEXT, arn TEXT, region TEXT, access_key_id TEXT, profile_name TEXT)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE azure_accounts (id TEXT PRIMARY KEY, label TEXT, tenant TEXT, tenant_id TEXT, subscription_id TEXT, subscription_name TEXT, user_name TEXT)",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Both cloud switches on (fresh-install default is off), so the cloud
    // tests below exercise the broker past its feature gate.
    sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    for id in [AWS_FEATURE, AZURE_FEATURE] {
        set_switch(&pool, id, true).await;
    }
    pool
}

async fn set_switch(db: &Db, id: &str, on: bool) {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(format!("{}{id}", crate::features::PREFIX))
        .bind(on.to_string())
        .execute(db)
        .await
        .unwrap();
}

/// Unique socket label for a test broker. Short on purpose: macOS caps a Unix
/// socket path at 103 bytes, and `$TMPDIR/puppeteer-broker/<uuid>.sock` is over it.
pub(super) fn test_socket_label() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// A CLI request without `op` gets `op:"exec"` and a cwd, as the shim sends.
/// On `allow`, the fake tool (`exec::tests::fake_tools`, a script printing
/// `env`) runs; `env` holds what it printed (empty on Windows).
async fn round_trip(db: Db, approver: Arc<dyn Approver>, req_json: &str) -> exec::tests::Reply {
    let resolver: Arc<dyn ApproverResolver> = Arc::new(StaticResolver(approver));
    let exec = exec::tests::exec_config();
    let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap();
    exec::tests::exchange(connect(&handle.path).await, &exec::tests::as_exec(req_json)).await
}

/// Register a test Azure account root (process-wide, first call wins) and
/// return it.
fn test_azure_root() -> std::path::PathBuf {
    crate::azure_sandbox::init_accounts_root(
        &std::env::temp_dir().join("puppeteer-broker-test-app"),
    );
    crate::azure_sandbox::registered_accounts_root()
        .unwrap()
        .to_path_buf()
}

/// Insert an Azure account linked to `project_id`; when `logged_in`, write a
/// signed-in `azureProfile.json` into its config dir. Returns the dir.
pub(super) async fn link_azure(db: &Db, project_id: &str, logged_in: bool) -> std::path::PathBuf {
    let account_id = uuid::Uuid::new_v4().to_string();
    let dir = test_azure_root().join(&account_id);
    let _ = std::fs::remove_dir_all(&dir);
    if logged_in {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("azureProfile.json"),
            b"\xEF\xBB\xBF{\"subscriptions\": [{\"id\": \"sub-1\"}]}",
        )
        .unwrap();
    }
    sqlx::query("INSERT INTO azure_accounts (id, label, tenant_id, subscription_id, subscription_name) VALUES (?, 'Az', 'ten-1', 'sub-1', 'Dev')")
        .bind(&account_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, azure_account_id) VALUES (?, ?) ON CONFLICT(id) DO UPDATE SET azure_account_id = excluded.azure_account_id")
        .bind(project_id)
        .bind(&account_id)
        .execute(db)
        .await
        .unwrap();
    dir
}

#[tokio::test]
async fn round_trip_az_no_account_is_deny() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["account","show"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.reason.unwrap().contains("no Azure account linked"));
}

#[tokio::test]
async fn round_trip_az_not_logged_in_is_login_required() {
    let db = mem_db().await;
    link_azure(&db, "p1", false).await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["group","list"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp
        .reason
        .unwrap()
        .starts_with(token::AZURE_LOGIN_REQUIRED));
}

#[tokio::test]
async fn round_trip_az_allow_returns_account_dir() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["vm","list","--resource-group","show"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "allow");
    assert!(resp.azure && resp.token.is_none());
    resp.child_env_is("AZURE_CONFIG_DIR", Some(dir.to_str().unwrap()));
    resp.child_env_is("ARM_TENANT_ID", None);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_az_policy_deny_before_resolve() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(true)),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["account","get-access-token"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_az_other_subscription_asks() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    // Different subscription → Ask; the approver rejects → deny.
    let resp = round_trip(
        db.clone(),
        Arc::new(FixedApprover(false)),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["vm","list","--subscription","other-sub"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.reason.unwrap().contains("other-sub"));
    // Same subscription by id (case-insensitive) or by name → plain Allow,
    // even with an approver that rejects everything.
    for argv in [r#"["vm","list","--subscription","SUB-1"]"#, r#"["vm","list","--subscription=dev"]"#] {
        let resp = round_trip(
            db.clone(),
            Arc::new(FixedApprover(false)),
            &format!(r#"{{"project_id":"p1","run_id":"r1","tool":"az","argv":{argv}}}"#),
        )
        .await;
        assert_eq!(resp.decision, "allow", "argv={argv}");
    }
    // Approved Ask proceeds and returns the account dir.
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(true)),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["vm","list","--subscription","other-sub"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "allow");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_terraform_azure_only_is_allow() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "allow");
    resp.child_env_is("AZURE_CONFIG_DIR", Some(dir.to_str().unwrap()));
    resp.child_env_is("ARM_SUBSCRIPTION_ID", Some("sub-1"));
    resp.child_env_is("AWS_ACCESS_KEY_ID", None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cloud_feature_off_table() {
    let aws = Some("feature_disabled: infra_access.aws".to_string());
    let azure = Some("feature_disabled: infra_access.azure".to_string());
    let both = Some("feature_disabled: infra_access.aws, infra_access.azure".to_string());
    for (tool, aws_on, azure_on, want) in [
        ("aws", true, true, None),
        ("aws", false, true, aws.clone()),
        ("az", true, true, None),
        ("az", true, false, azure.clone()),
        ("terraform", true, false, None),
        ("terraform", false, true, None),
        ("terraform", false, false, both),
        // Not a cloud tool: never gated here.
        ("gh", false, false, None),
    ] {
        assert_eq!(cloud_feature_off(tool, aws_on, azure_on), want, "{tool} aws={aws_on} azure={azure_on}");
    }
}

#[tokio::test]
async fn round_trip_az_feature_off_is_deny_even_when_signed_in() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    set_switch(&db, AZURE_FEATURE, false).await;
    // An approver that would allow anything: the gate must deny first.
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(true)),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["group","list"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert_eq!(resp.reason.as_deref(), Some("feature_disabled: infra_access.azure"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_aws_module_off_is_deny() {
    // The prop is on but its module is off: the prop is off.
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    set_switch(&db, "infra_access", false).await;
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(true)),
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["sts","get-caller-identity"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert_eq!(resp.reason.as_deref(), Some("feature_disabled: infra_access.aws"));
}

#[tokio::test]
async fn round_trip_terraform_skips_switched_off_cloud() {
    // Azure linked and signed in, but switched off; AWS on with no account →
    // terraform has nothing to run as.
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    set_switch(&db, AZURE_FEATURE, false).await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.reason.unwrap().contains("no AWS or Azure account linked"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_cloud_unreadable_switches_is_deny() {
    // No settings table: the switches cannot be read, so they count as off.
    let db = mem_db().await;
    sqlx::query("DROP TABLE settings").execute(&db).await.unwrap();
    let dir = link_azure(&db, "p1", true).await;
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(true)),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.reason.unwrap().starts_with("feature_disabled:"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_terraform_nothing_linked_is_deny() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
}

#[tokio::test]
async fn round_trip_terraform_azure_not_logged_in_is_deny() {
    let db = mem_db().await;
    link_azure(&db, "p1", false).await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp
        .reason
        .unwrap()
        .starts_with(token::AZURE_LOGIN_REQUIRED));
}

#[tokio::test]
async fn round_trip_deny_on_denylist() {
    let db = mem_db().await;
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["auth","token"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

// Bypass permissions answers the asks, never the denylist.
#[tokio::test]
async fn round_trip_bypass_still_denies_denylist() {
    let db = mem_db().await;
    let resp = round_trip(
        db,
        Arc::new(BypassApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["auth","token"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

#[tokio::test]
async fn round_trip_ask_auto_denied() {
    let db = mem_db().await;
    // gh pr create → Ask; FixedApprover(false) → deny (no token).
    let resp = round_trip(
        db,
        Arc::new(FixedApprover(false)),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","create"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

// The shim hangs up while its `Ask` is still waiting on the user (e.g. the
// Bash call running it timed out): the pending approval must be abandoned
// (its future dropped → prompt withdrawn), not left waiting for hours.
#[tokio::test]
async fn ask_is_abandoned_when_requester_disconnects() {
    struct Dropped(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    struct WaitForever(Arc<std::sync::atomic::AtomicBool>);
    #[async_trait]
    impl Approver for WaitForever {
        async fn approve(&self, _req: &BrokerRequest, _reason: &str) -> bool {
            let _flag = Dropped(self.0.clone());
            std::future::pending::<()>().await;
            true
        }
    }
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let db = mem_db().await;
    let resolver: Arc<dyn ApproverResolver> =
        Arc::new(StaticResolver(Arc::new(WaitForever(dropped.clone()))));
    let handle = start_broker(
        db,
        BrokerConfig {
            socket_label: test_socket_label(),
            resolver,
            app: None,
            exec: Default::default(),
        },
    )
    .await
    .unwrap();
    let mut stream = connect(&handle.path).await;
    stream
        .write_all(format!("{}\n", exec::tests::as_exec(r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","create"]}"#)).as_bytes())
        .await
        .unwrap();
    stream.flush().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        !dropped.load(std::sync::atomic::Ordering::SeqCst),
        "still waiting while connected"
    );
    drop(stream);
    for _ in 0..50 {
        if dropped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("approval was not abandoned after the requester disconnected");
}

/// Serve one in-memory connection; its client half is returned to write to.
fn serve_in_memory(approver: Arc<dyn Approver>, db: Db) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<Result<(), String>>) {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let resolver: Arc<dyn ApproverResolver> = Arc::new(StaticResolver(approver));
    let task = tokio::spawn(async move {
        let (r, w) = tokio::io::split(server);
        handle_connection(r, w, &db, resolver, None, &exec::ExecConfig::default()).await
    });
    (client, task)
}

#[tokio::test]
async fn an_endless_request_line_ends_the_connection() {
    let (mut client, task) = serve_in_memory(Arc::new(DenyAllApprover), mem_db().await);
    let chunk = vec![b'a'; 64 * 1024];
    let writer = tokio::spawn(async move {
        // Never a newline, never EOF: only a bound stops the buffering.
        while client.write_all(&chunk).await.is_ok() {}
    });
    let ended = tokio::time::timeout(std::time::Duration::from_secs(10), task).await;
    assert!(ended.expect("connection still buffering").unwrap().is_err());
    writer.abort();
}

#[tokio::test]
async fn requests_queued_behind_a_pending_ask_are_bounded() {
    struct WaitForever;
    #[async_trait]
    impl Approver for WaitForever {
        async fn approve(&self, _req: &BrokerRequest, _reason: &str) -> bool {
            std::future::pending::<bool>().await
        }
    }
    let (mut client, task) = serve_in_memory(Arc::new(WaitForever), mem_db().await);
    let ask = format!("{}\n", exec::tests::as_exec(r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","create"]}"#));
    for _ in 0..=MAX_QUEUED + 1 {
        client.write_all(ask.as_bytes()).await.unwrap();
    }
    let ended = tokio::time::timeout(std::time::Duration::from_secs(10), task).await;
    assert!(ended.expect("queue still growing").unwrap().is_err());
    drop(client);
}

#[tokio::test]
async fn round_trip_ask_no_live_run_is_deny() {
    // Resolver returns None (run ended / no run_id) → Ask must fail-closed
    // deny WITHOUT consulting any approver. This is the singleton-broker
    // guarantee: a write issued outside a live run is never auto-approved.
    struct NoneResolver;
    #[async_trait]
    impl ApproverResolver for NoneResolver {
        async fn resolve(&self, _run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
            None
        }
    }
    let db = mem_db().await;
    let socket_label = test_socket_label();
    let resolver: Arc<dyn ApproverResolver> = Arc::new(NoneResolver);
    let handle = start_broker(
        db,
        BrokerConfig {
            socket_label,
            resolver,
            app: None,
            exec: Default::default(),
        },
    )
    .await
    .unwrap();
    let (r, mut w) = tokio::io::split(connect(&handle.path).await);
    w.write_all(b"{\"project_id\":\"p1\",\"run_id\":\"r1\",\"tool\":\"gh\",\"argv\":[\"issue\",\"comment\"]}\n")
        .await
        .unwrap();
    w.flush().await.unwrap();
    let mut lines = BufReader::new(r).lines();
    let resp_line = lines.next_line().await.unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&resp_line).unwrap();
    assert_eq!(v["decision"].as_str().unwrap(), "deny");
    assert!(v.get("token").and_then(|x| x.as_str()).is_none());
}

/// One live run, `r1`, started in the given project.
struct LiveRun(&'static str);

#[async_trait]
impl ApproverResolver for LiveRun {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        (run_id == Some("r1")).then(|| Arc::new(DenyAllApprover) as Arc<dyn Approver>)
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        (run_id == "r1").then(|| self.0.to_string())
    }
    fn run_secret_matches(&self, _run_id: &str, _presented: Option<&str>) -> bool { true }
}

// Any same-user process can reach the socket and claim a project, so an
// allowed read is only served to a live run of that very project.
#[tokio::test]
async fn request_must_come_from_a_live_run_of_its_project() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let read = |extra: &str| {
        exec::tests::as_exec(&format!(r#"{{"project_id":"p1","tool":"az","argv":["vm","list"]{extra}}}"#))
    };
    for (resolver, extra, want) in [
        (LiveRun("p1"), "", "no live run for this request"),
        (LiveRun("p1"), r#","run_id":"r9""#, "no live run for this request"),
        (LiveRun("p2"), r#","run_id":"r1""#, "run does not belong to this project"),
    ] {
        let resp = process_line(&read(extra), &db, &resolver, None, &Default::default(), &mut None).await;
        assert_eq!(resp.decision, "deny", "{extra}");
        assert_eq!(resp.reason.as_deref(), Some(want), "{extra}");
    }
    let mut granted = None;
    let resp = process_line(&read(r#","run_id":"r1""#), &db, &LiveRun("p1"), None, &Default::default(), &mut granted).await;
    assert_eq!(resp.decision, "allow");
    assert!(resp.azure && granted.is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn round_trip_allow_but_no_token_is_deny() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    // gh pr list → Allow policy, but no account linked → fail-closed deny.
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

#[tokio::test]
async fn round_trip_linked_account_without_pat_names_the_cause() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO github_accounts (id, label) VALUES ('gh1','work')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    // Linked, but the test env holds no PAT for `gh1`: the deny says so
    // instead of "no account linked".
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
    let reason = resp.reason.unwrap_or_default();
    assert!(reason.starts_with(token::GIT_TOKEN_UNAVAILABLE), "{reason}");
}

#[tokio::test]
async fn round_trip_aws_profile_unresolvable_is_deny() {
    // A `profile` account now mints fresh temporary credentials via the real
    // `aws` CLI. A profile that does not exist on this machine cannot be
    // resolved, so the broker fail-closed denies and leaks no secret fields.
    // (Deterministic across environments: `aws` either is missing or cannot
    // find the fake profile — both yield deny.)
    let db = mem_db().await;
    sqlx::query("INSERT INTO aws_accounts (id, label, auth_method, account_id, arn, region, profile_name) VALUES ('aws1','Work','profile','123456789012','arn:aws:iam::123456789012:user/dev','ap-northeast-1','puppeteer-nonexistent-profile-xyz')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, aws_account_id) VALUES ('p1','aws1')")
        .execute(&db)
        .await
        .unwrap();
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["sts","get-caller-identity"]}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

#[tokio::test]
async fn round_trip_malformed_is_deny() {
    let db = mem_db().await;
    let resp = round_trip(db, Arc::new(DenyAllApprover), "not json").await;
    assert_eq!(resp.decision, "deny");
}

// ---- a raw git request (the old credential helper) is denied ----

#[tokio::test]
async fn credential_get_no_account_is_deny_fail_closed() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    // `credential get` is Allow by policy, but no linked account → fail-closed
    // deny (helper then prints nothing → git auth fails, run survives).
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"github.com"}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
    assert_eq!(resp.reason.as_deref(), Some(exec::GIT_VIA_PROXY));
}

#[tokio::test]
async fn credential_get_spoofed_host_is_deny() {
    let db = mem_db().await;
    // Link a github account so a matching host would resolve — but spoofed
    // host must be rejected at resolve_git (host allowlist), yielding deny.
    sqlx::query(
        "INSERT INTO github_accounts (id, label, username) VALUES ('gh1','work','ghuser')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"git","argv":["credential","get"],"host":"github.attacker.io"}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    assert!(resp.token.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn socket_cleaned_up_on_drop() {
    let db = mem_db().await;
    let socket_label = test_socket_label();
    let resolver: Arc<dyn ApproverResolver> =
        Arc::new(StaticResolver(Arc::new(DenyAllApprover)));
    let handle = start_broker(
        db,
        BrokerConfig {
            socket_label,
            resolver,
            app: None,
            exec: Default::default(),
        },
    )
    .await
    .unwrap();
    let path = handle.path.clone();
    assert!(path.exists());
    drop(handle);
    // Give the abort + remove a moment.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!path.exists(), "socket file should be removed on drop");
}

#[cfg(windows)]
#[tokio::test]
async fn pipe_gone_after_drop_and_name_not_shared() {
    let db = mem_db().await;
    let socket_label = test_socket_label();
    let resolver: Arc<dyn ApproverResolver> =
        Arc::new(StaticResolver(Arc::new(DenyAllApprover)));
    let start = |label: String| {
        start_broker(
            db.clone(),
            BrokerConfig {
                socket_label: label,
                resolver: resolver.clone(),
                app: None,
                exec: Default::default(),
            },
        )
    };
    let handle = start(socket_label.clone()).await.unwrap();
    // A second server on the same pipe name is refused (first_pipe_instance).
    assert!(start(socket_label).await.is_err());
    let path = handle.path.clone();
    drop(handle);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(tokio::net::windows::named_pipe::ClientOptions::new().open(&path).is_err());
}

#[cfg(unix)]
#[test]
fn linux_socket_dir_prefers_xdg_runtime_dir() {
    let tmp = std::path::Path::new("/tmp");
    assert_eq!(
        linux_socket_dir(Some("/run/user/1000".into()), tmp, 1000),
        PathBuf::from("/run/user/1000/puppeteer-broker")
    );
    // Unset, empty or relative → a per-uid dir in /tmp, never the shared fixed name.
    for xdg in [None, Some("".into()), Some("run/user".into())] {
        assert_eq!(linux_socket_dir(xdg, tmp, 1000), PathBuf::from("/tmp/puppeteer-broker-1000"));
    }
}

#[test]
fn pipe_name_is_per_user_and_session() {
    assert_eq!(
        pipe_name("S-1-5-21-1-2-3-1001", 2, "app"),
        r"\\.\pipe\puppeteer-broker-S-1-5-21-1-2-3-1001-2-app"
    );
    assert_ne!(pipe_name("S-1-5-21-1-2-3-1001", 1, "app"), pipe_name("S-1-5-21-1-2-3-1002", 1, "app"));
    assert_ne!(pipe_name("S-1-5-21-1-2-3-1001", 1, "app"), pipe_name("S-1-5-21-1-2-3-1001", 2, "app"));
}

#[cfg(target_os = "linux")]
#[test]
fn socket_dir_must_be_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("pb-{}", test_socket_label()));
    let dir = root.join("broker");
    prepare_socket_dir(&dir).unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(prepare_socket_dir(&dir).is_err(), "a dir open to others is refused");
    let link = root.join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    assert!(prepare_socket_dir(&link).is_err(), "a symlink is refused");
    let _ = std::fs::remove_dir_all(&root);
}

// ---- several enabled git accounts ----

/// Approves and records each prompt's reason.
#[derive(Default)]
struct RecordingApprover(std::sync::Mutex<Vec<String>>);

#[async_trait]
impl Approver for RecordingApprover {
    async fn approve(&self, _req: &BrokerRequest, reason: &str) -> bool {
        self.0.lock().unwrap().push(reason.to_string());
        true
    }
}

async fn seed_two_github_accounts(db: &Db) {
    for sql in [
        "INSERT INTO github_accounts (id, label, username) VALUES ('gh1', 'main', 'author'), ('gh2', 'work', 'worker')",
        "INSERT INTO projects (id, github_account_id) VALUES ('p1', 'gh1')",
        "INSERT INTO project_github_accounts (project_id, account_id) VALUES ('p1', 'gh1'), ('p1', 'gh2')",
    ] {
        sqlx::query(sql).execute(db).await.unwrap();
    }
}

#[tokio::test]
async fn unknown_git_account_is_denied_before_asking() {
    let db = mem_db().await;
    seed_two_github_accounts(&db).await;
    let approver = Arc::new(RecordingApprover::default());
    let resp = round_trip(
        db,
        approver.clone(),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","merge","1"],"account":"nobody"}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    let reason = resp.reason.unwrap();
    assert!(reason.starts_with(token::UNKNOWN_GIT_ACCOUNT), "{reason}");
    assert!(reason.contains("\"work\" (@worker)"), "{reason}");
    assert!(approver.0.lock().unwrap().is_empty(), "the user must not be asked");
}

#[tokio::test]
async fn ask_names_the_picked_account() {
    let db = mem_db().await;
    seed_two_github_accounts(&db).await;
    let approver = Arc::new(RecordingApprover::default());
    let _ = round_trip(
        db,
        approver.clone(),
        r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","merge","1"],"account":"@worker"}"#,
    )
    .await;
    let reasons = approver.0.lock().unwrap().clone();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].ends_with("(as GitHub account \"work\" (@worker))"), "{reasons:?}");
}

// ---- several enabled cloud accounts ----

/// Link a second, signed-in Azure account ("Prod", sub-2) as an enabled,
/// non-default account of `project_id`. Returns its dir.
async fn enable_second_azure(db: &Db, project_id: &str) -> std::path::PathBuf {
    let account_id = uuid::Uuid::new_v4().to_string();
    let dir = test_azure_root().join(&account_id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("azureProfile.json"), b"{\"subscriptions\": [{\"id\": \"sub-2\"}]}").unwrap();
    sqlx::query("INSERT INTO azure_accounts (id, label, tenant_id, subscription_id, subscription_name) VALUES (?, 'Prod', 'ten-2', 'sub-2', 'Production')")
        .bind(&account_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_azure_accounts (project_id, account_id) VALUES (?, ?)")
        .bind(project_id)
        .bind(&account_id)
        .execute(db)
        .await
        .unwrap();
    dir
}

#[tokio::test]
async fn az_picks_the_named_azure_account() {
    let db = mem_db().await;
    let default_dir = link_azure(&db, "p1", true).await;
    let prod_dir = enable_second_azure(&db, "p1").await;
    let resp = round_trip(
        db.clone(),
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["group","list"],"azure_account":"prod"}"#,
    )
    .await;
    assert_eq!(resp.decision, "allow");
    resp.child_env_is("AZURE_CONFIG_DIR", Some(prod_dir.to_str().unwrap()));
    // The picked account's own subscription needs no confirmation.
    let resp = round_trip(
        db.clone(),
        Arc::new(FixedApprover(false)),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["vm","list","--subscription","sub-2"],"azure_account":"Prod"}"#,
    )
    .await;
    assert_eq!(resp.decision, "allow");
    // No selector → the default account.
    let resp = round_trip(
        db,
        Arc::new(DenyAllApprover),
        r#"{"project_id":"p1","run_id":"r1","tool":"az","argv":["group","list"]}"#,
    )
    .await;
    resp.child_env_is("AZURE_CONFIG_DIR", Some(default_dir.to_str().unwrap()));
    let _ = std::fs::remove_dir_all(default_dir);
    let _ = std::fs::remove_dir_all(prod_dir);
}

#[tokio::test]
async fn unknown_azure_account_is_denied_before_asking() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let approver = Arc::new(RecordingApprover::default());
    let resp = round_trip(
        db,
        approver.clone(),
        r#"{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["apply"],"azure_account":"nobody"}"#,
    )
    .await;
    assert_eq!(resp.decision, "deny");
    let reason = resp.reason.unwrap();
    assert!(reason.starts_with(token::UNKNOWN_CLOUD_ACCOUNT), "{reason}");
    assert!(reason.contains("\"Az\" (Dev)"), "{reason}");
    assert!(approver.0.lock().unwrap().is_empty(), "the user must not be asked");
    let _ = std::fs::remove_dir_all(dir);
}

async fn seed_aws_accounts(db: &Db, n: usize) {
    for (id, label, acct) in [("aws1", "main", "111111111111"), ("aws2", "prod", "222222222222")].into_iter().take(n) {
        sqlx::query("INSERT INTO aws_accounts (id, label, auth_method, account_id, region, profile_name) VALUES (?, ?, 'keys', ?, 'ap-1', ?)")
            .bind(id)
            .bind(label)
            .bind(acct)
            .bind(format!("{label}-profile"))
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO project_aws_accounts (project_id, account_id) VALUES ('p1', ?)")
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO projects (id, aws_account_id) VALUES ('p1', 'aws1')")
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn unknown_aws_account_is_denied_before_asking() {
    let db = mem_db().await;
    seed_aws_accounts(&db, 2).await;
    for req in [
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"],"aws_account":"nobody"}"#,
        // With several accounts, a --profile naming none is refused too.
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"],"aws_profile":"stray"}"#,
    ] {
        let approver = Arc::new(RecordingApprover::default());
        let resp = round_trip(db.clone(), approver.clone(), req).await;
        assert_eq!(resp.decision, "deny");
        let reason = resp.reason.unwrap();
        assert!(reason.starts_with(token::UNKNOWN_CLOUD_ACCOUNT), "{reason}");
        assert!(reason.contains("\"prod\" (222222222222)"), "{reason}");
        assert!(approver.0.lock().unwrap().is_empty(), "the user must not be asked");
    }
}

#[tokio::test]
async fn aws_ask_names_the_picked_account() {
    let db = mem_db().await;
    seed_aws_accounts(&db, 2).await;
    for (req, want) in [
        (r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"],"aws_account":"222222222222"}"#, "prod"),
        (r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"],"aws_profile":"prod-profile"}"#, "prod"),
        (r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"]}"#, "main"),
    ] {
        let approver = Arc::new(RecordingApprover::default());
        let _ = round_trip(db.clone(), approver.clone(), req).await;
        let reasons = approver.0.lock().unwrap().clone();
        assert_eq!(reasons.len(), 1, "{req}");
        assert!(reasons[0].contains(&format!("(as AWS account \"{want}\"")), "{reasons:?}");
    }
}

#[tokio::test]
async fn stray_aws_profile_is_ignored_with_one_account() {
    let db = mem_db().await;
    seed_aws_accounts(&db, 1).await;
    let approver = Arc::new(RecordingApprover::default());
    let _ = round_trip(
        db,
        approver.clone(),
        r#"{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","rm","s3://b/k"],"aws_profile":"stray"}"#,
    )
    .await;
    let reasons = approver.0.lock().unwrap().clone();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("(as AWS account \"main\""), "{reasons:?}");
}
