//! The proxy end to end over loopback, against a fake TLS upstream: guards,
//! credential, account host, fetch / push decisions, the push ticket, LFS,
//! audit. A real `git` runs against it in `e2e.rs`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::testutil::{fake_upstream, handler, harness, test_ca, FakeUpstream, Harness, Recorder, Seen, TestCa};
use crate::db::Db;
use crate::runs::broker::approver::{Approver, BypassApprover};
use crate::runs::broker::tests::mem_db;

pub(super) const GL_PAT: &str = "glpat-FIXTUREau08secret424242";
const GH_MAIN: &str = "ghp_FIXTUREau08main0000000001";
const GH_WORK: &str = "ghp_FIXTUREau08work0000000002";

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";

/// Project `p1` with a GitLab account on the fake upstream's host.
pub(super) async fn link_gitlab(db: &Db, authority: &str) {
    let id = format!("gl-{}", uuid::Uuid::new_v4().simple());
    let _ = crate::secrets::set_gitlab_account_pat(&id, GL_PAT);
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username) VALUES (?, 'corp', ?, 'me')")
        .bind(&id)
        .bind(format!("https://{authority}"))
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id) VALUES ('p1', ?)").bind(&id).execute(db).await.unwrap();
}

/// Project `p1` with two GitHub accounts: `main` (default, @me) and `work` (@me2).
async fn link_two_github(db: &Db) -> (String, String) {
    let (main, work) = (format!("gh-{}", uuid::Uuid::new_v4().simple()), format!("gh-{}", uuid::Uuid::new_v4().simple()));
    let _ = crate::secrets::set_account_pat(&main, GH_MAIN);
    let _ = crate::secrets::set_account_pat(&work, GH_WORK);
    for (id, label, user) in [(&main, "main", "me"), (&work, "work", "me2")] {
        sqlx::query("INSERT INTO github_accounts (id, label, username) VALUES (?, ?, ?)").bind(id).bind(label).bind(user).execute(db).await.unwrap();
        sqlx::query("INSERT INTO project_github_accounts (project_id, account_id) VALUES ('p1', ?)").bind(id).execute(db).await.unwrap();
    }
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1', ?)").bind(&main).execute(db).await.unwrap();
    (main, work)
}

/// An upstream that answers every request with `200 <content-type>` and a fixed body.
pub(super) fn ok_upstream() -> super::testutil::Handler {
    handler(|s: Seen| async move {
        let ct = if s.uri.contains("info/refs") { "application/x-git-upload-pack-advertisement" } else { "application/x-git-result" };
        Response::builder()
            .header("content-type", ct)
            .header("set-cookie", "s=1")
            .header("www-authenticate", "Basic realm=\"x\"")
            .body(Body::from("upstream-ok"))
            .unwrap()
    })
}

pub(super) struct Setup {
    pub up: FakeUpstream,
    pub h: Harness,
    pub approver: Arc<Recorder>,
}

/// GitLab account on the fake upstream; the approver answers `allow`.
pub(super) async fn setup(allow: bool) -> Setup {
    setup_with(allow, ok_upstream()).await
}

pub(super) async fn setup_with(allow: bool, on: super::testutil::Handler) -> Setup {
    let ca = test_ca();
    let up = fake_upstream(&ca, on).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    let approver = Recorder::new(allow);
    let h = harness(db, approver.clone(), &ca, &[]).await;
    Setup { up, h, approver }
}

pub(super) fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap()
}

impl Setup {
    pub fn url(&self, rest: &str) -> String {
        format!("{}/git/{}{rest}", self.h.base(), self.up.authority())
    }
    pub async fn get(&self, rest: &str) -> reqwest::Response {
        client().get(self.url(rest)).basic_auth("puppeteer", Some(&self.h.credential)).send().await.unwrap()
    }
    pub async fn post(&self, rest: &str, body: Vec<u8>) -> reqwest::Response {
        client().post(self.url(rest)).basic_auth("puppeteer", Some(&self.h.credential)).body(body).send().await.unwrap()
    }
}

pub(super) fn push_body(refs: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut v = Vec::new();
    for (i, (old, new, name)) in refs.iter().enumerate() {
        let line = if i == 0 { format!("{old} {new} {name}\0report-status\n") } else { format!("{old} {new} {name}\n") };
        v.extend_from_slice(format!("{:04x}", line.len() + 4).as_bytes());
        v.extend_from_slice(line.as_bytes());
    }
    v.extend_from_slice(b"0000PACK\0\0\0\x02fake-pack-bytes");
    v
}

/// Raw HTTP/1.1 over TCP, for headers a normal client would not send.
async fn raw(port: u16, request: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn basic(cred: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(format!("puppeteer:{cred}"))
}

// ---- listener and guards (T8.2) ----

#[tokio::test]
async fn the_listener_is_loopback_only() {
    let s = setup(true).await;
    assert!(s.h.proxy.addr.ip().is_loopback());
    assert_eq!(s.h.proxy.addr.ip(), std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    assert_eq!(s.h.base(), format!("http://127.0.0.1:{}", s.h.proxy.addr.port()));
}

#[tokio::test]
async fn no_wrong_or_ended_credential_is_challenged_without_an_upstream_call() {
    let mut s = setup(true).await;
    let path = "/g/r.git/info/refs?service=git-upload-pack";
    let none = client().get(s.url(path)).send().await.unwrap();
    assert_eq!(none.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(none.headers()["www-authenticate"], "Basic realm=\"Puppeteer\"");
    let wrong = client().get(s.url(path)).basic_auth("puppeteer", Some("not-the-credential")).send().await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let bearer = client().get(s.url(path)).bearer_auth(&s.h.credential).send().await.unwrap();
    assert_eq!(bearer.status(), StatusCode::UNAUTHORIZED);
    assert!(s.up.requests().is_empty());
    // The live credential works …
    assert_eq!(s.get(path).await.status(), StatusCode::OK);
    assert_eq!(s.up.requests().len(), 1);
    // … until its run ends.
    s.h.guard.take();
    assert_eq!(s.get(path).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.up.requests().len(), 1);
}

#[tokio::test]
async fn foreign_host_and_browser_requests_are_refused_before_the_credential() {
    let s = setup(true).await;
    let port = s.h.proxy.addr.port();
    let target = format!("/git/{}/g/r.git/info/refs?service=git-upload-pack", s.up.authority());
    let auth = basic(&s.h.credential);
    for extra in [
        format!("Host: evil.example:{port}\r\n"),
        format!("Host: localhost:{port}\r\n"),
        "Host: 127.0.0.1\r\n".to_string(),
        format!("Host: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n"),
        format!("Host: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\n"),
    ] {
        let resp = raw(port, &format!("GET {target} HTTP/1.1\r\n{extra}Authorization: Basic {auth}\r\nConnection: close\r\n\r\n")).await;
        assert!(resp.starts_with("HTTP/1.1 403"), "{extra}: {resp}");
    }
    assert!(s.up.requests().is_empty());
    let ok = raw(port, &format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Basic {auth}\r\nConnection: close\r\n\r\n")).await;
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
}

// ---- upstream TLS and the account host (T8.3) ----

#[tokio::test]
async fn an_untrusted_upstream_certificate_fails_and_no_token_is_sent() {
    let upstream_ca = test_ca();
    let other_ca: TestCa = test_ca();
    let up = fake_upstream(&upstream_ca, ok_upstream()).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    // The proxy trusts another CA (and the OS roots), not the upstream's.
    let h = harness(db, Recorder::new(true), &other_ca, &[]).await;
    let url = format!("{}/git/{}/g/r.git/info/refs?service=git-upload-pack", h.base(), up.authority());
    let resp = client().get(url).basic_auth("puppeteer", Some(&h.credential)).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.text().await.unwrap();
    assert!(body.contains("ERR could not reach") && body.contains("verified HTTPS"), "{body}");
    assert!(!body.contains(GL_PAT));
    assert!(up.requests().is_empty(), "the TLS handshake must fail before any request");
}

#[tokio::test]
async fn the_token_goes_only_to_the_account_host_with_only_git_headers() {
    let s = setup(true).await;
    let resp = client()
        .get(s.url("/g/r.git/info/refs?service=git-upload-pack"))
        .basic_auth("puppeteer", Some(&s.h.credential))
        .header("git-protocol", "version=2")
        .header("cookie", "a=b")
        .header("x-forwarded-for", "1.2.3.4")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().get("set-cookie").is_none() && resp.headers().get("www-authenticate").is_none());
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    let seen = &s.up.requests()[0];
    assert_eq!(seen.uri, "/g/r.git/info/refs?service=git-upload-pack");
    let want = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("me:{GL_PAT}")));
    assert_eq!(seen.auth().as_deref(), Some(want.as_str()));
    assert_eq!(seen.headers["git-protocol"], "version=2");
    assert!(seen.headers.get("cookie").is_none() && seen.headers.get("x-forwarded-for").is_none());

    // A host with no linked account gets nothing, not even a connection.
    for host in ["evil.example", "github.com", &format!("sub.{}", s.up.authority())] {
        let url = format!("{}/git/{host}/g/r.git/info/refs?service=git-upload-pack", s.h.base());
        let body = client().get(url).basic_auth("puppeteer", Some(&s.h.credential)).send().await.unwrap().text().await.unwrap();
        assert!(body.contains("ERR no GitHub or GitLab account for"), "{host}: {body}");
    }
    assert_eq!(s.up.requests().len(), 1);
}

#[tokio::test]
async fn redirects_stay_on_the_account_host_and_a_rejected_token_is_a_denial() {
    let s = setup_with(
        true,
        handler(|s: Seen| async move {
            let to = if s.uri.starts_with("/port") {
                "https://localhost:1/new.git/info/refs?service=git-upload-pack".to_string()
            } else if s.uri.starts_with("/off") {
                "https://evil.example/x.git/info/refs?service=git-upload-pack".to_string()
            } else {
                return (StatusCode::UNAUTHORIZED, [("www-authenticate", "Basic realm=\"GitLab\"")], "bad token").into_response();
            };
            (StatusCode::MOVED_PERMANENTLY, [("location", to)]).into_response()
        }),
    )
    .await;
    // Another port on the same name is another host.
    let body = s.get("/port.git/info/refs?service=git-upload-pack").await.text().await.unwrap();
    assert!(body.contains("redirected outside the account host"), "{body}");
    let off = s.get("/off.git/info/refs?service=git-upload-pack").await.text().await.unwrap();
    assert!(off.contains("redirected outside the account host"), "{off}");
    let rejected = s.get("/r.git/info/refs?service=git-upload-pack").await.text().await.unwrap();
    assert!(rejected.contains("ERR") && rejected.contains("rejected the linked GitLab account's token"), "{rejected}");
    // Never followed: one upstream request each.
    assert_eq!(s.up.requests().len(), 3);
}

#[tokio::test]
async fn a_same_host_redirect_is_mapped_onto_the_proxy() {
    let authority = Arc::new(std::sync::OnceLock::<String>::new());
    let a2 = authority.clone();
    let s = setup_with(
        true,
        handler(move |_s: Seen| {
            let a = a2.get().cloned().unwrap_or_default();
            async move { (StatusCode::MOVED_PERMANENTLY, [("location", format!("https://{a}/new.git/info/refs?service=git-upload-pack"))]).into_response() }
        }),
    )
    .await;
    authority.set(s.up.authority()).unwrap();
    let resp = s.get("/old.git/info/refs?service=git-upload-pack").await;
    assert_eq!(resp.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(resp.headers()["location"], s.url("/new.git/info/refs?service=git-upload-pack").as_str());
}

// ---- routes and decisions (T8.4) ----

#[tokio::test]
async fn fetch_is_forwarded_without_a_prompt() {
    let s = setup(false).await;
    assert_eq!(s.get("/g/r.git/info/refs?service=git-upload-pack").await.text().await.unwrap(), "upstream-ok");
    let resp = s.post("/g/r.git/git-upload-pack", b"0032want ...\n0000".to_vec()).await;
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    assert_eq!(s.get("/g/r.git/info/refs?service=git-receive-pack").await.text().await.unwrap(), "upstream-ok");
    assert!(s.approver.calls().is_empty());
    let seen = s.up.requests();
    assert_eq!(seen.len(), 3);
    assert_eq!(&seen[1].body[..], b"0032want ...\n0000");
}

#[tokio::test]
async fn non_git_paths_are_refused_and_reach_nothing() {
    let s = setup(true).await;
    for rest in ["/api/v4/user", "/user", "/g/r.git/info/refs", "/g/r.git/info/refs?service=other", "/api/v3/user/repos"] {
        let resp = s.get(rest).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{rest}");
    }
    let resp = client().get(format!("{}/other/{}/x", s.h.base(), s.up.authority())).basic_auth("puppeteer", Some(&s.h.credential)).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert!(s.up.requests().is_empty());
}

#[tokio::test]
async fn a_push_asks_once_naming_host_repo_and_refs() {
    let s = setup(true).await;
    let body = push_body(&[(A, B, "refs/heads/main"), ("0000000000000000000000000000000000000000", B, "refs/heads/new")]);
    let resp = s.post("/g/r.git/git-receive-pack", body.clone()).await;
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 1);
    let target = format!("{}/g/r.git", s.up.authority());
    assert_eq!(calls[0].0, ["push", target.as_str(), "refs/heads/main", "refs/heads/new (new)"]);
    assert_eq!(calls[0].1, "git push writes to remote — needs confirmation (as GitLab account \"corp\" (@me))");
    // The body upstream is exactly what git sent.
    assert_eq!(&s.up.requests()[0].body[..], &body[..]);
    // The next push asks again: a push is never remembered for the run.
    s.post("/g/r.git/git-receive-pack", body).await.text().await.unwrap();
    assert_eq!(s.approver.calls().len(), 2);
}

#[tokio::test]
async fn a_denied_push_writes_nothing_upstream() {
    let s = setup(false).await;
    let resp = s.post("/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/main")])).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "application/x-git-receive-pack-result");
    let text = resp.text().await.unwrap();
    // `report-status` without side-band: a rejected status for the ref.
    assert!(text.starts_with("000eunpack ok\n") && text.contains("ng refs/heads/main git push writes to remote — needs confirmation"), "{text}");
    assert_eq!(s.approver.calls().len(), 1);
    assert!(s.up.requests().is_empty());
}

#[tokio::test]
async fn the_push_probe_is_forwarded_without_a_prompt() {
    let s = setup(false).await;
    assert_eq!(s.post("/g/r.git/git-receive-pack", b"0000".to_vec()).await.text().await.unwrap(), "upstream-ok");
    assert!(s.approver.calls().is_empty());
    assert_eq!(&s.up.requests()[0].body[..], b"0000");
}

#[tokio::test]
async fn a_bypass_run_pushes_without_a_prompt() {
    let ca = test_ca();
    let up = fake_upstream(&ca, ok_upstream()).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    let h = harness(db, Arc::new(BypassApprover), &ca, &[]).await;
    let url = format!("{}/git/{}/g/r.git/git-receive-pack", h.base(), up.authority());
    let resp = client().post(url).basic_auth("puppeteer", Some(&h.credential)).body(push_body(&[(A, B, "refs/heads/main")])).send().await.unwrap();
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    assert_eq!(up.requests().len(), 1);
}

#[tokio::test]
async fn an_unreadable_push_still_asks_without_refs() {
    let s = setup(true).await;
    let resp = client()
        .post(s.url("/g/r.git/git-receive-pack"))
        .basic_auth("puppeteer", Some(&s.h.credential))
        .header("content-encoding", "gzip")
        .body(push_body(&[(A, B, "refs/heads/main")]))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0[2], "(refs not shown)");
}

/// Never answers; records when its prompt is dropped (withdrawn).
struct Hangs(Arc<std::sync::atomic::AtomicBool>);

struct SetOnDrop(Arc<std::sync::atomic::AtomicBool>);
impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl Approver for Hangs {
    async fn approve(&self, _req: &crate::runs::broker::BrokerRequest, _reason: &str) -> bool {
        let _g = SetOnDrop(self.0.clone());
        std::future::pending::<()>().await;
        true
    }
}

#[tokio::test]
async fn git_going_away_withdraws_the_push_prompt() {
    let ca = test_ca();
    let up = fake_upstream(&ca, ok_upstream()).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let h = harness(db, Arc::new(Hangs(dropped.clone())), &ca, &[]).await;
    let port = h.proxy.addr.port();
    let body = push_body(&[(A, B, "refs/heads/main")]);
    let head = format!(
        "POST /git/{}/g/r.git/git-receive-pack HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Basic {}\r\nContent-Length: {}\r\n\r\n",
        up.authority(),
        basic(&h.credential),
        body.len() + 1000
    );
    let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    sock.write_all(head.as_bytes()).await.unwrap();
    sock.write_all(&body).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!dropped.load(std::sync::atomic::Ordering::SeqCst), "the prompt waits while git is there");
    drop(sock);
    for _ in 0..50 {
        if dropped.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(dropped.load(std::sync::atomic::Ordering::SeqCst), "git left: the prompt is withdrawn");
    assert!(up.requests().is_empty());
}

// ---- account selection (AC-14) ----

#[tokio::test]
async fn the_picked_or_url_account_token_is_injected_and_an_unknown_one_is_refused() {
    let ca = test_ca();
    let up = fake_upstream(&ca, ok_upstream()).await;
    let db = mem_db().await;
    link_two_github(&db).await;
    let h = harness(db, Recorder::new(true), &ca, &[("github.com", up.authority())]).await;
    let get = |path: String, user: &'static str| {
        let cred = h.credential.clone();
        async move { client().get(path).basic_auth(user, Some(cred)).send().await.unwrap().text().await.unwrap() }
    };
    let refs = "/o/r.git/info/refs?service=git-upload-pack";
    let enc = |user: &str, pat: &str| format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pat}")));
    get(format!("{}/git/github.com{refs}", h.base()), "puppeteer").await;
    get(format!("{}/git/github.com{refs}", h.base()), "work").await;
    get(format!("{}/git/@me2/github.com{refs}", h.base()), "puppeteer").await;
    let seen = up.requests();
    assert_eq!(seen[0].auth(), Some(enc("me", GH_MAIN)), "default account");
    assert_eq!(seen[1].auth(), Some(enc("me2", GH_WORK)), "PUPPETEER_GIT_ACCOUNT=work");
    assert_eq!(seen[2].auth(), Some(enc("me2", GH_WORK)), "https://me2@github.com/ remote");
    let unknown = get(format!("{}/git/github.com{refs}", h.base()), "nope").await;
    assert!(unknown.contains("unknown_git_account") && unknown.contains("\"main\" (@me)") && unknown.contains("\"work\" (@me2)"), "{unknown}");
    assert!(!unknown.contains(GH_MAIN) && !unknown.contains(GH_WORK));
    // gist.github.com is no account host, though GitHub's.
    let gist = get(format!("{}/git/gist.github.com{refs}", h.base()), "puppeteer").await;
    assert!(gist.contains("ERR no GitHub or GitLab account"), "{gist}");
    assert_eq!(up.requests().len(), 3);
}

// ---- audit (AC-25) ----

#[tokio::test]
async fn proxy_audit_lines_carry_no_secret() {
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
    let s = setup(false).await;
    s.get("/g/r.git/info/refs?service=git-upload-pack").await.text().await.unwrap();
    s.post("/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/main")])).await.text().await.unwrap();
    let log = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    let target = format!("{}/g/r.git", s.up.authority());
    assert!(log.contains(&format!("tool=git argv=[fetch {target}] decision=allow")), "{log}");
    assert!(log.contains(&format!("tool=git argv=[push {target} refs/heads/main] decision=deny")), "{log}");
    assert!(!log.contains(GL_PAT) && !log.contains(&s.h.credential), "{log}");
}
