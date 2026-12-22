//! Real `git` (and the shipped credential helper) against the proxy, which
//! fronts a fake TLS upstream running `git http-backend`. Unix only: the
//! helper is a `#!/usr/bin/env node` script and Windows runs it through Git's
//! `sh` (MANUAL there). Skipped, with the reason printed, when `git`,
//! `git http-backend` or `node` is missing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::response::Response;

use super::testutil::{fake_upstream, handler, harness, test_ca, Seen};
use super::tests::{link_gitlab, GL_PAT};
use super::wiring::{config_env, no_proxy_env, rewrites_for};
use crate::runs::broker::approver::Approver;
use crate::runs::broker::tests::mem_db;
use crate::runs::broker::{token, BrokerRequest};

/// A temp dir removed however the test ends.
struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on_path(bin: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(bin)).find(|p| p.is_file())
}

fn http_backend() -> Option<PathBuf> {
    let out = Command::new("git").arg("--exec-path").output().ok()?;
    let p = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()).join("git-http-backend");
    p.is_file().then_some(p)
}

fn helper_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../sidecar-proxy/git-credential-puppeteer")
}

/// `git <args>` in `cwd` with a clean env plus `env`; (ok, stdout, stderr).
fn git(cwd: &Path, env: &[(String, String)], args: &[&str], stdin: Option<&str>) -> (bool, String, String) {
    use std::io::Write;
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd).args(args).env_clear();
    for k in ["PATH", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.envs(env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// The fake upstream: `git http-backend` as CGI over `root`.
fn backend(root: PathBuf, bin: PathBuf) -> super::testutil::Handler {
    handler(move |s: Seen| {
        let (root, bin) = (root.clone(), bin.clone());
        async move {
            let (path, query) = s.uri.split_once('?').unwrap_or((s.uri.as_str(), ""));
            let mut cmd = tokio::process::Command::new(bin);
            cmd.env_clear()
                .env("GIT_PROJECT_ROOT", &root)
                .env("GIT_HTTP_EXPORT_ALL", "1")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &root)
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("REMOTE_USER", "puppeteer-test")
                .env("PATH_INFO", path)
                .env("QUERY_STRING", query)
                .env("REQUEST_METHOD", s.method.as_str())
                .env("CONTENT_LENGTH", s.body.len().to_string());
            for (h, var) in [("content-type", "CONTENT_TYPE"), ("content-encoding", "HTTP_CONTENT_ENCODING"), ("git-protocol", "GIT_PROTOCOL")] {
                if let Some(v) = s.headers.get(h).and_then(|v| v.to_str().ok()) {
                    cmd.env(var, v);
                }
            }
            cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true);
            let mut child = cmd.spawn().unwrap();
            let mut stdin = child.stdin.take().unwrap();
            let body = s.body.clone();
            let writer = tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let _ = stdin.write_all(&body).await;
            });
            let out = child.wait_with_output().await.unwrap();
            let _ = writer.await;
            let split = out.stdout.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4)).or_else(|| out.stdout.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2)));
            let (head, rest) = match split {
                Some((i, n)) => (String::from_utf8_lossy(&out.stdout[..i]).into_owned(), out.stdout[i + n..].to_vec()),
                None => (String::new(), out.stdout),
            };
            let mut resp = Response::builder();
            for line in head.lines() {
                let Some((k, v)) = line.split_once(':') else { continue };
                if k.eq_ignore_ascii_case("status") {
                    resp = resp.status(v.trim()[..3].parse::<u16>().unwrap_or(500));
                } else {
                    resp = resp.header(k.trim(), v.trim());
                }
            }
            resp.body(Body::from(rest)).unwrap()
        }
    })
}

/// Records each push prompt; its answer can be switched.
struct Switch {
    allow: AtomicBool,
    calls: Mutex<Vec<Vec<String>>>,
}

#[async_trait]
impl Approver for Switch {
    async fn approve(&self, req: &BrokerRequest, _reason: &str) -> bool {
        self.calls.lock().unwrap().push(req.argv.clone());
        self.allow.load(Ordering::SeqCst)
    }
}

// git runs blocking on the test thread; the proxy and upstream need other workers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_git_fetches_freely_and_every_push_asks_once() {
    let (Some(_), Some(backend_bin), Some(_)) = (on_path("git"), http_backend(), on_path("node")) else {
        eprintln!("SKIPPED real_git e2e: needs git, git http-backend and node on PATH");
        return;
    };
    let tmp = TempDir(std::env::temp_dir().join(format!("pp-au08-{}", uuid::Uuid::new_v4().simple())));
    let (root, home, seed, work) = (tmp.0.join("srv"), tmp.0.join("home"), tmp.0.join("seed"), tmp.0.join("work"));
    for d in [&root, &home, &seed] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(home.join(".gitconfig"), "").unwrap();
    let base_env: Vec<(String, String)> = vec![
        ("HOME".into(), home.to_string_lossy().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join(".gitconfig").to_string_lossy().into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GIT_AUTHOR_NAME".into(), "t".into()),
        ("GIT_AUTHOR_EMAIL".into(), "t@t".into()),
        ("GIT_COMMITTER_NAME".into(), "t".into()),
        ("GIT_COMMITTER_EMAIL".into(), "t@t".into()),
    ];
    // The upstream repo, with one commit on main.
    let bare = root.join("g/r.git");
    assert!(git(&tmp.0, &base_env, &["init", "-q", "--bare", "-b", "main", &bare.to_string_lossy()], None).0);
    assert!(git(&seed, &base_env, &["init", "-q", "-b", "main"], None).0);
    std::fs::write(seed.join("a.txt"), "one\n").unwrap();
    assert!(git(&seed, &base_env, &["add", "a.txt"], None).0);
    assert!(git(&seed, &base_env, &["commit", "-q", "-m", "one"], None).0);
    assert!(git(&seed, &base_env, &["push", "-q", &bare.to_string_lossy(), "main"], None).0);

    let ca = test_ca();
    let up = fake_upstream(&ca, backend(root.clone(), backend_bin)).await;
    let db = mem_db().await;
    link_gitlab(&db, &up.authority()).await;
    let approver = Arc::new(Switch { allow: AtomicBool::new(false), calls: Mutex::new(Vec::new()) });
    let h = harness(db.clone(), approver.clone(), &ca, &[]).await;

    // The run's env, as `wire_git_config` + `wiring::wire` build it.
    let accounts = token::gitlab_accounts_for(&db, "p1").await.unwrap();
    let mut env = base_env.clone();
    env.extend([
        ("GIT_CONFIG_KEY_0".into(), "credential.helper".into()),
        ("GIT_CONFIG_VALUE_0".into(), String::new()),
        ("GIT_CONFIG_KEY_1".into(), "credential.helper".into()),
        ("GIT_CONFIG_VALUE_1".into(), helper_path().to_string_lossy().into()),
        ("GIT_CONFIG_KEY_2".into(), "credential.useHttpPath".into()),
        ("GIT_CONFIG_VALUE_2".into(), "false".into()),
        ("PUPPETEER_PROXY_URL".into(), h.base()),
        ("PUPPETEER_PROXY_TOKEN".into(), h.credential.clone()),
    ]);
    env.extend(config_env(3, &h.base(), &rewrites_for(&accounts)));
    env.extend(no_proxy_env(None, None));
    // A user who routes git through a proxy (here a dead one): the loopback
    // proxy URL must never go there.
    let dead = "http://127.0.0.1:9";
    for k in ["http_proxy", "https_proxy", "ALL_PROXY", "all_proxy"] {
        env.push((k.into(), dead.into()));
    }
    std::fs::write(home.join(".gitconfig"), format!("[http]\n\tproxy = {dead}\n")).unwrap();
    let remote = format!("https://{}/g/r.git", up.authority());
    let no_secret = |out: &str, err: &str| assert!(!out.contains(GL_PAT) && !err.contains(GL_PAT), "{out}\n{err}");

    // Clone / ls-remote / fetch: no prompt.
    let (ok, out, err) = git(&tmp.0, &env, &["clone", "-q", &remote, &work.to_string_lossy()], None);
    assert!(ok, "clone: {err}");
    no_secret(&out, &err);
    let (ok, out, err) = git(&work, &env, &["ls-remote", "origin"], None);
    assert!(ok && out.contains("refs/heads/main"), "{err}");
    assert!(git(&work, &env, &["fetch", "-q"], None).0);
    // The git config entry alone already keeps git off those proxies.
    let no_np: Vec<(String, String)> = env.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("no_proxy")).cloned().collect();
    let (ok, _, err) = git(&work, &no_np, &["ls-remote", "origin"], None);
    assert!(ok, "without NO_PROXY: {err}");
    assert!(approver.calls.lock().unwrap().is_empty());
    let (_, remotes, _) = git(&work, &env, &["remote", "-v"], None);
    assert!(remotes.contains(&format!("{}/git/{}/g/r.git", h.base(), up.authority())), "{remotes}");
    assert!(!remotes.contains(&h.credential));
    let auths: Vec<Option<String>> = up.requests().iter().map(|s| s.auth()).collect();
    let want = format!("Basic {}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("me:{GL_PAT}")));
    assert!(!auths.is_empty() && auths.iter().all(|a| a.as_deref() == Some(want.as_str())), "{auths:?}");

    // An unknown account selector: git shows the proxy's reason.
    let mut picked = env.clone();
    picked.push(("PUPPETEER_GIT_ACCOUNT".into(), "nope".into()));
    let (ok, _, err) = git(&work, &picked, &["ls-remote", "origin"], None);
    assert!(!ok && err.contains("remote error: unknown_git_account") && err.contains("\"corp\" (@me)"), "{err}");

    // A denied push fails with the reason and changes nothing upstream.
    std::fs::write(work.join("a.txt"), "two\n").unwrap();
    assert!(git(&work, &env, &["commit", "-qam", "two"], None).0);
    let before = git(&bare, &base_env, &["rev-parse", "main"], None).1;
    let (ok, out, err) = git(&work, &env, &["push", "origin", "main"], None);
    assert!(!ok, "push must fail when denied");
    assert!(err.contains("[remote rejected] main -> main (git push writes to remote — needs confirmation"), "{err}");
    no_secret(&out, &err);
    assert_eq!(git(&bare, &base_env, &["rev-parse", "main"], None).1, before);
    assert_eq!(approver.calls.lock().unwrap().len(), 1);

    // Allowed: exactly one more prompt, naming host, repo and ref.
    approver.allow.store(true, Ordering::SeqCst);
    let (ok, out, err) = git(&work, &env, &["push", "origin", "main"], None);
    assert!(ok, "push: {err}");
    no_secret(&out, &err);
    let calls = approver.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1], ["push", &format!("{}/g/r.git", up.authority()), "refs/heads/main"]);
    assert_eq!(git(&bare, &base_env, &["rev-parse", "main"], None).1, git(&work, &base_env, &["rev-parse", "HEAD"], None).1);

    // `git credential fill` for the upstream (or github.com) prints no PAT.
    for host in [up.authority(), "github.com".to_string()] {
        let (_, out, err) = git(&work, &env, &["credential", "fill"], Some(&format!("protocol=https\nhost={host}\n\n")));
        assert!(!out.contains("password=") || !out.contains(GL_PAT), "{out}");
        no_secret(&out, &err);
        assert!(!out.contains(&h.credential), "the proxy credential is only for the proxy: {out}");
    }

    // A user's own same-length `insteadOf` for that host wins over the run's
    // (git keeps the first longest match; command-line entries come last):
    // that remote then stays off the proxy.
    std::fs::write(home.join(".gitconfig"), format!("[url \"file:///nonexistent-au08/\"]\n\tinsteadOf = https://{}/\n", up.authority())).unwrap();
    let seen = up.requests().len();
    let (ok, _, _) = git(&tmp.0, &env, &["ls-remote", &remote], None);
    assert!(!ok);
    assert_eq!(up.requests().len(), seen, "the user's rewrite won, the proxy saw nothing");
}

// AC-15: the run's git wiring never reaches gh / glab, which the app spawns
// with its own env, so they still see the real remote.
#[tokio::test]
async fn gh_and_glab_children_get_no_git_wiring_and_see_the_real_remote() {
    use crate::runs::broker::approver::DenyAllApprover;
    use crate::runs::broker::exec::tests::{exchange, tool_dir};
    use crate::runs::broker::exec::ExecConfig;
    use crate::runs::broker::tests::{connect, test_socket_label, StaticResolver};
    use crate::runs::broker::{start_broker, ApproverResolver, BrokerConfig};
    let Some(git_bin) = on_path("git") else {
        eprintln!("SKIPPED AC-15 re-check: needs git on PATH");
        return;
    };
    let tmp = TempDir(std::env::temp_dir().join(format!("pp-au08-{}", uuid::Uuid::new_v4().simple())));
    let repo = std::fs::canonicalize({
        std::fs::create_dir_all(&tmp.0).unwrap();
        &tmp.0
    })
    .unwrap();
    assert!(git(&repo, &[], &["init", "-q"], None).0);
    assert!(git(&repo, &[], &["remote", "add", "origin", "https://git.corp.io/g/r.git"], None).0);

    let db = mem_db().await;
    let id = format!("gl-{}", uuid::Uuid::new_v4().simple());
    let _ = crate::secrets::set_gitlab_account_pat(&id, GL_PAT);
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username) VALUES (?, 'corp', 'https://git.corp.io', 'me')").bind(&id).execute(&db).await.unwrap();
    let gh = format!("gh-{}", uuid::Uuid::new_v4().simple());
    let _ = crate::secrets::set_account_pat(&gh, "ghp_FIXTUREau08ac15000000001");
    sqlx::query("INSERT INTO github_accounts (id, label, username) VALUES (?, 'main', 'me')").bind(&gh).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id, github_account_id) VALUES ('p1', ?, ?)").bind(&id).bind(&gh).execute(&db).await.unwrap();
    let mut accounts = token::github_accounts_for(&db, "p1", None).await.unwrap();
    accounts.extend(token::gitlab_accounts_for(&db, "p1").await.unwrap());
    let tools = tool_dir(&[("gh", "exec /usr/bin/env"), ("glab", "exec /usr/bin/env")]);
    let _tools = TempDir(PathBuf::from(&tools));
    let search_path = format!("{tools}:{}", git_bin.parent().unwrap().display());
    let resolver: Arc<dyn ApproverResolver> = Arc::new(StaticResolver(Arc::new(DenyAllApprover)));
    let exec = ExecConfig { search_path: Some(search_path), ..Default::default() };
    let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec }).await.unwrap();

    // The run env the agent's shell has, sent as the request env.
    let mut run_env: serde_json::Map<String, serde_json::Value> =
        config_env(3, "http://127.0.0.1:9", &rewrites_for(&accounts)).into_iter().map(|(k, v)| (k, v.into())).collect();
    run_env.insert("PUPPETEER_PROXY_URL".into(), "http://127.0.0.1:9".into());
    run_env.insert("PUPPETEER_PROXY_TOKEN".into(), "proxy-cred".into());
    run_env.insert("GIT_CONFIG_KEY_0".into(), "credential.helper".into());
    for (tool, argv) in [("glab", r#"["mr","list"]"#), ("gh", r#"["pr","list"]"#)] {
        let req = format!(
            r#"{{"project_id":"p1","run_id":"r1","tool":"{tool}","argv":{argv},"op":"exec","cwd":{},"env":{}}}"#,
            serde_json::Value::from(repo.to_string_lossy().into_owned()),
            serde_json::Value::Object(run_env.clone())
        );
        let reply = exchange(connect(&handle.path).await, &req).await;
        assert_eq!(reply.decision, "allow", "{tool}: {:?}", reply.reason);
        assert!(!reply.env.is_empty(), "{tool} printed its env");
        let keys: Vec<&String> = reply.env.keys().filter(|k| k.starts_with("GIT_") || k.starts_with("PUPPETEER_")).collect();
        assert!(keys.is_empty(), "{tool}: {keys:?}");
        if tool == "glab" {
            // The account of the real origin host (`git remote get-url origin` runs
            // with the app's env); a rewritten origin would match no account.
            reply.child_env_is("GITLAB_HOST", Some("https://git.corp.io"));
        }
    }
}
