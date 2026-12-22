use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::commit::{checked_paths, commit, draft_specs, commit_args, stage_args, unstage_args, CommitResult};
use super::pr::{base_name, find_template};
use super::push::{push_args, push_env, removed_vars, valid_branch_name, ProxyPush};
use super::remote::{bare_host, display_url, parse_remote, provider, Provider, Remote, Transport};
use super::work_diff;
use crate::gitx::{ChangedFile, FileStatus};
use crate::runs::broker::token::GitAccount;

// ---- remote URLs ----

fn remote(host: &str, authority: &str, transport: Transport, owner: &str, repo: &str, user: Option<&str>, has_password: bool) -> Remote {
    Remote {
        host: host.into(),
        authority: authority.into(),
        transport,
        owner: owner.into(),
        repo: repo.into(),
        user: user.map(str::to_string),
        has_password,
    }
}

#[test]
fn github_and_gitlab_remotes_parse_in_every_form() {
    use Transport::{Https, Ssh};
    assert_eq!(parse_remote("https://github.com/o/r.git"), remote("github.com", "github.com", Https, "o", "r", None, false));
    assert_eq!(parse_remote("https://github.com/o/r/"), remote("github.com", "github.com", Https, "o", "r", None, false));
    assert_eq!(parse_remote("ssh://git@github.com/o/r.git"), remote("github.com", "github.com", Ssh, "o", "r", Some("git"), false));
    assert_eq!(parse_remote("git@github.com:o/r.git"), remote("github.com", "github.com", Ssh, "o", "r", Some("git"), false));
    assert_eq!(
        parse_remote("https://GitLab.Corp.io:8443/group/sub/r.git"),
        remote("gitlab.corp.io", "gitlab.corp.io:8443", Https, "group/sub", "r", None, false)
    );
    assert_eq!(parse_remote("git@gitlab.com:g/r.git"), remote("gitlab.com", "gitlab.com", Ssh, "g", "r", Some("git"), false));
    assert!(parse_remote("https://u:p@github.com/o/r").has_password);
    assert_eq!(parse_remote("https://me@github.com/o/r").user.as_deref(), Some("me"));
    for other in ["http://github.com/o/r", "git://github.com/o/r", "/srv/repo.git", "C:\\repos\\r", "./r", "file:///srv/r", ""] {
        assert_eq!(parse_remote(other).transport, Transport::Other, "{other}");
    }
}

#[test]
fn only_the_real_hosts_are_github_or_gitlab() {
    let gl = vec!["gitlab.corp.io".to_string()];
    assert_eq!(provider("github.com", &gl), Provider::Github);
    assert_eq!(provider("ssh.github.com", &gl), Provider::Github);
    assert_eq!(provider("gitlab.com", &gl), Provider::Gitlab);
    assert_eq!(provider("gitlab.corp.io", &gl), Provider::Gitlab);
    for spoof in ["github.com.evil.io", "notgithub.com", "evilgithub.com", "gitlab.corp.io.evil.io", "bitbucket.org"] {
        assert_eq!(provider(spoof, &gl), Provider::Other, "{spoof}");
    }
    assert_eq!(bare_host("https://gitlab.corp.io:8443/"), "gitlab.corp.io");
    assert_eq!(bare_host("gitlab.com"), "gitlab.com");
}

#[test]
fn the_shown_url_has_no_credentials() {
    assert_eq!(display_url("https://u:ghp_secret@github.com/o/r.git"), "https://github.com/o/r.git");
    assert_eq!(display_url("https://ghp_token@github.com/o/r.git"), "https://github.com/o/r.git");
    assert_eq!(display_url("ssh://git@github.com/o/r.git"), "ssh://github.com/o/r.git");
    assert_eq!(display_url("git@github.com:o/r.git"), "git@github.com:o/r.git");
    assert!(!display_url("https://u:secret@[bad").contains("secret"));
}

// ---- push ----

#[test]
fn push_args_name_one_ref_and_no_option_can_slip_in() {
    assert_eq!(push_args("origin", "feat/x", true).unwrap(), ["push", "--no-follow-tags", "--set-upstream", "origin", "HEAD:refs/heads/feat/x"]);
    assert_eq!(push_args("origin", "feat/x", false).unwrap(), ["push", "--no-follow-tags", "origin", "HEAD:refs/heads/feat/x"]);
    assert!(push_args("--receive-pack=x", "b", false).is_err());
    assert!(push_args("", "b", false).is_err());
    assert!(push_args("origin", "-f", false).is_err());
}

#[test]
fn branch_names_follow_git_rules() {
    for ok in ["feat/x", "fix-1", "release/2026.12", "a@b"] {
        assert!(valid_branch_name(ok), "{ok}");
    }
    for bad in ["", "-x", "a..b", "a b", "x.lock", "x/", "/x", "x.", "@", "a@{b", "a~b", "a^b", "a:b", "a?b", "a*b", "a[b", "a\\b", "a//b", ".x", "a/.b", "a\tb"] {
        assert!(!valid_branch_name(bad), "{bad:?}");
    }
}

fn account(provider: &'static str, host: &str) -> GitAccount {
    GitAccount { provider, id: "acct-1".into(), label: "work".into(), username: Some("me".into()), email: None, host: host.into() }
}

fn proxy_push<'a>(helper: &'a Path, acct: &'a GitAccount, windows: bool) -> ProxyPush<'a> {
    ProxyPush {
        helper,
        proxy_url: "http://127.0.0.1:5000",
        credential: "ephemeral-proxy-credential",
        account: acct,
        base: 1,
        no_proxy: (Some("corp.local"), None),
        path: Some("/usr/bin".into()),
        windows,
    }
}

const PLANTED: &str = "ghp_PLANTED0000000000000000000000000000";

#[test]
fn a_push_env_carries_no_token_and_resets_inherited_helpers() {
    let acct = account("github", "github.com");
    let env = push_env(&proxy_push(Path::new("/shim/git-credential-puppeteer"), &acct, false));
    let removed = removed_vars();
    for key in ["GH_TOKEN", "GITHUB_TOKEN", "GITLAB_TOKEN", "GLAB_TOKEN", "GIT_ASKPASS", "SSH_ASKPASS", "PUPPETEER_GIT_ACCOUNT"] {
        assert!(removed.contains(&key), "{key}");
    }
    // The child env as `run_write` builds it: what the app inherited (a
    // planted PAT among it), minus the removed vars, then ours.
    let inherited = [("GH_TOKEN", PLANTED), ("GITHUB_TOKEN", PLANTED), ("GIT_ASKPASS", "/bin/askpass"), ("HOME", "/home/u")];
    let mut child: Vec<(OsString, OsString)> =
        inherited.iter().filter(|(k, _)| !removed.contains(k)).map(|(k, v)| (OsString::from(k), OsString::from(v))).collect();
    child.extend(env.iter().cloned());
    for (k, v) in &child {
        assert!(!v.to_string_lossy().contains(PLANTED), "{k:?} leaks the PAT");
    }
    let args = push_args("origin", "feat/x", true).unwrap();
    assert!(args.iter().all(|a| !a.contains(PLANTED) && !a.contains("ephemeral")));
    let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.to_string_lossy().into_owned());
    // Entry 0 (after the 1 inherited) resets the helper chain, entry 1 is ours.
    assert_eq!(get("GIT_CONFIG_KEY_1").as_deref(), Some("credential.helper"));
    assert_eq!(get("GIT_CONFIG_VALUE_1").as_deref(), Some(""));
    assert_eq!(get("GIT_CONFIG_VALUE_2").as_deref(), Some("/shim/git-credential-puppeteer"));
    assert_eq!(get("PUPPETEER_PROXY_TOKEN").as_deref(), Some("ephemeral-proxy-credential"));
    assert_eq!(get("PUPPETEER_PROXY_URL").as_deref(), Some("http://127.0.0.1:5000"));
    assert_eq!(get("NO_PROXY").as_deref(), Some("corp.local,127.0.0.1"));
    assert_eq!(get("PATH").as_deref(), Some("/usr/bin"));
    // Only the chosen account's host is rewritten to the proxy.
    let rewrites: Vec<String> = env.iter().map(|(_, v)| v.to_string_lossy().into_owned()).filter(|v| v.contains(".insteadOf")).collect();
    assert!(rewrites.iter().all(|k| k.contains("/git/github.com/") || k.contains("/git/@me/github.com/")), "{rewrites:?}");
    let count: usize = get("GIT_CONFIG_COUNT").unwrap().parse().unwrap();
    assert!(get(&format!("GIT_CONFIG_KEY_{}", count - 1)).is_some() && get(&format!("GIT_CONFIG_KEY_{count}")).is_none());
}

#[test]
fn the_proxy_credential_reaches_git_despite_the_removed_run_vars() {
    // The removed list names the run's proxy vars (a run's own credential
    // must not leak in); the push sets fresh ones under the same names, and
    // git must see those, or every HTTPS push fails at the helper.
    let acct = account("github", "github.com");
    let mut p = proxy_push(Path::new("/shim/git-credential-puppeteer"), &acct, false);
    p.base = 0;
    let env: Vec<(OsString, OsString)> = push_env(&p).into_iter().filter(|(k, _)| k != "PATH").collect();
    let probe = r#"alias.probe=!echo "$PUPPETEER_PROXY_URL|$PUPPETEER_PROXY_TOKEN""#;
    let out = crate::gitx::write::run_write(&std::env::temp_dir(), ["-c", probe, "probe"], &env, &removed_vars(), Duration::from_secs(30)).unwrap();
    assert!(out.success, "{}", out.combined());
    assert_eq!(out.stdout, "http://127.0.0.1:5000|ephemeral-proxy-credential");
}

#[test]
fn the_windows_helper_is_a_quoted_sh_command() {
    let acct = account("gitlab", "https://gitlab.corp.io:8443");
    let helper = PathBuf::from(r"\\?\C:\Users\A B\AppData\Local\Puppeteer\sidecar-proxy\git-credential-puppeteer");
    let env = push_env(&proxy_push(&helper, &acct, true));
    let value = env.iter().find(|(k, _)| k == "GIT_CONFIG_VALUE_2").map(|(_, v)| v.to_string_lossy().into_owned());
    assert_eq!(value.as_deref(), Some("!'C:/Users/A B/AppData/Local/Puppeteer/sidecar-proxy/git-credential-puppeteer'"));
    assert!(env.iter().any(|(_, v)| v.to_string_lossy() == "url.http://127.0.0.1:5000/git/gitlab.corp.io:8443/.insteadOf"));
}

// ---- commit ----

#[test]
fn the_commit_keeps_hooks_and_signing() {
    let args: Vec<String> = commit_args(Path::new("/tmp/msg.txt")).iter().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["commit", "-F", "/tmp/msg.txt"]);
    for forbidden in ["--no-verify", "-n", "--no-gpg-sign", "-c", "commit.gpgsign", "core.hooksPath", "--allow-empty"] {
        assert!(!args.iter().any(|a| a.contains(forbidden)), "{forbidden}");
    }
}

#[test]
fn staging_uses_literal_pathspecs_after_a_separator() {
    let specs = crate::gitx::write::literal_pathspecs(&["a.txt".to_string(), "-n".to_string()]);
    assert_eq!(stage_args(&specs), ["add", "-A", "--", ":(literal)a.txt", ":(literal)-n"]);
    assert_eq!(unstage_args(&specs, true), ["reset", "-q", "HEAD", "--", ":(literal)a.txt", ":(literal)-n"]);
    assert_eq!(unstage_args(&specs, false)[..5], ["rm", "--cached", "-q", "--ignore-unmatch", "--"]);
    let many: Vec<String> = (0..250).map(|i| format!("f{i}")).collect();
    let chunks: Vec<usize> = many.chunks(crate::gitx::write::PATHS_PER_CALL).map(<[String]>::len).collect();
    assert_eq!(chunks, [100, 100, 50]);
}

fn changed(path: &str, old: Option<&str>) -> ChangedFile {
    ChangedFile { path: path.into(), old_path: old.map(str::to_string), status: FileStatus::Modified, added: None, deleted: None }
}

#[test]
fn only_listed_paths_are_staged_and_a_rename_brings_its_old_path() {
    let files = [changed("a.txt", None), changed("new.txt", Some("old.txt")), changed("c.txt", None)];
    let got = checked_paths(&files, &["new.txt".into(), "a.txt".into(), "../../etc/passwd".into(), "old.txt".into()]);
    assert_eq!(got.into_iter().collect::<Vec<_>>(), ["a.txt", "new.txt", "old.txt"]);
}

#[test]
fn a_draft_describes_only_the_checked_files_even_with_a_rename() {
    let files = [changed("a.txt", None), changed("new.txt", Some("old.txt")), changed("c.txt", None)];
    // Two of three checked: the rename's old path must not make it look like all.
    let specs = draft_specs(&files, &["a.txt".into(), "new.txt".into()]).unwrap();
    assert_eq!(specs, [":(literal)a.txt", ":(literal)new.txt", ":(literal)old.txt"]);
    let all: Vec<String> = ["a.txt", "new.txt", "c.txt"].map(String::from).into();
    assert_eq!(draft_specs(&files, &all), Some(Vec::new()));
    assert_eq!(draft_specs(&files, &["zzz.txt".into()]), None);
}

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with one commit, an identity and no signing (test setup
/// only: the dialog's own commit never sets these), and `hook` as its
/// pre-commit hook.
fn repo_with_hook(hook: &str) -> Repo {
    let dir = std::env::temp_dir().join(format!("puppeteer-ship-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    for (k, v) in [("user.name", "t"), ("user.email", "t@t"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/hooks"), ("core.autocrlf", "false")] {
        git(&dir, &["config", k, v]);
    }
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let path = dir.join(".git").join("hooks").join("pre-commit");
    std::fs::write(&path, format!("#!/bin/sh\n{hook}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Repo(dir)
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

#[test]
fn a_failing_hook_shows_its_output_and_creates_no_commit() {
    let r = repo_with_hook("echo HOOK SAYS NO; exit 1");
    let head = git(&r.0, &["rev-parse", "HEAD"]);
    std::fs::write(r.0.join("a.txt"), "two\n").unwrap();
    let files = work_diff(&r.0, &[]).unwrap().files;
    let got = commit(&r.0, &files, &["a.txt".into()], "fix: change a", deadline()).unwrap();
    match got {
        CommitResult::HookFailed { output } => assert!(output.contains("HOOK SAYS NO"), "{output}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(git(&r.0, &["rev-parse", "HEAD"]), head);
    // The selection stays staged for the retry.
    assert_eq!(git(&r.0, &["diff", "--cached", "--name-only"]), "a.txt");
}

#[test]
fn a_passing_hook_commits_only_the_checked_files() {
    let r = repo_with_hook("exit 0");
    std::fs::write(r.0.join("a.txt"), "two\n").unwrap();
    std::fs::write(r.0.join("b [1].txt"), "new\n").unwrap();
    std::fs::write(r.0.join("c.txt"), "left out\n").unwrap();
    git(&r.0, &["add", "c.txt"]);
    let files = work_diff(&r.0, &[]).unwrap().files;
    let got = commit(&r.0, &files, &["a.txt".into(), "b [1].txt".into()], "feat: two files\n\nBody.", deadline()).unwrap();
    let (sha, short) = match got {
        CommitResult::Committed { sha, short } => (sha, short),
        other => panic!("{other:?}"),
    };
    assert_eq!(git(&r.0, &["rev-parse", "HEAD"]), sha);
    assert!(sha.starts_with(&short));
    assert_eq!(git(&r.0, &["show", "--name-only", "--format=", "HEAD"]), "a.txt\nb [1].txt");
    assert_eq!(git(&r.0, &["log", "-1", "--format=%B"]), "feat: two files\n\nBody.");
    // The unchecked file was unstaged, not lost.
    assert_eq!(std::fs::read_to_string(r.0.join("c.txt")).unwrap(), "left out\n");
    assert_eq!(git(&r.0, &["diff", "--cached", "--name-only"]), "");
}

// ---- PR ----

#[test]
fn the_pr_template_is_found_in_githubs_places() {
    let dir = std::env::temp_dir().join(format!("puppeteer-tpl-{}", uuid::Uuid::new_v4()));
    let r = Repo(dir.clone());
    std::fs::create_dir_all(dir.join(".github")).unwrap();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    assert_eq!(find_template(&dir), None);
    std::fs::write(dir.join("docs").join("pull_request_template.md"), "## Docs\n").unwrap();
    assert_eq!(find_template(&dir).as_deref(), Some("## Docs"));
    std::fs::write(dir.join("PULL_REQUEST_TEMPLATE.md"), "## Root\n").unwrap();
    assert_eq!(find_template(&dir).as_deref(), Some("## Root"));
    std::fs::write(dir.join(".github").join("PULL_REQUEST_TEMPLATE.md"), "## Summary\n\n## Test plan\n").unwrap();
    assert_eq!(find_template(&r.0).as_deref(), Some("## Summary\n\n## Test plan"));
    assert_eq!(base_name("origin/main", "origin"), "main");
    assert_eq!(base_name("master", "origin"), "master");
}

// ---- remote controller ----

#[test]
fn the_phone_cannot_commit_push_or_open_a_pr() {
    for name in [
        "git_ship_info",
        "git_ship_draft_message",
        "git_ship_commit",
        "git_ship_create_branch",
        "git_ship_push",
        "git_ship_draft_pr",
        "git_ship_create_pr",
    ] {
        assert!(!crate::remote::command::is_allowed_action(name), "{name}");
    }
}

// ---- push / PR pre-flight ----

fn https(authority: &str, user: Option<&str>, has_password: bool) -> Remote {
    let host = authority.split(':').next().unwrap();
    remote(host, authority, Transport::Https, "o", "r", user, has_password)
}

#[test]
fn every_push_preflight_refusal_names_its_reason() {
    use super::checks::{account_preflight, https_preflight, pick_chosen};
    let gh = account("github", "github.com");
    let gl = GitAccount { id: "acct-2".into(), ..account("gitlab", "https://gitlab.corp.io:8443") };
    let ok = |_: &GitAccount| true;
    let none = |_: &GitAccount| false;
    let refusals: Vec<(&str, Result<(), String>)> = vec![
        ("password in URL", https_preflight(&https("github.com", Some("me"), true), Provider::Github)),
        ("unknown host", https_preflight(&https("git.example.org", None, false), Provider::Other)),
        ("no account chosen", pick_chosen(vec![gh.clone()], Provider::Github, "", ok).map(|_| ())),
        ("not enabled", pick_chosen(vec![gh.clone()], Provider::Github, "acct-9", ok).map(|_| ())),
        ("other provider", pick_chosen(vec![gh.clone(), gl.clone()], Provider::Github, "acct-2", ok).map(|_| ())),
        ("no token", pick_chosen(vec![gh.clone()], Provider::Github, "acct-1", none).map(|_| ())),
        ("other host", account_preflight(&https("github.com", None, false), &gl)),
        ("other port", account_preflight(&https("gitlab.corp.io", None, false), &gl)),
        ("other URL user", account_preflight(&https("github.com", Some("someone"), false), &gh)),
    ];
    for (case, got) in refusals {
        assert!(got.is_err(), "{case} must be refused");
    }
    assert!(https_preflight(&https("github.com", Some("me"), false), Provider::Github).is_ok());
    assert_eq!(pick_chosen(vec![gh.clone(), gl.clone()], Provider::Gitlab, "acct-2", ok).unwrap().id, "acct-2");
    assert!(account_preflight(&https("github.com", Some("ME"), false), &gh).is_ok());
    assert!(account_preflight(&https("gitlab.corp.io:8443", None, false), &gl).is_ok());
}

#[test]
fn a_url_user_mismatch_never_echoes_the_url_user() {
    // A user in the URL may be a PAT pasted as the user name.
    let r = https("github.com", Some(PLANTED), false);
    let err = super::checks::account_preflight(&r, &account("github", "github.com")).unwrap_err();
    assert!(!err.contains(PLANTED), "{err}");
    assert!(err.contains("different user"), "{err}");
}

#[tokio::test]
async fn the_pr_uses_the_chosen_account_not_the_project_default() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    for sql in [
        "CREATE TABLE projects (id TEXT PRIMARY KEY, github_account_id TEXT, gitlab_account_id TEXT)",
        "CREATE TABLE github_accounts (id TEXT PRIMARY KEY, label TEXT, username TEXT, email TEXT)",
        "CREATE TABLE gitlab_accounts (id TEXT PRIMARY KEY, label TEXT, username TEXT, email TEXT, host TEXT)",
        "CREATE TABLE project_github_accounts (project_id TEXT, account_id TEXT)",
        "CREATE TABLE project_gitlab_accounts (project_id TEXT, account_id TEXT)",
        "INSERT INTO projects (id, github_account_id) VALUES ('p1', 'work')",
        "INSERT INTO github_accounts (id, label) VALUES ('work', 'Work'), ('alt', 'Alt'), ('stranger', 'Stranger')",
        "INSERT INTO project_github_accounts VALUES ('p1', 'alt')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let chosen = |id: &'static str| super::chosen_account_with(&pool, "p1", Provider::Github, id, |_| true);
    assert_eq!(chosen("alt").await.unwrap().id, "alt");
    assert_eq!(chosen("work").await.unwrap().id, "work");
    assert!(chosen("stranger").await.is_err(), "an account not enabled for the project");
    assert!(chosen("").await.is_err(), "no silent fallback to the default");
}

#[test]
fn a_github_remote_over_ssh_still_offers_a_pr() {
    // The push uses the user's SSH key; the PR goes through the API with a
    // GitHub account the dialog lists for this remote.
    let info = super::remote_info("origin".into(), "git@github.com:o/r.git", &[]);
    assert_eq!((info.provider, info.transport, info.pr_supported), (Provider::Github, Transport::Ssh, true));
    let gitlab = super::remote_info("origin".into(), "git@gitlab.corp.io:g/r.git", &["gitlab.corp.io".into()]);
    assert_eq!((gitlab.provider, gitlab.pr_supported), (Provider::Gitlab, false));
}
