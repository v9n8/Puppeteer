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

/// The header carrying the run's proxy credential on `/mcp` and `/google`.
pub const PROXY_CREDENTIAL: &str = "x-puppeteer-proxy";

/// Request headers an MCP client needs upstream (Streamable HTTP and legacy
/// SSE), plus any `mcp-*` protocol header (`mcp_request`). A client
/// `Authorization` is kept but a server's secret header of the same name
/// replaces it; no `X-Puppeteer-*`, cookie or proxy header passes.
const MCP_REQUEST: [&str; 9] = [
    "content-type",
    "accept",
    "content-length",
    "user-agent",
    "authorization",
    "cache-control",
    "last-event-id",
    "mcp-session-id",
    "mcp-protocol-version",
];

/// Response headers passed back to an MCP client.
const MCP_RESPONSE: [&str; 6] =
    ["content-type", "content-encoding", "content-length", "cache-control", "mcp-session-id", "mcp-protocol-version"];

/// Request headers a Google API call needs (`Authorization` is injected).
const GOOGLE_REQUEST: [&str; 4] = ["content-type", "accept", "content-length", "user-agent"];

/// Response headers passed back to the Google server.
const GOOGLE_RESPONSE: [&str; 6] = ["content-type", "content-encoding", "content-length", "content-disposition", "cache-control", "etag"];

fn pick(src: &HeaderMap, names: &[&'static str]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in names {
        let name = HeaderName::from_static(name);
        for v in src.get_all(&name) {
            out.append(name.clone(), v.clone());
        }
    }
    out
}

pub fn mcp_request(src: &HeaderMap) -> HeaderMap {
    let mut out = pick(src, &MCP_REQUEST);
    // Protocol metadata (`mcp-method`, …) newer clients send; never a secret
    // slot of ours, and `inject` still replaces a same-name secret header.
    for (k, v) in src.iter().filter(|(k, _)| k.as_str().starts_with("mcp-") && !MCP_REQUEST.contains(&k.as_str())) {
        out.append(k.clone(), v.clone());
    }
    out
}

pub fn mcp_response(src: &HeaderMap) -> HeaderMap {
    pick(src, &MCP_RESPONSE)
}

pub fn google_request(src: &HeaderMap) -> HeaderMap {
    pick(src, &GOOGLE_REQUEST)
}

pub fn google_response(src: &HeaderMap) -> HeaderMap {
    pick(src, &GOOGLE_RESPONSE)
}

/// The run credential an `/mcp` / `/google` request presents.
pub fn proxy_credential(h: &HeaderMap) -> Option<String> {
    h.get(PROXY_CREDENTIAL).and_then(|v| v.to_str().ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Set `name: value` (replacing what the client sent), marked sensitive. A
/// name or value that is not a valid header is skipped (`false`).
pub fn inject(h: &mut HeaderMap, name: &str, value: &str) -> bool {
    let (Ok(name), Ok(mut value)) = (HeaderName::from_bytes(name.trim().as_bytes()), HeaderValue::from_str(value)) else {
        return false;
    };
    value.set_sensitive(true);
    h.insert(name, value);
    true
}

/// A browser sent this: an `Origin`, `Sec-Fetch-Site` or `Sec-Fetch-Dest`
/// (a browser sends both with every request). git and git-lfs send none;
/// Node's `fetch` (the built-in Google server) sends `Sec-Fetch-Mode` only,
/// so that one alone is not a browser.
pub fn from_browser(h: &HeaderMap) -> bool {
    h.contains_key(header::ORIGIN) || h.contains_key("sec-fetch-site") || h.contains_key("sec-fetch-dest")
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
    fn mcp_and_google_headers_are_allowlisted_and_secrets_replace_the_clients() {
        let src = map(&[
            ("content-type", "application/json"),
            ("accept", "application/json, text/event-stream"),
            ("mcp-session-id", "s1"),
            ("mcp-protocol-version", "2025-06-18"),
            ("mcp-method", "server/discover"),
            ("authorization", "Bearer client"),
            ("x-puppeteer-proxy", "cred"),
            ("x-puppeteer-google-account", "a"),
            ("cookie", "a=b"),
            ("proxy-authorization", "x"),
            ("host", "127.0.0.1:1"),
        ]);
        let mut out = mcp_request(&src);
        let mut names: Vec<&str> = out.keys().map(|k| k.as_str()).collect();
        names.sort();
        assert_eq!(names, ["accept", "authorization", "content-type", "mcp-method", "mcp-protocol-version", "mcp-session-id"]);
        assert!(inject(&mut out, "Authorization", "Bearer secret"));
        assert_eq!(out.get_all("authorization").iter().count(), 1);
        assert_eq!(out["authorization"], "Bearer secret");
        assert!(out["authorization"].is_sensitive());
        assert!(!inject(&mut out, "bad name", "x") && !inject(&mut out, "x-ok", "line\nbreak"));
        let g = google_request(&src);
        assert!(!g.contains_key("authorization") && !g.contains_key("x-puppeteer-proxy") && g.contains_key("accept"));
        let up = map(&[("content-type", "text/event-stream"), ("set-cookie", "s=1"), ("www-authenticate", "Bearer"), ("mcp-session-id", "s1")]);
        let mut names: Vec<String> = mcp_response(&up).keys().map(|k| k.to_string()).collect();
        names.sort();
        assert_eq!(names, ["content-type", "mcp-session-id"]);
        assert_eq!(proxy_credential(&src).as_deref(), Some("cred"));
        assert_eq!(proxy_credential(&map(&[("x-puppeteer-proxy", " ")])), None);
    }

    #[test]
    fn browser_requests_are_recognised() {
        assert!(from_browser(&map(&[("origin", "https://evil.io")])));
        assert!(from_browser(&map(&[("sec-fetch-site", "cross-site")])));
        assert!(from_browser(&map(&[("Sec-Fetch-Dest", "image"), ("sec-fetch-mode", "no-cors")])));
        assert!(from_browser(&map(&[("sec-fetch-mode", "navigate"), ("sec-fetch-site", "none"), ("sec-fetch-dest", "document")])));
        assert!(!from_browser(&map(&[("user-agent", "git/2.53")])));
        // Node's fetch: `sec-fetch-mode: cors` only, no Origin.
        assert!(!from_browser(&map(&[("sec-fetch-mode", "cors"), ("user-agent", "node"), ("accept", "*/*")])));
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
