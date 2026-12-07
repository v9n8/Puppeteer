//! Pure: the proxy path `/git/[@<url-user>/]<host>/<rest>` read into a git
//! route. Only git smart-HTTP and Git LFS endpoints are named; any other path
//! on an account host is a [`Kind::Transfer`], served only when an LFS batch
//! answer put it on the run's transfer allowlist (`lfs`).
//!
//! AU-09: `/mcp/<server>/<rest>` (a user HTTP / SSE server, or `@conductor`)
//! and `/google/<*.googleapis.com>/<rest>` are read into an [`ApiRoute`].

/// The git service an `info/refs` advertisement is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    UploadPack,
    ReceivePack,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::UploadPack => "git-upload-pack",
            Service::ReceivePack => "git-receive-pack",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `GET <repo>/info/refs?service=<service>`
    InfoRefs(Service),
    /// `POST <repo>/git-upload-pack` (fetch / clone / ls-remote)
    UploadPack,
    /// `POST <repo>/git-receive-pack` (push)
    ReceivePack,
    /// `POST <repo>/info/lfs/objects/batch`
    LfsBatch,
    /// `POST <repo>/info/lfs/locks/verify`
    LfsLocksVerify,
    /// `GET <repo>/info/lfs/locks`
    LfsLocksList,
    /// `POST <repo>/info/lfs/locks` (create) or `POST <repo>/info/lfs/locks/<id>/unlock`
    LfsLockWrite,
    /// Any other path: an LFS transfer href, only if allowlisted.
    Transfer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRoute {
    /// `@<user>` segment: the username of the original `https://<user>@host/` remote.
    pub url_user: Option<String>,
    /// `host[:port]`, lower case.
    pub host: String,
    /// `owner/name[.git]`; empty for [`Kind::Transfer`].
    pub repo: String,
    pub kind: Kind,
    /// The path after the host, starting with `/` (the upstream path).
    pub rest: String,
}

impl GitRoute {
    /// `<host>/<repo>` for prompts and audit lines.
    pub fn target(&self) -> String {
        format!("{}/{}", self.host, self.repo)
    }

    /// The proxy path up to and including the host (`/git/[@u/]<host>`), the
    /// prefix every rewritten URL for this route keeps.
    pub fn prefix(&self) -> String {
        match &self.url_user {
            Some(u) => format!("/git/@{u}/{}", self.host),
            None => format!("/git/{}", self.host),
        }
    }

    /// Push tickets and LFS share one key per repo: git-lfs adds `.git` to a
    /// remote that has none.
    pub fn repo_key(&self) -> String {
        let r = self.repo.to_ascii_lowercase();
        r.strip_suffix(".git").map(str::to_string).unwrap_or(r)
    }
}

/// `None` = not a git route (the proxy answers 404 without any upstream call).
pub fn parse(path: &str, query: Option<&str>, method: &str) -> Option<GitRoute> {
    let after = path.strip_prefix("/git/")?;
    let (url_user, after) = match after.strip_prefix('@') {
        Some(rest) => {
            let (user, rest) = rest.split_once('/')?;
            if !is_url_user(user) {
                return None;
            }
            (Some(user.to_string()), rest)
        }
        None => (None, after),
    };
    let (host, rest) = after.split_once('/')?;
    let host = valid_host(host)?;
    let rest = format!("/{rest}");
    if !is_clean_path(&rest) {
        return None;
    }
    let (kind, repo) = classify(&rest, query, method)?;
    Some(GitRoute { url_user, host, repo: repo.to_string(), kind, rest })
}

/// The git endpoint `rest` names, and the repo part in front of it.
fn classify<'a>(rest: &'a str, query: Option<&str>, method: &str) -> Option<(Kind, &'a str)> {
    let fixed: [(&str, &str, Kind); 7] = [
        ("/info/refs", "GET", Kind::InfoRefs(Service::UploadPack)),
        ("/git-upload-pack", "POST", Kind::UploadPack),
        ("/git-receive-pack", "POST", Kind::ReceivePack),
        ("/info/lfs/objects/batch", "POST", Kind::LfsBatch),
        ("/info/lfs/locks/verify", "POST", Kind::LfsLocksVerify),
        ("/info/lfs/locks", "GET", Kind::LfsLocksList),
        ("/info/lfs/locks", "POST", Kind::LfsLockWrite),
    ];
    for (suffix, m, kind) in fixed {
        let Some(repo) = rest.strip_suffix(suffix) else { continue };
        if m != method {
            continue;
        }
        let kind = match kind {
            Kind::InfoRefs(_) => Kind::InfoRefs(match query {
                Some("service=git-upload-pack") => Service::UploadPack,
                Some("service=git-receive-pack") => Service::ReceivePack,
                _ => return None,
            }),
            k => k,
        };
        return Some((kind, valid_repo(repo)?));
    }
    // `<repo>/info/lfs/locks/<id>/unlock`
    if method == "POST" {
        if let Some(head) = rest.strip_suffix("/unlock") {
            if let Some((repo, id)) = head.rsplit_once("/info/lfs/locks/") {
                if !id.is_empty() && !id.contains('/') {
                    return Some((Kind::LfsLockWrite, valid_repo(repo)?));
                }
            }
        }
    }
    // A named endpoint with a bad repo or method is not a transfer either.
    if rest.contains("/info/refs") || rest.ends_with("/git-upload-pack") || rest.ends_with("/git-receive-pack") {
        return None;
    }
    Some((Kind::Transfer, ""))
}

/// `owner/name[.git]` (GitLab: nested groups). Strict charset, so no encoded
/// separators, dot segments or backslashes reach the upstream path.
fn valid_repo(repo: &str) -> Option<&str> {
    let repo = repo.strip_prefix('/')?;
    let ok = !repo.is_empty()
        && repo.split('/').all(|seg| {
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && seg.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~'))
        });
    ok.then_some(repo)
}

/// A transfer path is matched exactly against the allowlist; still refuse what
/// could mean another path upstream.
fn is_clean_path(rest: &str) -> bool {
    !rest.contains('\\')
        && !rest.contains("//")
        && rest.split('/').all(|seg| seg != "." && seg != "..")
        && !rest.to_ascii_lowercase().contains("%2e")
        && !rest.to_ascii_lowercase().contains("%2f")
        && !rest.to_ascii_lowercase().contains("%5c")
        && rest.bytes().all(|b| b.is_ascii_graphic())
}

fn is_url_user(user: &str) -> bool {
    !user.is_empty() && user.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `name[:port]`, DNS labels only, returned lower-cased.
pub fn valid_host(raw: &str) -> Option<String> {
    let h = raw.to_ascii_lowercase();
    let (name, port) = match h.split_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (h.as_str(), None),
    };
    let name_ok = !name.is_empty()
        && name.split('.').all(|l| {
            !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|n| n > 0));
    (name_ok && port_ok).then_some(h)
}

/// An MCP or Google route. The upstream origin is never in it: the app takes
/// it from the server's saved URL, the conductor's port, or the Google host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiRoute {
    /// `server`: a user server id, or `@conductor`.
    Mcp { server: String, rest: String },
    /// `host`: `googleapis.com` or a subdomain of it.
    Google { host: String, rest: String },
}

/// Whether `path` is in the MCP / Google families (a bad one is a 404, never
/// a git challenge).
pub fn is_api(path: &str) -> bool {
    path.starts_with("/mcp/") || path.starts_with("/google/")
}

/// `None` = not a valid MCP / Google route.
pub fn parse_api(path: &str) -> Option<ApiRoute> {
    let (family, after) = match (path.strip_prefix("/mcp/"), path.strip_prefix("/google/")) {
        (Some(a), _) => ("mcp", a),
        (_, Some(a)) => ("google", a),
        _ => return None,
    };
    let (head, rest) = match after.split_once('/') {
        Some((h, r)) => (h, format!("/{r}")),
        None => (after, "/".to_string()),
    };
    if !is_api_path(&rest) {
        return None;
    }
    if family == "mcp" {
        let ok = head == "@conductor"
            || (!head.is_empty() && head.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~')));
        return ok.then(|| ApiRoute::Mcp { server: head.to_string(), rest });
    }
    let host = valid_host(head).filter(|h| !h.contains(':') && (h == "googleapis.com" || h.ends_with(".googleapis.com")))?;
    Some(ApiRoute::Google { host, rest })
}

/// The upstream path of an API route: printable, no backslash, no literal
/// `.` / `..` segment. Encoded characters stay as sent, so `%2e%2e` can still
/// walk the path: the origin is fixed by the app, the path is the client's.
fn is_api_path(rest: &str) -> bool {
    !rest.contains('\\') && rest.split('/').all(|seg| seg != "." && seg != "..") && rest.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_routes_name_a_server_or_a_google_host() {
        let mcp = |server: &str, rest: &str| Some(ApiRoute::Mcp { server: server.into(), rest: rest.into() });
        assert_eq!(parse_api("/mcp/srv-1/v1/mcp"), mcp("srv-1", "/v1/mcp"));
        assert_eq!(parse_api("/mcp/srv-1"), mcp("srv-1", "/"));
        assert_eq!(parse_api("/mcp/srv-1/"), mcp("srv-1", "/"));
        assert_eq!(parse_api("/mcp/@conductor/mcp"), mcp("@conductor", "/mcp"));
        assert_eq!(parse_api("/mcp/a%2Fb/x"), None);
        assert_eq!(parse_api("/mcp/@other/x"), None);
        assert_eq!(parse_api("/mcp//x"), None);
        assert_eq!(parse_api("/mcp/s/../x"), None);
        assert_eq!(parse_api("/mcp/s/a\\b"), None);
        let g = |host: &str, rest: &str| Some(ApiRoute::Google { host: host.into(), rest: rest.into() });
        assert_eq!(parse_api("/google/www.googleapis.com/drive/v3/files"), g("www.googleapis.com", "/drive/v3/files"));
        assert_eq!(parse_api("/google/Gmail.GoogleApis.com/gmail/v1/users/me"), g("gmail.googleapis.com", "/gmail/v1/users/me"));
        assert_eq!(parse_api("/google/googleapis.com/x"), g("googleapis.com", "/x"));
        for bad in [
            "/google/evil.com/x",
            "/google/googleapis.com.evil.com/x",
            "/google/evilgoogleapis.com/x",
            "/google/www.googleapis.com:8443/x",
            "/google/oauth2.googleapis.com/../x",
            "/google/",
        ] {
            assert_eq!(parse_api(bad), None, "{bad}");
        }
        assert!(is_api("/mcp/x") && is_api("/google/x") && !is_api("/git/github.com/o/r/info/refs") && !is_api("/mcpx"));
    }

    fn r(path: &str, query: Option<&str>, method: &str) -> Option<GitRoute> {
        parse(path, query, method)
    }

    #[test]
    fn smart_http_endpoints_are_named() {
        let g = r("/git/github.com/o/r.git/info/refs", Some("service=git-upload-pack"), "GET").unwrap();
        assert_eq!(g.kind, Kind::InfoRefs(Service::UploadPack));
        assert_eq!((g.host.as_str(), g.repo.as_str(), g.url_user.as_deref()), ("github.com", "o/r.git", None));
        assert_eq!(g.rest, "/o/r.git/info/refs");
        assert_eq!(g.target(), "github.com/o/r.git");
        let g = r("/git/github.com/o/r/info/refs", Some("service=git-receive-pack"), "GET").unwrap();
        assert_eq!(g.kind, Kind::InfoRefs(Service::ReceivePack));
        assert_eq!(r("/git/github.com/o/r.git/git-upload-pack", None, "POST").unwrap().kind, Kind::UploadPack);
        assert_eq!(r("/git/github.com/o/r.git/git-receive-pack", None, "POST").unwrap().kind, Kind::ReceivePack);
        let g = r("/git/gitlab.corp.io:8443/grp/sub/r.git/git-receive-pack", None, "POST").unwrap();
        assert_eq!((g.host.as_str(), g.repo.as_str()), ("gitlab.corp.io:8443", "grp/sub/r.git"));
    }

    #[test]
    fn lfs_endpoints_are_named() {
        let k = |p: &str, m: &str| r(p, None, m).map(|g| g.kind);
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/objects/batch", "POST"), Some(Kind::LfsBatch));
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/locks/verify", "POST"), Some(Kind::LfsLocksVerify));
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/locks", "GET"), Some(Kind::LfsLocksList));
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/locks", "POST"), Some(Kind::LfsLockWrite));
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/locks/42/unlock", "POST"), Some(Kind::LfsLockWrite));
        // GET on the batch path is not the batch API: only a transfer if allowlisted.
        assert_eq!(k("/git/github.com/o/r.git/info/lfs/objects/batch", "GET"), Some(Kind::Transfer));
    }

    #[test]
    fn url_user_selects_and_is_kept_in_the_prefix() {
        let g = r("/git/@work-me/github.com/o/r.git/git-upload-pack", None, "POST").unwrap();
        assert_eq!(g.url_user.as_deref(), Some("work-me"));
        assert_eq!(g.prefix(), "/git/@work-me/github.com");
        assert_eq!(r("/git/github.com/o/r/git-upload-pack", None, "POST").unwrap().prefix(), "/git/github.com");
        for bad in ["/git/@/github.com/o/r/git-upload-pack", "/git/@a:b/github.com/o/r/git-upload-pack", "/git/@a%40b/github.com/o/r/git-upload-pack"] {
            assert!(r(bad, None, "POST").is_none(), "{bad}");
        }
    }

    #[test]
    fn non_git_paths_are_transfers_only() {
        // An API path is no git endpoint; it is served only if an LFS batch put
        // it on the allowlist, so a fresh credential reaches nothing with it.
        for p in ["/git/github.com/api/v3/user", "/git/github.com/user", "/git/github.com/o/r/pulls"] {
            let g = r(p, None, "GET").unwrap();
            assert_eq!(g.kind, Kind::Transfer, "{p}");
            assert_eq!(g.repo, "");
        }
    }

    #[test]
    fn bad_paths_are_refused() {
        for (p, q, m) in [
            ("/github.com/o/r/info/refs", Some("service=git-upload-pack"), "GET"),
            ("/git/github.com", None, "GET"),
            ("/git/github.com/o/r/info/refs", None, "GET"),
            ("/git/github.com/o/r/info/refs", Some("service=git-upload-pack&x=1"), "GET"),
            ("/git/github.com/o/r/info/refs", Some("service=git-upload-pack"), "POST"),
            ("/git/github.com/o/r/git-upload-pack", None, "GET"),
            ("/git/github.com/o/../r/git-upload-pack", None, "POST"),
            ("/git/github.com/o/./r/git-upload-pack", None, "POST"),
            ("/git/github.com/o//r/git-upload-pack", None, "POST"),
            ("/git/github.com/o/%2e%2e/git-upload-pack", None, "POST"),
            ("/git/github.com/o%2Fr/git-upload-pack", None, "POST"),
            ("/git/github.com/o\\r/git-upload-pack", None, "POST"),
            ("/git/github.com/o/r%20x/git-upload-pack", None, "POST"),
            ("/git/github.com//git-upload-pack", None, "POST"),
            ("/git/evil_host/o/r/git-upload-pack", None, "POST"),
            ("/git/github.com:0/o/r/git-upload-pack", None, "POST"),
            ("/git/github.com:99999/o/r/git-upload-pack", None, "POST"),
            ("/git/-x.com/o/r/git-upload-pack", None, "POST"),
            ("/git/user@github.com/o/r/git-upload-pack", None, "POST"),
        ] {
            assert!(r(p, q, m).is_none(), "{p} {q:?} {m}");
        }
    }

    #[test]
    fn host_is_lower_cased_and_repo_key_ignores_dot_git() {
        let g = r("/git/GitHub.COM/O/R.git/git-receive-pack", None, "POST").unwrap();
        assert_eq!(g.host, "github.com");
        assert_eq!(g.repo_key(), "o/r");
        let lfs = r("/git/github.com/o/r.git/info/lfs/objects/batch", None, "POST").unwrap();
        let push = r("/git/github.com/o/r/git-receive-pack", None, "POST").unwrap();
        assert_eq!(lfs.repo_key(), push.repo_key());
    }
}
