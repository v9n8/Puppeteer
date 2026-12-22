//! The ship dialog's push credential (TU-05) end to end over loopback: push
//! routes only, its account only, exactly its ref, never a prompt.

use std::collections::BTreeSet;
use std::time::Duration;

use axum::http::StatusCode;
use base64::Engine;

use super::app_push::{AppPushGrant, AppPushGuard};
use super::testutil::{fake_upstream, harness, test_ca, FakeUpstream, Harness, Recorder};
use super::tests::{client, link_gitlab, ok_upstream, push_body, GL_PAT};
use crate::runs::broker::tests::mem_db;

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";
const Z: &str = "0000000000000000000000000000000000000000";

struct AppSetup {
    up: FakeUpstream,
    h: Harness,
    approver: std::sync::Arc<Recorder>,
    account_id: String,
}

/// A GitLab account on the fake upstream; the run's approver would allow
/// anything, so a prompt would show up in its calls.
async fn app_setup() -> AppSetup {
    let ca = test_ca();
    let up = fake_upstream(&ca, ok_upstream()).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    let account_id: String = sqlx::query_scalar("SELECT gitlab_account_id FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
    let approver = Recorder::new(true);
    let h = harness(db, approver.clone(), &ca, &[]).await;
    AppSetup { up, h, approver, account_id }
}

impl AppSetup {
    fn grant(&self, account_id: &str, branch: &str) -> (AppPushGuard, String) {
        self.h.app_pushes.register(AppPushGrant {
            session_run_id: "r1".into(),
            project_id: "p1".into(),
            account_id: account_id.into(),
            refs: BTreeSet::from([format!("refs/heads/{branch}")]),
            ttl: Duration::from_secs(60),
        })
    }
    fn url(&self, rest: &str) -> String {
        format!("{}/git/{}{rest}", self.h.base(), self.up.authority())
    }
    async fn post(&self, cred: &str, rest: &str, body: Vec<u8>) -> reqwest::Response {
        client().post(self.url(rest)).basic_auth("puppeteer", Some(cred)).body(body).send().await.unwrap()
    }
    async fn get(&self, cred: &str, rest: &str) -> reqwest::Response {
        client().get(self.url(rest)).basic_auth("puppeteer", Some(cred)).send().await.unwrap()
    }
}

#[tokio::test]
async fn the_dialogs_ref_is_pushed_with_the_account_token_and_no_prompt() {
    let s = app_setup().await;
    let (_guard, cred) = s.grant(&s.account_id, "feat/x");
    let adv = s.get(&cred, "/g/r.git/info/refs?service=git-receive-pack").await;
    assert_eq!(adv.text().await.unwrap(), "upstream-ok");
    let resp = s.post(&cred, "/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/feat/x")])).await;
    assert_eq!(resp.text().await.unwrap(), "upstream-ok");
    assert!(s.approver.calls().is_empty(), "an app push never asks");
    let seen = s.up.requests();
    assert_eq!(seen.len(), 2);
    let want = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("me:{GL_PAT}")));
    assert!(seen.iter().all(|r| r.auth().as_deref() == Some(want.as_str())));
}

#[tokio::test]
async fn another_ref_or_a_delete_is_refused_without_a_prompt() {
    let s = app_setup().await;
    let (_guard, cred) = s.grant(&s.account_id, "feat/x");
    for body in [
        push_body(&[(A, B, "refs/heads/main")]),
        push_body(&[(A, B, "refs/heads/feat/x"), (A, B, "refs/heads/main")]),
        push_body(&[(A, Z, "refs/heads/feat/x")]),
        push_body(&[(Z, B, "refs/tags/v1")]),
    ] {
        let resp = s.post(&cred, "/g/r.git/git-receive-pack", body).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let text = resp.text().await.unwrap();
        assert!(text.contains("may only update the branch it showed"), "{text}");
    }
    assert!(s.approver.calls().is_empty());
    assert!(s.up.requests().is_empty());
}

#[tokio::test]
async fn fetch_routes_are_refused() {
    let s = app_setup().await;
    let (_guard, cred) = s.grant(&s.account_id, "feat/x");
    let adv = s.get(&cred, "/g/r.git/info/refs?service=git-upload-pack").await;
    assert!(adv.text().await.unwrap().contains("may only update the branch it showed"));
    let pack = s.post(&cred, "/g/r.git/git-upload-pack", b"0000".to_vec()).await;
    assert!(pack.text().await.unwrap().contains("may only update the branch it showed"));
    assert!(s.up.requests().is_empty());
}

#[tokio::test]
async fn an_account_not_enabled_for_the_project_is_refused() {
    let s = app_setup().await;
    let (_guard, cred) = s.grant("not-linked", "feat/x");
    let resp = s.post(&cred, "/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/feat/x")])).await;
    assert!(resp.text().await.unwrap().contains("unknown_git_account"));
    assert!(s.up.requests().is_empty());
    assert!(s.approver.calls().is_empty());
}

#[tokio::test]
async fn the_credential_is_never_accepted_on_api_routes() {
    let s = app_setup().await;
    let (_guard, cred) = s.grant(&s.account_id, "feat/x");
    let url = format!("{}/mcp/some-server/x", s.h.base());
    let resp = client().get(url).header("x-puppeteer-proxy", &cred).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_dropped_or_expired_grant_is_challenged() {
    let s = app_setup().await;
    let (guard, cred) = s.grant(&s.account_id, "feat/x");
    drop(guard);
    let resp = s.post(&cred, "/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/feat/x")])).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let (_guard, cred) = s.grant(&s.account_id, "feat/x");
    s.h.app_pushes.expire_all();
    let resp = s.post(&cred, "/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/feat/x")])).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(s.up.requests().is_empty());
}
