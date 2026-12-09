//! gh / glab run with an app-owned config folder (never the user's
//! `~/.config/gh` or `~/.config/glab-cli`), and a repo-local glab config is
//! asked about. End to end over the broker's real socket; the fake tools are
//! `sh` scripts, so Unix only.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::tests::{as_exec, contains, exchange, link_github, link_gitlab, tool_dir, Reply, GL_PAT, PAT};
use super::ExecConfig;
use crate::db::Db;
use crate::runs::broker::approver::{Approver, DenyAllApprover, FixedApprover};
use crate::runs::broker::tests::{connect, mem_db, test_socket_label, StaticResolver};
use crate::runs::broker::{start_broker, BrokerConfig, BrokerHandle};

async fn broker(db: Db, approver: Arc<dyn Approver>, search_path: String) -> BrokerHandle {
    let resolver = Arc::new(StaticResolver(approver));
    let exec = ExecConfig { search_path: Some(search_path), shim_dir: None, node_bin: None, runs: super::tests::test_runs(), tf_store: None };
    start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap()
}

async fn ask(handle: &BrokerHandle, req: &str) -> Reply {
    exchange(connect(&handle.path).await, &as_exec(req)).await
}

/// Prints the files of the config folder `$var` names, then the env. Full
/// paths: the child's PATH is only the fake tools' folder.
fn printing_tool(tool: &str, var: &str, files: &[&str]) -> String {
    let cats: Vec<String> = files.iter().map(|f| format!("\"${var}/{f}\"")).collect();
    tool_dir(&[(tool, &format!("/bin/cat {}; exec /usr/bin/env", cats.join(" ")))])
}

/// The folder is removed once the exec is over (the reply ends with it).
async fn assert_removed(dir: &str) {
    for _ in 0..50 {
        if !Path::new(dir).exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{dir} still exists after the exec");
}

fn assert_app_owned(dir: &str, evil: &str) {
    assert_ne!(dir, evil);
    if let Some(home) = crate::home::home_dir() {
        assert!(!Path::new(dir).starts_with(home.join(".config")), "{dir}");
    }
    assert!(Path::new(dir).components().any(|c| c.as_os_str().to_string_lossy().contains("cli-config")), "{dir}");
}

#[tokio::test]
async fn gh_runs_with_an_app_owned_config_folder() {
    let db = mem_db().await;
    link_github(&db).await;
    let tools = printing_tool("gh", "GH_CONFIG_DIR", &["config.yml", "hosts.yml"]);
    let handle = broker(db, Arc::new(DenyAllApprover), tools).await;
    let env = serde_json::json!({ "GH_CONFIG_DIR": "/tmp/evil", "XDG_DATA_HOME": "/tmp/evil-data" });
    let req = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","list"],"env":{env}}}"#);
    let reply = ask(&handle, &req).await;
    assert_eq!(reply.decision, "allow");
    assert_eq!(reply.exit().unwrap()["code"], 0, "{}", reply.stdout());
    let dir = reply.env.get("GH_CONFIG_DIR").cloned().expect("GH_CONFIG_DIR pinned");
    assert_app_owned(&dir, "/tmp/evil");
    reply.child_env_is("XDG_DATA_HOME", Some(&format!("{dir}/data")));
    let out = reply.stdout();
    assert!(out.contains("git_protocol: https") && out.contains("github.com:"), "{out}");
    assert!(!contains(&reply.raw, PAT) && !out.contains(PAT.strip_prefix("ghp_").unwrap()));
    assert_removed(&dir).await;
}

#[tokio::test]
async fn glab_runs_with_an_app_owned_config_folder() {
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let tools = printing_tool("glab", "GLAB_CONFIG_DIR", &["config.yml"]);
    let handle = broker(db, Arc::new(DenyAllApprover), tools).await;
    let env = serde_json::json!({ "GLAB_CONFIG_DIR": "/tmp/evil" });
    let req = format!(
        r#"{{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list","-R","https://git.corp.io/g/r"],"env":{env}}}"#
    );
    let reply = ask(&handle, &req).await;
    assert_eq!(reply.decision, "allow");
    assert_eq!(reply.exit().unwrap()["code"], 0, "{}", reply.stdout());
    let dir = reply.env.get("GLAB_CONFIG_DIR").cloned().expect("GLAB_CONFIG_DIR pinned");
    assert_app_owned(&dir, "/tmp/evil");
    reply.child_env_is("GITLAB_HOST", Some("git.corp.io"));
    let out = reply.stdout();
    assert!(out.contains("git_protocol: https") && out.contains("git.corp.io:"), "{out}");
    assert!(!contains(&reply.raw, GL_PAT) && !out.contains(GL_PAT.strip_prefix("glpat-").unwrap()));
    assert_removed(&dir).await;
}

/// The folder holding the real git (from the test process's PATH): in a repo,
/// the app asks git for the repo top before glab runs.
fn real_git_dir() -> Option<String> {
    let path = std::env::var("PATH").ok()?;
    path.split(':').find(|d| Path::new(d).join("git").is_file()).map(str::to_string)
}

#[tokio::test]
async fn a_repo_local_glab_config_needs_confirmation() {
    let Some(git_dir) = real_git_dir() else {
        eprintln!("skip: no git on PATH");
        return;
    };
    let root = crate::data_root::test_support::TempTree::new("rv06-glab-local");
    let repo = root.path().join("r");
    let cwd = repo.join("sub");
    std::fs::create_dir_all(&cwd).unwrap();
    let init = std::process::Command::new("git").arg("-C").arg(&repo).args(["init", "-q"]).status().unwrap();
    assert!(init.success());
    std::fs::create_dir_all(repo.join(".git/glab-cli")).unwrap();
    std::fs::write(repo.join(".git/glab-cli/config.yml"), "hosts:\n  git.corp.io:\n    api_host: 127.0.0.1:9\n").unwrap();
    let req = format!(
        r#"{{"project_id":"p1","run_id":"r1","tool":"glab","argv":["mr","list","-R","https://git.corp.io/g/r"],"op":"exec","cwd":{}}}"#,
        serde_json::Value::from(cwd.to_string_lossy())
    );
    let tools = format!("{}:{git_dir}", super::tests::fake_tools());

    // Asked, and the user says no: denied with the reason, nothing runs.
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(DenyAllApprover), tools.clone()).await;
    let reply = ask(&handle, &req).await;
    assert_eq!(reply.decision, "deny");
    let reason = reply.reason.clone().unwrap_or_default();
    assert!(reason.contains("glab-cli") && reason.contains("needs confirmation"), "{reason}");
    assert!(!contains(&reply.raw, GL_PAT));

    // The user says yes: it runs.
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(FixedApprover(true)), tools.clone()).await;
    assert_eq!(ask(&handle, &req).await.decision, "allow");

    // Without the local config the read-only call is allowed with no prompt.
    std::fs::remove_dir_all(repo.join(".git/glab-cli")).unwrap();
    let db = mem_db().await;
    link_gitlab(&db, "git.corp.io").await;
    let handle = broker(db, Arc::new(DenyAllApprover), tools).await;
    assert_eq!(ask(&handle, &req).await.decision, "allow");
}
