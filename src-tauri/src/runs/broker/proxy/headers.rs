//! Pure: which headers cross the proxy. Both directions use an allowlist, so
//! a client `Authorization`, cookies, `Proxy-*` or `X-*` never reach upstream,
//! and an upstream `Set-Cookie`, `WWW-Authenticate` or HSTS never reaches git.

use axum::http::{header, HeaderMap, HeaderName, HeaderValue};
use base64::Engine;

/// Request headers git and git-lfs need upstream.
const REQUEST: [HeaderName; 7] = [
    header::CONTENT_TYPE,
    header::ACCEPT,
    header::ACCEPT_ENCODING,
    header::CONTENT_ENCODING,
    header::CONTENT_LENGTH,
    HeaderName::from_static("git-protocol"),
    header::USER_AGENT,
];

/// Response headers passed back (`Location` is rewritten separately).
const RESPONSE: [HeaderName; 8] = [
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::CONTENT_LENGTH,
    header::CACHE_CONTROL,
    header::EXPIRES,
    header::PRAGMA,
    header::LAST_MODIFIED,
    header::ETAG,
];

/// The forwarded request headers. `encoded`: keep `Accept-Encoding` (off for
/// an LFS batch, whose answer the proxy reads and rewrites).
pub fn request(src: &HeaderMap, encoded: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in REQUEST {
        if !encoded && name == header::ACCEPT_ENCODING {
            continue;
        }
        for v in src.get_all(&name) {
            out.append(name.clone(), v.clone());
        }
    }
    out
}

/// The response headers passed back to git.
pub fn response(src: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in RESPONSE {
        for v in src.get_all(&name) {
            out.append(name.clone(), v.clone());
        }
    }
    out
}

/// A browser sent this (git never does): an `Origin` or any `Sec-Fetch-*`.
pub fn from_browser(h: &HeaderMap) -> bool {
    h.contains_key(header::ORIGIN) || h.keys().any(|k| k.as_str().starts_with("sec-fetch-"))
}

/// `(username, password)` of an `Authorization: Basic` header.
pub fn basic_credential(h: &HeaderMap) -> Option<(String, String)> {
    let v = h.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, b64) = v.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let (user, pass) = text.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}

/// `Basic base64(user:token)`, marked sensitive so it is never printed.
pub fn basic_value(user: &str, token: &str) -> Option<HeaderValue> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{token}"));
    let mut v = HeaderValue::from_str(&format!("Basic {b64}")).ok()?;
    v.set_sensitive(true);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn only_git_request_headers_go_upstream() {
        let src = map(&[
            ("content-type", "application/x-git-upload-pack-request"),
            ("accept", "application/x-git-upload-pack-result"),
            ("accept-encoding", "gzip"),
            ("content-length", "12"),
            ("git-protocol", "version=2"),
            ("user-agent", "git/2.53"),
            ("authorization", "Basic cHVwcGV0ZWVyOmNyZWQ="),
            ("cookie", "a=b"),
            ("proxy-authorization", "x"),
            ("x-forwarded-for", "1.2.3.4"),
            ("host", "127.0.0.1:1"),
            ("expect", "100-continue"),
        ]);
        let out = request(&src, true);
        let mut names: Vec<&str> = out.keys().map(|k| k.as_str()).collect();
        names.sort();
        assert_eq!(names, ["accept", "accept-encoding", "content-length", "content-type", "git-protocol", "user-agent"]);
        assert!(!request(&src, false).contains_key("accept-encoding"));
    }

    #[test]
    fn upstream_auth_and_cookies_never_come_back() {
        let src = map(&[
            ("content-type", "application/x-git-upload-pack-advertisement"),
            ("cache-control", "no-cache"),
            ("set-cookie", "s=1"),
            ("www-authenticate", "Basic realm=\"GitHub\""),
            ("strict-transport-security", "max-age=1"),
            ("location", "https://github.com/x"),
            ("x-github-request-id", "1"),
        ]);
        let out = response(&src);
        let mut names: Vec<&str> = out.keys().map(|k| k.as_str()).collect();
        names.sort();
        assert_eq!(names, ["cache-control", "content-type"]);
    }

    #[test]
    fn browser_requests_are_recognised() {
        assert!(from_browser(&map(&[("origin", "https://evil.io")])));
        assert!(from_browser(&map(&[("sec-fetch-site", "cross-site")])));
        assert!(from_browser(&map(&[("Sec-Fetch-Mode", "no-cors")])));
        assert!(!from_browser(&map(&[("user-agent", "git/2.53")])));
    }

    #[test]
    fn basic_credentials_round_trip() {
        let v = basic_value("puppeteer", "c:r:e:d").unwrap();
        assert!(v.is_sensitive());
        let h = map(&[("authorization", v.to_str().unwrap())]);
        assert_eq!(basic_credential(&h), Some(("puppeteer".into(), "c:r:e:d".into())));
        for bad in ["Bearer abc", "Basic !!!", "Basic", "Basic bm9jb2xvbg=="] {
            assert_eq!(basic_credential(&map(&[("authorization", bad)])), None, "{bad}");
        }
    }
}
