//! aws runs with an app-owned HOME, so it never reads the user's
//! `~/.aws/cli/alias`. Driven through `grant` + `serve` (the DB path would
//! mint keys with the real aws); the fake tool is an `sh` script, so Unix only.
#![cfg(unix)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use tokio::io::AsyncReadExt;

use super::tests::{as_exec, tool_dir};
use super::{frame, grant, serve, Creds, ExecConfig};
use crate::runs::broker::approver::DenyAllApprover;
use crate::runs::broker::tests::StaticResolver;
use crate::runs::broker::token::ResolvedAwsCredentials;
use crate::runs::broker::{BoundedLines, BrokerRequest};

fn keys() -> ResolvedAwsCredentials {
    ResolvedAwsCredentials {
        account_label: "prod".into(),
        auth_method: "profile".into(),
        account_id: None,
        arn: None,
        region: "ap-northeast-1".into(),
        access_key_id: Some("AKIARV34FIXTURE".into()),
        secret_access_key: Some("RV34SECRETFIXTUREKEY".into()),
        session_token: Some("RV34SESSIONFIXTURE".into()),
        profile_name: None,
    }
}

/// Grant and serve one aws request; the child's stdout.
async fn run_aws(script: &str, request_env: serde_json::Value) -> String {
    let cfg = ExecConfig { search_path: Some(tool_dir(&[("aws", script)])), shim_dir: None, node_bin: None, runs: super::tests::test_runs(), tf_store: None };
    let line = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"aws","argv":["s3","ls"],"env":{request_env}}}"#);
    let req: BrokerRequest = serde_json::from_str(&as_exec(&line)).unwrap();
    let mut granted = None;
    let resp = grant(&mut granted, req, Creds::aws(keys()));
    assert_eq!(resp.decision, "allow", "{:?}", resp.reason);
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (server_r, server_w) = tokio::io::split(server);
    // The client's write half stays open: its end would kill the child.
    let (mut client_r, _client_w) = tokio::io::split(client);
    let resolver = StaticResolver(Arc::new(DenyAllApprover));
    let mut raw = Vec::new();
    let (served, read) = tokio::join!(
        serve(granted.unwrap(), BoundedLines::new(server_r), false, server_w, &cfg, &resolver),
        client_r.read_to_end(&mut raw),
    );
    served.unwrap();
    read.unwrap();
    let mut out = Vec::new();
    while let Some(f) = frame::decode_app(&mut raw).unwrap() {
        if f.kind == frame::STDOUT {
            out.extend_from_slice(&f.payload);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn aws_runs_with_an_app_owned_home_without_the_users_alias() {
    let script = r#"/usr/bin/env; /bin/cat "$HOME/.aws/cli/alias" 2>/dev/null || echo NO_ALIAS"#;
    let evil = serde_json::json!({ "HOME": "/tmp/evil", "USERPROFILE": "/tmp/evil", "AWS_LOGIN_CACHE_DIRECTORY": "/tmp/evil" });
    let out = run_aws(script, evil).await;
    let env: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
    let home = env.get("HOME").copied().expect("HOME set");
    assert_ne!(home, "/tmp/evil");
    if let Some(real) = crate::home::home_dir() {
        assert_ne!(Path::new(home), real.as_path(), "the child must not see the user's home");
    }
    let name = Path::new(home).file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("aws-"), "{home}");
    assert_eq!(env.get("USERPROFILE").copied(), Some(home));
    for key in ["HOMEDRIVE", "HOMEPATH", "AWS_LOGIN_CACHE_DIRECTORY"] {
        assert!(!env.contains_key(key), "{key} in {out}");
    }
    assert_eq!(env.get("AWS_ACCESS_KEY_ID").copied(), Some("AKIARV34FIXTURE"));
    assert_eq!(env.get("AWS_EC2_METADATA_DISABLED").copied(), Some("true"));
    assert!(out.lines().any(|l| l == "NO_ALIAS"), "{out}");
    assert!(!Path::new(home).exists(), "{home} is removed when the exec ends");
}
