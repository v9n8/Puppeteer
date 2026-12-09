//! Git LFS through the proxy, against a fake TLS upstream that answers the
//! batch API like GitLab (action hrefs on its own host, with an auth header).

use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{json, Value};

use super::testutil::{handler, Seen};
use super::tests::{push_body, setup_with, Setup, GL_PAT};

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";

/// A GitLab-like LFS upstream; `authority` is filled in once it listens.
fn lfs_upstream(authority: Arc<OnceLock<String>>) -> super::testutil::Handler {
    handler(move |s: Seen| {
        let host = authority.get().cloned().unwrap_or_default();
        async move {
            if s.uri.ends_with("/info/lfs/objects/batch") {
                let req: Value = serde_json::from_slice(&s.body).unwrap_or_default();
                let obj = format!("https://{host}/g/r.git/gitlab-lfs/objects/abc/3");
                let actions = if req["operation"] == "upload" {
                    json!({
                        "upload": {"href": obj, "header": {"Authorization": format!("Basic {GL_PAT}")}, "expires_in": 600},
                        "verify": {"href": format!("{obj}/verify"), "header": {"Authorization": format!("Basic {GL_PAT}")}}
                    })
                } else {
                    json!({"download": {"href": obj, "header": {"Authorization": format!("Basic {GL_PAT}")}}})
                };
                let other = json!({"download": {"href": "https://storage.example/blob?sig=1"}});
                let body = json!({"transfer": "basic", "objects": [
                    {"oid": "abc", "size": 3, "actions": actions},
                    {"oid": "def", "size": 4, "actions": other}
                ]});
                return ([("content-type", "application/vnd.git-lfs+json")], body.to_string()).into_response();
            }
            ([("content-type", "application/octet-stream")], "blob").into_response()
        }
    })
}

async fn lfs_setup(allow: bool) -> Setup {
    let authority = Arc::new(OnceLock::new());
    let s = setup_with(allow, lfs_upstream(authority.clone())).await;
    authority.set(s.up.authority()).unwrap();
    s
}

async fn batch(s: &Setup, operation: &str) -> (StatusCode, Value) {
    batch_for(s, operation, Some("refs/heads/main")).await
}

async fn batch_for(s: &Setup, operation: &str, ref_name: Option<&str>) -> (StatusCode, Value) {
    let mut body = json!({"operation": operation, "transfers": ["basic"], "objects": [{"oid": "abc", "size": 3}]});
    if let Some(r) = ref_name {
        body["ref"] = json!({"name": r});
    }
    let resp = super::tests::client()
        .post(s.url("/g/r.git/info/lfs/objects/batch"))
        .basic_auth("puppeteer", Some(&s.h.credential))
        .header("content-type", "application/vnd.git-lfs+json")
        .header("accept-encoding", "gzip")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    assert!(!text.contains(GL_PAT), "{text}");
    (status, serde_json::from_str(&text).unwrap())
}

#[tokio::test]
async fn a_download_batch_is_allowed_and_its_hrefs_point_at_the_proxy() {
    let s = lfs_setup(false).await;
    let (status, v) = batch(&s, "download").await;
    assert_eq!(status, StatusCode::OK);
    let dl = &v["objects"][0]["actions"]["download"];
    let href = dl["href"].as_str().unwrap().to_string();
    assert_eq!(href, s.url("/g/r.git/gitlab-lfs/objects/abc/3"));
    assert!(dl.get("header").is_none_or(|h| h.get("Authorization").is_none()), "{dl}");
    assert_eq!(v["objects"][1]["actions"]["download"]["href"], "https://storage.example/blob?sig=1");
    assert!(s.approver.calls().is_empty());
    // The batch answer is read and rewritten, so it is asked for unencoded.
    assert!(s.up.requests()[0].headers.get("accept-encoding").is_none());

    let blob = super::tests::client().get(&href).basic_auth("puppeteer", Some(&s.h.credential)).send().await.unwrap();
    assert_eq!(blob.text().await.unwrap(), "blob");
    assert_eq!(s.up.requests()[1].uri, "/g/r.git/gitlab-lfs/objects/abc/3");
    // Only what the batch answer listed, with its method.
    let put = super::tests::client().put(&href).basic_auth("puppeteer", Some(&s.h.credential)).body("x").send().await.unwrap();
    assert_eq!(put.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.get("/g/r.git/gitlab-lfs/objects/other/9").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.up.requests().len(), 2);
}

#[tokio::test]
async fn an_lfs_push_asks_once_for_its_objects_and_its_refs() {
    let s = lfs_setup(true).await;
    let (status, v) = batch(&s, "upload").await;
    assert_eq!(status, StatusCode::OK);
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 1);
    let target = format!("{}/g/r.git", s.up.authority());
    assert_eq!(calls[0].0, ["push", target.as_str(), "refs/heads/main", "(Git LFS objects, then the ref push that follows)"]);
    let up = v["objects"][0]["actions"]["upload"]["href"].as_str().unwrap().to_string();
    let verify = v["objects"][0]["actions"]["verify"]["href"].as_str().unwrap().to_string();
    let c = super::tests::client();
    assert_eq!(c.put(&up).basic_auth("puppeteer", Some(&s.h.credential)).body("abc").send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(c.post(&verify).basic_auth("puppeteer", Some(&s.h.credential)).body("{}").send().await.unwrap().status(), StatusCode::OK);
    // More batches of the same push ride on the ticket.
    assert_eq!(batch(&s, "upload").await.0, StatusCode::OK);
    // The receive-pack of that push too, which closes the ticket.
    s.post("/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/main")])).await.text().await.unwrap();
    assert_eq!(s.approver.calls().len(), 1);
    let seen = s.up.requests();
    assert_eq!(&seen[1].body[..], b"abc");
    assert!(seen.iter().all(|r| r.auth().is_some_and(|a| a.starts_with("Basic "))));
    // The next push asks again.
    s.post("/g/r.git/git-receive-pack", push_body(&[(A, B, "refs/heads/main")])).await.text().await.unwrap();
    assert_eq!(s.approver.calls().len(), 2);
}

#[tokio::test]
async fn a_denied_upload_batch_uploads_nothing() {
    let s = lfs_setup(false).await;
    let (status, v) = batch(&s, "upload").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(v["message"].as_str().unwrap().contains("git push writes to remote"), "{v}");
    assert!(s.up.requests().is_empty());
    let put = super::tests::client()
        .put(s.url("/g/r.git/gitlab-lfs/objects/abc/3"))
        .basic_auth("puppeteer", Some(&s.h.credential))
        .body("abc")
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::NOT_FOUND);
    assert!(s.up.requests().is_empty());
}

#[tokio::test]
async fn lock_verify_and_list_are_allowed_and_a_lock_write_asks() {
    let s = lfs_setup(false).await;
    assert_eq!(s.post("/g/r.git/info/lfs/locks/verify", b"{}".to_vec()).await.status(), StatusCode::OK);
    assert_eq!(s.get("/g/r.git/info/lfs/locks?path=a.bin").await.status(), StatusCode::OK);
    assert!(s.approver.calls().is_empty());
    assert_eq!(s.up.requests()[1].uri, "/g/r.git/info/lfs/locks?path=a.bin");
    let lock = s.post("/g/r.git/info/lfs/locks", br#"{"path":"a.bin"}"#.to_vec()).await;
    assert_eq!(lock.status(), StatusCode::FORBIDDEN);
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0[0], "lfs-lock");
    assert_eq!(s.up.requests().len(), 2);
}

const FEATURE: &str = "refs/heads/feature";

async fn push(s: &Setup, refs: &[(&str, &str, &str)]) {
    s.post("/g/r.git/git-receive-pack", push_body(refs)).await.text().await.unwrap();
}

#[tokio::test]
async fn a_ticket_for_one_ref_does_not_let_a_push_to_another_through() {
    let s = lfs_setup(true).await;
    assert_eq!(batch_for(&s, "upload", Some(FEATURE)).await.0, StatusCode::OK);
    push(&s, &[(A, B, "refs/heads/main")]).await;
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].0[2], "refs/heads/main");
}

#[tokio::test]
async fn a_push_of_the_approved_ref_and_another_asks() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", Some(FEATURE)).await;
    push(&s, &[(A, B, FEATURE), (A, B, "refs/heads/main")]).await;
    assert_eq!(s.approver.calls().len(), 2);
}

#[tokio::test]
async fn a_batch_for_a_new_ref_asks_and_adds_it_to_the_ticket() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", Some(FEATURE)).await;
    // Same ref, and a ref-less batch (objects only): no new prompt.
    batch_for(&s, "upload", Some(FEATURE)).await;
    batch_for(&s, "upload", None).await;
    assert_eq!(s.approver.calls().len(), 1);
    batch_for(&s, "upload", Some("refs/heads/other")).await;
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].0[2], "refs/heads/other");
    push(&s, &[(A, B, FEATURE), (A, B, "refs/heads/other")]).await;
    assert_eq!(s.approver.calls().len(), 2);
}

#[tokio::test]
async fn a_mismatched_push_consumes_the_ticket() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", Some(FEATURE)).await;
    push(&s, &[(A, B, "refs/heads/main")]).await;
    push(&s, &[(A, B, FEATURE)]).await;
    assert_eq!(s.approver.calls().len(), 3);
}

#[tokio::test]
async fn a_ticket_without_a_ref_covers_no_push() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", None).await;
    batch_for(&s, "upload", None).await;
    assert_eq!(s.approver.calls().len(), 1);
    push(&s, &[(A, B, "refs/heads/main")]).await;
    assert_eq!(s.approver.calls().len(), 2);
}

#[tokio::test]
async fn deleting_the_approved_ref_asks() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", Some(FEATURE)).await;
    push(&s, &[(A, "0000000000000000000000000000000000000000", FEATURE)]).await;
    let calls = s.approver.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].0[2], "refs/heads/feature (delete)");
}

#[tokio::test]
async fn an_unreadable_push_asks_and_consumes_the_ticket() {
    let s = lfs_setup(true).await;
    batch_for(&s, "upload", Some(FEATURE)).await;
    let resp = super::tests::client()
        .post(s.url("/g/r.git/git-receive-pack"))
        .basic_auth("puppeteer", Some(&s.h.credential))
        .header("content-encoding", "gzip")
        .body(push_body(&[(A, B, FEATURE)]))
        .send()
        .await
        .unwrap();
    resp.text().await.unwrap();
    assert_eq!(s.approver.calls().len(), 2);
    push(&s, &[(A, B, FEATURE)]).await;
    assert_eq!(s.approver.calls().len(), 3);
}
