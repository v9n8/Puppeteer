//! Per-run env that points the run's git at the proxy: the proxy URL and the
//! run's credential (`PUPPETEER_PROXY_URL` / `PUPPETEER_PROXY_TOKEN`, read by
//! the Puppeteer credential helper), and `url.<proxy>/git/<host>/.insteadOf`
//! entries for the hosts of the project's GitHub / GitLab accounts. Added
//! after the helper entries `commands::runs::wire_git_config` sets; dev
//! servers get only those, never this (they are no run).

use tauri::{AppHandle, Manager};
use tokio::process::Command;

use super::rewrite::{account_authority, insteadof_entries, is_plain_user, HostRewrite};
use super::ProxyHandle;
use crate::db::Db;
use crate::runs::broker::token;

/// Entries `wire_git_config` sets before these (helper reset, the Puppeteer
/// helper, `credential.useHttpPath`).
pub const BASE_ENTRIES: usize = 3;
pub const PROXY_URL_ENV: &str = "PUPPETEER_PROXY_URL";
pub const PROXY_TOKEN_ENV: &str = "PUPPETEER_PROXY_TOKEN";

/// `GIT_CONFIG_COUNT` and the `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n` pairs,
/// numbered after [`BASE_ENTRIES`]: an empty `http.<proxy>/.proxy` first — a
/// user `http.proxy`, `http_proxy` or `ALL_PROXY` would otherwise send the
/// loopback URL to that proxy and break every git command — then the rewrites.
pub fn config_env(base_url: &str, rewrites: &[HostRewrite]) -> Vec<(String, String)> {
    let mut entries = vec![(format!("http.{base_url}/.proxy"), String::new())];
    entries.extend(insteadof_entries(base_url, rewrites));
    let mut out = vec![("GIT_CONFIG_COUNT".to_string(), (BASE_ENTRIES + entries.len()).to_string())];
    for (i, (k, v)) in entries.into_iter().enumerate() {
        out.push((format!("GIT_CONFIG_KEY_{}", BASE_ENTRIES + i), k));
        out.push((format!("GIT_CONFIG_VALUE_{}", BASE_ENTRIES + i), v));
    }
    out
}

/// `NO_PROXY` / `no_proxy` with `127.0.0.1` added to what the app inherited:
/// git-lfs (Go) does not read an empty `http.<url>.proxy` as "no proxy".
/// Both get the union of the two inherited lists: curl reads the lower-case one
/// first and Go the upper-case one, so setting one would hide the other's hosts.
pub fn no_proxy_env(upper: Option<&str>, lower: Option<&str>) -> Vec<(String, String)> {
    let mut hosts: Vec<&str> = Vec::new();
    for h in [upper, lower].into_iter().flatten().flat_map(|v| v.split(',')).map(str::trim) {
        if !h.is_empty() && !hosts.contains(&h) {
            hosts.push(h);
        }
    }
    if !hosts.contains(&"127.0.0.1") {
        hosts.push("127.0.0.1");
    }
    let list = hosts.join(",");
    vec![("NO_PROXY".to_string(), list.clone()), ("no_proxy".to_string(), list)]
}

/// One rewrite per account host (GitHub: `github.com` only — the schema has
/// no Enterprise host), with the account usernames on it. A host that is not
/// HTTPS, or a username that cannot sit in a URL as is, is left out.
pub fn rewrites_for(accounts: &[token::GitAccount]) -> Vec<HostRewrite> {
    let mut out: Vec<HostRewrite> = Vec::new();
    for a in accounts {
        let Some(host) = account_authority(&a.host) else { continue };
        let idx = match out.iter().position(|r| r.host == host) {
            Some(i) => i,
            None => {
                out.push(HostRewrite { host, users: Vec::new() });
                out.len() - 1
            }
        };
        if let Some(u) = a.username.as_deref().filter(|u| is_plain_user(u)) {
            if !out[idx].users.iter().any(|x| x.eq_ignore_ascii_case(u)) {
                out[idx].users.push(u.to_string());
            }
        }
    }
    out
}

/// The project's enabled GitHub + GitLab accounts. A lookup error is logged
/// and that provider skipped: its hosts get no rewrite, so git there gets no
/// credential.
async fn project_accounts(db: &Db, project_id: &str) -> Vec<token::GitAccount> {
    let mut all = Vec::new();
    for (provider, found) in [
        ("GitHub", token::github_accounts_for(db, project_id, None).await),
        ("GitLab", token::gitlab_accounts_for(db, project_id).await),
    ] {
        match found {
            Ok(accounts) => all.extend(accounts),
            Err(e) => tracing::warn!(target: "puppeteer::broker", "git proxy wiring: {provider} account lookup failed for project {project_id}: {e}"),
        }
    }
    all
}

/// Wire the run: proxy URL + credential, and the rewrites. No proxy running →
/// nothing (git then authenticates nowhere).
pub async fn wire(app: &AppHandle, db: &Db, cmd: &mut Command, project_id: &str, credential: &str) {
    let Some(base) = app.try_state::<ProxyHandle>().map(|h| h.base_url()) else { return };
    cmd.env(PROXY_URL_ENV, &base);
    cmd.env(PROXY_TOKEN_ENV, credential);
    let rewrites = rewrites_for(&project_accounts(db, project_id).await);
    let (upper, lower) = (std::env::var("NO_PROXY").ok(), std::env::var("no_proxy").ok());
    for (k, v) in config_env(&base, &rewrites).into_iter().chain(no_proxy_env(upper.as_deref(), lower.as_deref())) {
        cmd.env(k, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct(provider: &'static str, host: &str, user: Option<&str>) -> token::GitAccount {
        token::GitAccount {
            provider,
            id: format!("{provider}-{host}-{user:?}"),
            label: "l".into(),
            username: user.map(str::to_string),
            email: None,
            host: host.into(),
        }
    }

    #[test]
    fn one_rewrite_per_account_host_with_its_usernames() {
        let r = rewrites_for(&[
            acct("github", "github.com", Some("me")),
            acct("github", "github.com", Some("work")),
            acct("github", "github.com", Some("ME")),
            acct("github", "github.com", None),
            acct("gitlab", "https://gitlab.corp.io:8443", Some("x")),
            acct("gitlab", "http://localhost:8080", Some("y")),
            acct("gitlab", "https://gitlab.com", Some("bad user")),
        ]);
        assert_eq!(
            r,
            [
                HostRewrite { host: "github.com".into(), users: vec!["me".into(), "work".into()] },
                HostRewrite { host: "gitlab.corp.io:8443".into(), users: vec!["x".into()] },
                HostRewrite { host: "gitlab.com".into(), users: vec![] },
            ]
        );
    }

    #[test]
    fn config_entries_follow_the_helper_entries() {
        let env = config_env("http://127.0.0.1:7", &[HostRewrite { host: "github.com".into(), users: vec!["me".into()] }]);
        let get = |k: &str| env.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        assert_eq!(get("GIT_CONFIG_COUNT"), Some("6"));
        // Any user / env proxy is off for the loopback URL.
        assert_eq!(get("GIT_CONFIG_KEY_3"), Some("http.http://127.0.0.1:7/.proxy"));
        assert_eq!(get("GIT_CONFIG_VALUE_3"), Some(""));
        assert_eq!(get("GIT_CONFIG_KEY_4"), Some("url.http://127.0.0.1:7/git/github.com/.insteadOf"));
        assert_eq!(get("GIT_CONFIG_VALUE_4"), Some("https://github.com/"));
        assert_eq!(get("GIT_CONFIG_KEY_5"), Some("url.http://127.0.0.1:7/git/@me/github.com/.insteadOf"));
        assert_eq!(get("GIT_CONFIG_VALUE_5"), Some("https://me@github.com/"));
        assert!(get("GIT_CONFIG_KEY_0").is_none(), "the helper entries stay wire_git_config's");
        // No account: only the proxy entry after the helper entries.
        let none = config_env("http://127.0.0.1:7", &[]);
        assert_eq!(none.iter().find(|(k, _)| k == "GIT_CONFIG_COUNT").map(|(_, v)| v.as_str()), Some("4"));
    }

    #[test]
    fn loopback_is_added_to_the_inherited_no_proxy() {
        assert_eq!(
            no_proxy_env(None, None),
            [("NO_PROXY".to_string(), "127.0.0.1".to_string()), ("no_proxy".to_string(), "127.0.0.1".to_string())]
        );
        let both = |u, l| no_proxy_env(u, l).into_iter().map(|(_, v)| v).collect::<Vec<_>>();
        assert_eq!(both(Some("corp.io,.internal"), Some("")), ["corp.io,.internal,127.0.0.1"; 2]);
        assert_eq!(both(None, Some("x")), ["x,127.0.0.1"; 2]);
        assert_eq!(both(Some("corp.io"), Some("x, 127.0.0.1")), ["corp.io,x,127.0.0.1"; 2]);
        assert_eq!(both(Some("a,b"), Some("b, a")), ["a,b,127.0.0.1"; 2]);
    }
}
