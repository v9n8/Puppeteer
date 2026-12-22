//! F-03: a request naming a live run must carry that run's broker secret.
//! Every test here goes through `process_line`, the one place both clients
//! (the CLI shims and the MCP launcher) and both transports end up.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::approver::{Approver, DenyAllApprover};
use super::proxy::creds;
use super::run_secret::BAD_RUN_SECRET;
use super::tests::{connect, link_azure, mem_db, test_socket_label};
use super::*;
use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard, BrokerRuns};

/// Resolves from a `BrokerRuns` map exactly like the app's
/// `ModalApproverResolver` (pinned below), with every `Ask` denied.
struct RunsResolver {
    runs: BrokerRuns,
}

#[async_trait]
impl ApproverResolver for RunsResolver {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        let live = self.runs.lock().ok()?.contains_key(run_id?);
        live.then(|| Arc::new(DenyAllApprover) as Arc<dyn Approver>)
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        self.runs.lock().ok()?.get(run_id)?.project_id.clone()
    }
    fn run_secret_matches(&self, run_id: &str, presented: Option<&str>) -> bool {
        run_secret::matches(&self.runs, run_id, presented)
    }
}

/// Run B (project `p1`, linked to Azure) and run A (project `p2`) are live,
/// each registered with its own secret, as `wire_broker` does.
struct TwoRuns {
    resolver: RunsResolver,
    b: String,
    b_secret: String,
    a_secret: String,
    guards: Vec<BrokerRunGuard>,
}

fn unique_run() -> String {
    // Unique: a guard's drop kills that run id's exec children.
    format!("rs-{}", uuid::Uuid::new_v4().simple())
}

fn ctx(project: &str, digest: [u8; 32]) -> BrokerRunCtx {
    BrokerRunCtx { project_id: Some(project.into()), run_secret_digest: Some(digest), ..Default::default() }
}

fn two_runs() -> TwoRuns {
    let runs = new_broker_runs();
    let (b, a) = (unique_run(), unique_run());
    let (sb, sa) = (creds::mint(), creds::mint());
    let guards = vec![
        BrokerRunGuard::register(runs.clone(), b.clone(), ctx("p1", sb.digest)),
        BrokerRunGuard::register(runs.clone(), a.clone(), ctx("p2", sa.digest)),
    ];
    TwoRuns { resolver: RunsResolver { runs }, b, b_secret: sb.credential, a_secret: sa.credential, guards }
}

fn secret(s: &str) -> String {
    format!(r#","run_secret":"{s}""#)
}

/// An `az <argv>` as run `run_id` of `project`; `extra` adds fields.
fn az(project: &str, run_id: &str, argv: &str, extra: &str) -> String {
    exec::tests::as_exec(&format!(r#"{{"project_id":"{project}","run_id":"{run_id}","tool":"az","argv":{argv}{extra}}}"#))
}

/// An `az vm list` (allowed read) as run `run_id` of `p1`.
fn az_read(run_id: &str, extra: &str) -> String {
    az("p1", run_id, r#"["vm","list"]"#, extra)
}

async fn process(line: &str, db: &Db, resolver: &dyn ApproverResolver) -> (BrokerResponse, bool) {
    let mut granted = None;
    let resp = process_line(line, db, resolver, None, &Default::default(), &mut granted).await;
    (resp, granted.is_some())
}

fn mcp_line(run_id: &str, extra: &str) -> String {
    format!(
        r#"{{"op":"exec","project_id":"p1","run_id":"{run_id}","tool":"mcp","argv":[],"command":"x","server":"srv-x","cwd":{}{extra}}}"#,
        serde_json::Value::from(std::env::temp_dir().to_string_lossy().into_owned())
    )
}

#[tokio::test]
async fn a_request_without_the_runs_secret_is_denied() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let t = two_runs();
    let a_secret = secret(&t.a_secret);
    for extra in ["", r#","run_secret":"""#, r#","run_secret":null"#, r#","run_secret":"not-the-secret""#, a_secret.as_str()] {
        let (resp, granted) = process(&az_read(&t.b, extra), &db, &t.resolver).await;
        assert_eq!(resp.decision, "deny", "{extra}");
        assert_eq!(resp.reason.as_deref(), Some(BAD_RUN_SECRET), "{extra}");
        assert!(!granted, "{extra}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_mcp_request_with_a_wrong_secret_is_denied_before_mcp_creds() {
    let db = mem_db().await;
    let t = two_runs();
    let (resp, granted) = process(&mcp_line(&t.b, r#","run_secret":"not-the-secret""#), &db, &t.resolver).await;
    assert_eq!(resp.decision, "deny");
    assert_eq!(resp.reason.as_deref(), Some(BAD_RUN_SECRET));
    assert!(!granted);
    // With B's own secret the request reaches `mcp_creds` (and fails there:
    // this test db has no saved servers).
    let (resp, granted) = process(&mcp_line(&t.b, &secret(&t.b_secret)), &db, &t.resolver).await;
    assert_eq!(resp.decision, "deny");
    assert_ne!(resp.reason.as_deref(), Some(BAD_RUN_SECRET));
    assert!(!granted);
}

/// Trusts every secret, as the broker did before F-03: the reference for
/// "same verdict as before".
struct Trusting(String);

#[async_trait]
impl ApproverResolver for Trusting {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        (run_id == Some(self.0.as_str())).then(|| Arc::new(DenyAllApprover) as Arc<dyn Approver>)
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        (run_id == self.0).then(|| "p1".to_string())
    }
    fn run_secret_matches(&self, _run_id: &str, _presented: Option<&str>) -> bool {
        true
    }
}

#[tokio::test]
async fn the_runs_own_secret_is_served_as_before() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let t = two_runs();
    let (resp, granted) = process(&az_read(&t.b, &secret(&t.b_secret)), &db, &t.resolver).await;
    assert_eq!(resp.decision, "allow");
    assert!(resp.azure && granted);
    let before = Trusting(t.b.clone());
    for argv in [r#"["vm","list"]"#, r#"["group","list"]"#, r#"["vm","delete","-n","x","-g","g","--yes"]"#] {
        let now = process(&az("p1", &t.b, argv, &secret(&t.b_secret)), &db, &t.resolver).await;
        let then = process(&az("p1", &t.b, argv, ""), &db, &before).await;
        assert_eq!((now.0.decision, now.0.reason, now.1), (then.0.decision, then.0.reason, then.1), "{argv}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn unknown_run_and_foreign_project_keep_their_reasons() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let t = two_runs();
    for extra in [String::new(), secret(&t.b_secret)] {
        let (resp, _) = process(&az_read("rs-no-such-run", &extra), &db, &t.resolver).await;
        assert_eq!(resp.reason.as_deref(), Some("no live run for this request"), "{extra}");
    }
    let (resp, granted) = process(&az("p2", &t.b, r#"["vm","list"]"#, &secret(&t.b_secret)), &db, &t.resolver).await;
    assert_eq!(resp.reason.as_deref(), Some("run does not belong to this project"));
    assert!(!granted);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_missing_and_a_wrong_secret_get_the_same_reply() {
    let db = mem_db().await;
    let t = two_runs();
    let reply = |r: BrokerResponse| serde_json::to_string(&r).unwrap();
    let (missing, _) = process(&az_read(&t.b, ""), &db, &t.resolver).await;
    let (wrong, _) = process(&az_read(&t.b, &secret("not-the-secret")), &db, &t.resolver).await;
    assert_eq!(reply(missing), reply(wrong));
}

#[tokio::test]
async fn a_new_registration_of_the_run_retires_its_previous_secret() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let mut t = two_runs();
    let again = creds::mint();
    t.guards.push(BrokerRunGuard::register(t.resolver.runs.clone(), t.b.clone(), ctx("p1", again.digest)));
    let (old, _) = process(&az_read(&t.b, &secret(&t.b_secret)), &db, &t.resolver).await;
    assert_eq!(old.reason.as_deref(), Some(BAD_RUN_SECRET));
    let (new, granted) = process(&az_read(&t.b, &secret(&again.credential)), &db, &t.resolver).await;
    assert_eq!(new.decision, "allow");
    assert!(granted);
    let _ = std::fs::remove_dir_all(dir);
}

/// Over the real socket (the named pipe on Windows). No `az` on the search
/// path, so an allowed request ends in a spawn failure and nothing runs.
#[tokio::test]
async fn over_the_socket_only_the_runs_own_secret_is_served() {
    let db = mem_db().await;
    let dir = link_azure(&db, "p1", true).await;
    let t = two_runs();
    let empty = std::env::temp_dir().join(format!("pp-rs-empty-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&empty).unwrap();
    let exec = exec::ExecConfig { search_path: Some(empty.to_string_lossy().into_owned()), ..Default::default() };
    let resolver: Arc<dyn ApproverResolver> = Arc::new(RunsResolver { runs: t.resolver.runs.clone() });
    let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap();
    let own = exec::tests::exchange(connect(&handle.path).await, &az_read(&t.b, &secret(&t.b_secret))).await;
    assert_eq!(own.decision, "allow", "{:?}", own.reason);
    let forged = exec::tests::exchange(connect(&handle.path).await, &az_read(&t.b, &secret(&t.a_secret))).await;
    assert_eq!(forged.decision, "deny");
    assert_eq!(forged.reason.as_deref(), Some(BAD_RUN_SECRET));
    assert!(forged.frames.is_empty());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(empty);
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
async fn a_forged_request_is_audited_once_without_any_secret() {
    let db = mem_db().await;
    let t = two_runs();
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    // A tokio test runs on one thread: every event of this request lands here.
    let guard = tracing::subscriber::set_default(subscriber);
    let (resp, _) = process(&az_read(&t.b, &secret(&t.a_secret)), &db, &t.resolver).await;
    drop(guard);
    let out = String::from_utf8_lossy(&lines.0.lock().unwrap()).into_owned();
    let audits: Vec<&str> = out.lines().filter(|l| l.contains("puppeteer::broker::audit")).collect();
    assert_eq!(audits.len(), 1, "{out}");
    assert!(audits[0].contains("deny") && audits[0].contains(BAD_RUN_SECRET) && audits[0].contains(&t.b), "{}", audits[0]);
    let json = serde_json::to_string(&resp).unwrap();
    for s in [&t.a_secret, &t.b_secret] {
        assert!(!out.contains(s.as_str()) && !json.contains(s.as_str()));
    }
}

#[tokio::test]
async fn a_github_inbox_request_with_a_wrong_secret_is_denied_audited_and_carries_no_data() {
    let db = mem_db().await;
    let t = two_runs();
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    let line = format!(r#"{{"project_id":"p1","run_id":"{}","tool":"pr_inbox_list","argv":[]{}}}"#, t.b, secret(&t.a_secret));
    let (resp, granted) = process(&line, &db, &t.resolver).await;
    drop(guard);
    assert_eq!((resp.decision.as_str(), resp.reason.as_deref(), granted), ("deny", Some(BAD_RUN_SECRET), false));
    let out = String::from_utf8_lossy(&lines.0.lock().unwrap()).into_owned();
    let audits: Vec<&str> = out.lines().filter(|l| l.contains("puppeteer::broker::audit")).collect();
    assert_eq!(audits.len(), 1, "{out}");
    assert!(audits[0].contains("pr_inbox_list") && audits[0].contains(BAD_RUN_SECRET), "{}", audits[0]);
    let json = serde_json::to_string(&resp).unwrap();
    assert!(!json.contains("\"data\""), "{json}");
    for s in [&t.a_secret, &t.b_secret] {
        assert!(!out.contains(s.as_str()) && !json.contains(s.as_str()));
    }
}

/// A body of `src` from `start` to the end of its item.
fn body<'a>(src: &'a str, start: &str) -> &'a str {
    let from = &src[src.find(start).unwrap_or_else(|| panic!("{start}"))..];
    &from[..from.find("\n}\n").unwrap()]
}

// The app's resolver and `wire_broker` need an `AppHandle`, so their source
// is checked (precedent: `data_root::run_env` tests).
#[test]
fn the_app_resolver_and_wire_broker_use_the_run_secret() {
    let approver = include_str!("approver.rs").replace("\r\n", "\n");
    let modal = body(&approver, "impl ApproverResolver for ModalApproverResolver {");
    assert!(modal.contains("super::run_secret::matches(&self.runs, run_id, presented)"), "{modal}");

    let wiring = include_str!("../../commands/runs/start_wiring.rs").replace("\r\n", "\n");
    let wire = body(&wiring, "async fn wire_broker(");
    assert!(wire.contains("crate::runs::broker::run_secret::wire(cmd)"), "{wire}");
    assert!(wire.contains("run_secret_digest: Some(run_secret_digest),"), "{wire}");

    // A warm-parked sidecar is adopted before a new registration is made, so
    // the adopted process keeps the registration whose secret it holds.
    let resume = include_str!("../../commands/runs/resume.rs").replace("\r\n", "\n");
    let adopt = resume.find("warm_idle::try_adopt(").expect("try_adopt");
    let wire = resume.find("wire_broker(").expect("wire_broker");
    assert!(adopt < wire);
}
