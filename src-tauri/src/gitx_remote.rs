//! Pure reading of a git remote URL — host, how git reaches it (HTTPS or SSH),
//! owner / repo, GitHub or GitLab — and a repository's remotes. Read by
//! Auto-set Done (`pr_inbox::auto_done::branch`) to match a session's folder
//! to a tracked GitHub repo.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Https,
    Ssh,
    /// `http://`, `git://`, a local path or `file://`: no account is used.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Github,
    Gitlab,
    Other,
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

/// The repo's remote names, as `git remote` lists them.
pub fn remote_names(top: &Path) -> Result<Vec<String>, String> {
    Ok(super::run(top, None, ["remote"])?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// The one push URL of `name` (git's rewrites applied). Several push URLs
/// would push to all of them: refused.
pub fn push_url(top: &Path, name: &str) -> Result<String, String> {
    if name.is_empty() || name.starts_with('-') {
        return Err(format!("Not a remote: {name}"));
    }
    let out = super::run(top, None, ["remote", "get-url", "--push", "--all", name])?;
    let urls: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match urls.as_slice() {
        [one] => Ok(one.to_string()),
        [] => Err(format!("Remote {name} has no URL.")),
        _ => Err(format!("Remote {name} pushes to several URLs.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
