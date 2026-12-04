//! Pure: URL work for the git proxy — the per-run `url.<proxy>.insteadOf`
//! entries, the authority an account's token may go to, and the `Location`
//! of an upstream redirect mapped back onto the proxy.

use super::route::valid_host;

/// One host the run's git is pointed at the proxy for, with the account
/// usernames that also get an `https://<user>@<host>/` rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRewrite {
    pub host: String,
    pub users: Vec<String>,
}

/// `(key, value)` git config entries: `url.<base>/git/<host>/.insteadOf =
/// https://<host>/` per host, and `url.<base>/git/@<user>/<host>/.insteadOf =
/// https://<user>@<host>/` per account username. `base` = `http://127.0.0.1:<port>`.
pub fn insteadof_entries(base: &str, rewrites: &[HostRewrite]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for r in rewrites {
        out.push((format!("url.{base}/git/{}/.insteadOf", r.host), format!("https://{}/", r.host)));
        for u in &r.users {
            out.push((format!("url.{base}/git/@{u}/{}/.insteadOf", r.host), format!("https://{u}@{}/", r.host)));
        }
    }
    out
}

/// A username that can sit in a URL and a proxy path segment as is.
pub fn is_plain_user(user: &str) -> bool {
    !user.is_empty() && user.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The `host[:port]` an account's token may be sent to: `github.com`, or a
/// GitLab account's stored host (`https://gitlab.corp.io:8443`, a bare
/// `gitlab.com`). `None` for a non-HTTPS host (a `http://localhost` GitLab):
/// the proxy only talks TLS upstream, so such a host is not rewritten.
pub fn account_authority(stored: &str) -> Option<String> {
    let s = stored.trim();
    let rest = match s.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => s,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return None;
    }
    let authority = authority.strip_suffix(":443").unwrap_or(authority);
    valid_host(authority)
}

/// The authority of an absolute `https` URL (`None` for any other scheme).
pub fn https_authority(url: &reqwest::Url) -> Option<String> {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?;
    let authority = match url.port() {
        Some(p) if p != 443 => format!("{host}:{p}"),
        _ => host.to_string(),
    };
    valid_host(&authority)
}

/// `path?query` of a URL.
pub fn path_and_query(url: &reqwest::Url) -> String {
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    }
}

/// An upstream redirect's `Location`, mapped onto the proxy: only a URL on
/// the same account host is kept (`<proxy_prefix><path>?<query>`); any other
/// target is refused (`None`), so the token never follows a redirect.
/// `proxy_prefix` = `http://127.0.0.1:<port>/git/[@u/]<host>`.
pub fn rewrite_location(location: &str, host: &str, proxy_prefix: &str) -> Option<String> {
    let base = reqwest::Url::parse(&format!("https://{host}/")).ok()?;
    // Absolute or root-relative; a path-relative one has no clear base here.
    if !location.contains("://") && !location.starts_with('/') {
        return None;
    }
    if location.starts_with("//") {
        return None;
    }
    let url = base.join(location).ok()?;
    if https_authority(&url)? != host {
        return None;
    }
    Some(format!("{proxy_prefix}{}", path_and_query(&url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insteadof_entries_per_host_and_account_user() {
        let e = insteadof_entries(
            "http://127.0.0.1:5000",
            &[
                HostRewrite { host: "github.com".into(), users: vec!["work".into(), "me".into()] },
                HostRewrite { host: "gitlab.corp.io:8443".into(), users: vec![] },
            ],
        );
        assert_eq!(
            e,
            [
                ("url.http://127.0.0.1:5000/git/github.com/.insteadOf".to_string(), "https://github.com/".to_string()),
                ("url.http://127.0.0.1:5000/git/@work/github.com/.insteadOf".into(), "https://work@github.com/".into()),
                ("url.http://127.0.0.1:5000/git/@me/github.com/.insteadOf".into(), "https://me@github.com/".into()),
                ("url.http://127.0.0.1:5000/git/gitlab.corp.io:8443/.insteadOf".into(), "https://gitlab.corp.io:8443/".into()),
            ]
        );
    }

    #[test]
    fn account_authority_from_stored_hosts() {
        assert_eq!(account_authority("github.com").as_deref(), Some("github.com"));
        assert_eq!(account_authority("https://gitlab.com").as_deref(), Some("gitlab.com"));
        assert_eq!(account_authority("https://GitLab.Corp.io:8443/").as_deref(), Some("gitlab.corp.io:8443"));
        assert_eq!(account_authority("https://gitlab.com:443").as_deref(), Some("gitlab.com"));
        assert_eq!(account_authority("https://corp.io/gitlab").as_deref(), Some("corp.io"));
        for bad in ["http://localhost:8080", "ftp://x.io", "https://u@x.io", "", "https://", "bad host"] {
            assert_eq!(account_authority(bad), None, "{bad}");
        }
    }

    #[test]
    fn same_host_redirects_are_mapped_onto_the_proxy() {
        let p = "http://127.0.0.1:5000/git/@me/github.com";
        assert_eq!(
            rewrite_location("https://github.com/new/name.git/info/refs?service=git-upload-pack", "github.com", p).as_deref(),
            Some("http://127.0.0.1:5000/git/@me/github.com/new/name.git/info/refs?service=git-upload-pack")
        );
        assert_eq!(rewrite_location("/o/r.git/info/refs", "github.com", p).as_deref(), Some(format!("{p}/o/r.git/info/refs").as_str()));
        assert_eq!(
            rewrite_location("https://gitlab.corp.io:8443/g/r.git/info/refs", "gitlab.corp.io:8443", "P").as_deref(),
            Some("P/g/r.git/info/refs")
        );
    }

    #[test]
    fn redirects_off_the_account_host_are_refused() {
        for loc in [
            "https://evil.io/o/r.git/info/refs",
            "http://github.com/o/r.git/info/refs",
            "https://github.com.evil.io/x",
            "https://gist.github.com/x",
            "https://github.com:8443/x",
            "https://user:pw@github.com/x",
            "//evil.io/x",
            "relative/path",
            "javascript:alert(1)",
        ] {
            assert_eq!(rewrite_location(loc, "github.com", "P"), None, "{loc}");
        }
    }
}
