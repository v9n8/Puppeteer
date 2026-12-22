//! Attachments of a Discord thread: CDN only, no token, the shared file safety, recovery of an
//! expired CDN link; and Discord rows working with Slack off.

use super::bot_tests::Env;
use super::fake::{msg, Reply, GUILD, THREAD};
use super::link::canonical;
use crate::commands::discord_bot as cmd;
use super::fetch::DiscordCdn;
use crate::slack_threads::files::Downloader;
use crate::slack_threads::open_file::open_target;
use crate::slack_threads::store::{self, SlackFile, SlackThreadView};
use crate::slack_threads::tests::set_slack;
use serde_json::{json, Value};
use std::path::{Component, Path};

fn attachment(id: u64, filename: &str, url: &str, size: i64) -> Value {
    json!({ "id": id.to_string(), "filename": filename, "size": size, "url": url, "content_type": "application/octet-stream" })
}

fn with_files(id: u64, files: Vec<Value>) -> Value {
    let mut m = msg(id, "files");
    m["attachments"] = Value::Array(files);
    m
}

async fn added(env: &Env) -> String {
    let id = cmd::add_thread(&env.state, &canonical(GUILD, THREAD), None).await.unwrap().id;
    env.state.run_one(&id, false).await;
    id
}

async fn view(env: &Env, id: &str) -> SlackThreadView {
    store::get_view(&env.db, &env.dir, id).await.unwrap()
}

fn file<'a>(v: &'a SlackThreadView, slack_id: &str) -> &'a SlackFile {
    v.files.iter().find(|f| f.slack_file_id.as_deref() == Some(slack_id)).unwrap()
}

#[tokio::test]
async fn files_download_without_authorization_from_cdn_hosts_only() {
    let env = Env::new().await;
    let o = &env.fake.origin;
    env.fake.add_file("/cdn/attachments/1/11/report.pdf?ex=1&is=2&hm=3", b"%PDF-1.4 report");
    env.fake.set_thread(
        THREAD,
        vec![with_files(
            THREAD + 10,
            vec![
                attachment(11, "report.pdf", &format!("{o}/cdn/attachments/1/11/report.pdf?ex=1&is=2&hm=3"), 15),
                attachment(12, "x.png", "https://evil.example/x.png", 4),
                attachment(13, "y.png", "http://cdn.discordapp.com/attachments/1/13/y.png", 4),
            ],
        )],
    );
    let id = added(&env).await;
    let v = view(&env, &id).await;
    assert_eq!(file(&v, "dc11").download_status, "done");
    for other in ["dc12", "dc13"] {
        let f = file(&v, other);
        assert_eq!(f.download_status, "unavailable", "{other}");
        assert!(f.file_path.is_none());
    }
    let cdn: Vec<_> = env.fake.requests().into_iter().filter(|r| r.path.starts_with("/cdn/attachments/")).collect();
    assert_eq!(cdn.len(), 1);
    assert!(cdn.iter().all(|r| r.auth.is_none() && r.method == "GET"), "the CDN never gets the token");
    assert_eq!(v.messages[0].file_ids.len(), 3);
}

#[tokio::test]
async fn risky_attachments_are_flagged_and_not_opened() {
    let env = Env::new().await;
    let names = ["x.exe", "X.EXE.", "a.app", "b.desktop", "run.command", "l.lnk"];
    let mut files = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let id = 21 + i as u64;
        let path = format!("/cdn/attachments/1/{id}/f");
        env.fake.add_file(&path, b"MZ fake");
        files.push(attachment(id, name, &format!("{}{path}", env.fake.origin), 7));
    }
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, files)]);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    for (i, name) in names.iter().enumerate() {
        let f = file(&v, &format!("dc{}", 21 + i));
        assert!(f.is_risky, "{name}");
        assert_eq!(open_target(&env.dir, f).unwrap_err().code, "risky_file", "{name}");
    }
}

#[tokio::test]
async fn files_over_the_slack_limits_are_too_large_and_not_requested() {
    let env = Env::new().await;
    let url = format!("{}/cdn/attachments/1/51/big.bin", env.fake.origin);
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, vec![attachment(51, "big.bin", &url, 101 * 1024 * 1024)])]);
    let id = added(&env).await;
    assert_eq!(file(&view(&env, &id).await, "dc51").download_status, "too_large");
    assert_eq!(env.fake.count("/cdn/attachments/"), 0);
}

#[tokio::test]
async fn attachment_lands_under_slack_threads_with_a_safe_name() {
    let env = Env::new().await;
    env.fake.add_file("/cdn/attachments/1/31/a.txt", b"hello");
    let url = format!("{}/cdn/attachments/1/31/a.txt", env.fake.origin);
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, vec![attachment(31, "../../evil:name?.txt", &url, 5)])]);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    let f = file(&v, "dc31");
    assert_eq!(f.download_status, "done");
    let path = Path::new(f.file_path.as_deref().unwrap());
    let rest = path.strip_prefix(env.dir.join(store::THREADS_DIR)).expect("under slack-threads");
    assert!(rest.components().all(|c| matches!(c, Component::Normal(_))), "{path:?}");
    assert_eq!(std::fs::read(path).unwrap(), b"hello");
    open_target(&env.dir, f).unwrap();
}

#[tokio::test]
async fn expired_cdn_url_errors_then_recovers_on_refresh() {
    let env = Env::new().await;
    let url = format!("{}/cdn/attachments/1/41/log.txt?ex=old", env.fake.origin);
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, vec![attachment(41, "log.txt", &url, 3)])]);
    let id = added(&env).await;
    let f = file(&view(&env, &id).await, "dc41").clone();
    assert_eq!(f.download_status, "error");
    let error = f.download_error.unwrap_or_default();
    assert!(!error.contains("ex=old") && !error.contains("/cdn/"), "no signed URL in the error: {error}");
    // A refresh fetches the message again, with a fresh link.
    env.fake.add_file("/cdn/attachments/1/41/log.txt?ex=new", b"log");
    let fresh = format!("{}/cdn/attachments/1/41/log.txt?ex=new", env.fake.origin);
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, vec![attachment(41, "log.txt", &fresh, 3)])]);
    env.state.refresh(&id).await.unwrap();
    env.state.run_one(&id, false).await;
    assert_eq!(file(&view(&env, &id).await, "dc41").download_status, "done");
}

#[tokio::test]
async fn discord_rows_work_with_slack_off() {
    let env = Env::new().await;
    set_slack(&env.db, false).await;
    env.fake.set_thread(THREAD, vec![msg(THREAD + 10, "hello")]);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    assert_eq!((v.summary.fetch_status.as_str(), v.messages.len()), ("ready", 1));
}

#[tokio::test]
async fn cdn_redirects_leave_neither_the_cdn_hosts_nor_the_test_origin() {
    let env = Env::new().await;
    // Off the allowed hosts: the redirect is not followed, the download fails, no file.
    let path = "/cdn/attachments/1/61/moved.txt";
    env.fake.fix(path, Reply::json(302, json!({})).header("location", "http://127.0.0.1:9/elsewhere.txt"));
    let url = format!("{}{path}", env.fake.origin);
    env.fake.set_thread(THREAD, vec![with_files(THREAD + 10, vec![attachment(61, "moved.txt", &url, 3)])]);
    let id = added(&env).await;
    let f = file(&view(&env, &id).await, "dc61").clone();
    assert_eq!((f.download_status.as_str(), f.file_path), ("error", None));
    // The client itself: built with the redirect policy, or not at all (no default fallback).
    let cdn = DiscordCdn::new(&env.state.ctx().discord).expect("the CDN client builds");
    let resp = cdn.get(&url).await.unwrap();
    assert_eq!(resp.status().as_u16(), 302, "the redirect came back unfollowed");
}
