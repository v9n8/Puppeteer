//! Pure: a git remote URL read into what the commit dialog needs — the host
//! the account must match, how git reaches it (HTTPS through the app's proxy,
//! SSH with the user's agent), whether a PR can be created there, and a URL
//! safe to show (no credentials).

use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Https,
    Ssh,
    /// `http://`, `git://`, a local path or `file://`: no account is used.
    Other,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Github,
    Gitlab,
    Other,
}

impl Provider {
    /// The token tool name of `runs::broker::token` (`github` / `gitlab`).
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Github => "github",
            Provider::Gitlab => "gitlab",
            Provider::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// Bare host name, lower case (`github.com`).
    pub host: String,
    /// `host[:port]` as the proxy routes it (`gitlab.corp.io:8443`).
    pub authority: String,
    pub transport: Transport,
    /// Owner or group path (`org`, `group/sub`); empty when unknown.
    pub owner: String,
    /// Repository name without `.git`.
    pub repo: String,
    /// The user named in the URL (`https://me@…`, `git@…`).
    pub user: Option<String>,
    /// The URL carries a password (`https://u:secret@…`).
    pub has_password: bool,
}

/// `owner/…/repo` of a URL path, `.git` and slashes trimmed.
fn split_path(path: &str) -> (String, String) {
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    match path.rsplit_once('/') {
        Some((owner, repo)) => (owner.trim_start_matches('/').to_string(), repo.to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// A local path git would not read as `host:path` (`C:\repo`, `./x`, `/srv/x`).
fn is_local_path(url: &str) -> bool {
    let b = url.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    drive || url.starts_with('/') || url.starts_with('.') || url.starts_with('\\')
}

fn other() -> Remote {
    Remote {
        host: String::new(),
        authority: String::new(),
        transport: Transport::Other,
        owner: String::new(),
        repo: String::new(),
        user: None,
        has_password: false,
    }
}

/// Read a remote URL: `https://`, `ssh://` or scp-like `[user@]host:path`.
/// Anything else (and anything unreadable) is [`Transport::Other`].
pub fn parse_remote(url: &str) -> Remote {
    let url = url.trim();
    if let Some(i) = url.find("://") {
        let scheme = url[..i].to_ascii_lowercase();
        let transport = match scheme.as_str() {
            "https" => Transport::Https,
            "ssh" | "git+ssh" | "ssh+git" => Transport::Ssh,
            _ => return other(),
        };
        let Ok(u) = reqwest::Url::parse(url) else { return other() };
        let Some(host) = u.host_str().map(|h| h.to_ascii_lowercase()).filter(|h| !h.is_empty()) else { return other() };
        let authority = match u.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.clone(),
        };
        let (owner, repo) = split_path(u.path());
        let user = Some(u.username().to_string()).filter(|s| !s.is_empty());
        return Remote { host, authority, transport, owner, repo, user, has_password: u.password().is_some() };
    }
    if is_local_path(url) {
        return other();
    }
    // scp-like: a colon before any slash.
    let Some((left, path)) = url.split_once(':') else { return other() };
    if left.contains('/') || left.is_empty() {
        return other();
    }
    let (user, host) = match left.rsplit_once('@') {
        Some((u, h)) => (Some(u.to_string()).filter(|s| !s.is_empty()), h),
        None => (None, left),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if host.is_empty() {
        return other();
    }
    let (owner, repo) = split_path(path);
    Remote { authority: host.clone(), host, transport: Transport::Ssh, owner, repo, user, has_password: false }
}

/// Who hosts `host`: GitHub only at `github.com` (and its SSH-over-443 name),
/// GitLab at `gitlab.com` or a host of one of the project's GitLab accounts
/// (`gitlab_hosts`, bare names). A look-alike (`github.com.evil.io`,
/// `notgithub.com`) is [`Provider::Other`].
pub fn provider(host: &str, gitlab_hosts: &[String]) -> Provider {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host == "github.com" || host == "ssh.github.com" {
        return Provider::Github;
    }
    if host == "gitlab.com" || gitlab_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
        return Provider::Gitlab;
    }
    Provider::Other
}

/// The bare host of an account's stored host (`https://gitlab.corp.io:8443/`
/// → `gitlab.corp.io`).
pub fn bare_host(stored: &str) -> String {
    let s = stored.trim();
    let rest = s.split_once("://").map_or(s, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => authority,
    };
    host.to_ascii_lowercase()
}

/// The URL to show: an `https://` / `ssh://` URL without its user and
/// password; anything else as is (an scp-like URL has no password).
pub fn display_url(url: &str) -> String {
    let url = url.trim();
    if !url.contains("://") {
        return url.to_string();
    }
    match reqwest::Url::parse(url) {
        Ok(mut u) => {
            let _ = u.set_password(None);
            let _ = u.set_username("");
            u.to_string()
        }
        // Unreadable: show nothing that could hold a credential.
        Err(_) => url.split_once("://").map(|(s, _)| format!("{s}://…")).unwrap_or_default(),
    }
}
