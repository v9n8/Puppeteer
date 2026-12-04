//! Git LFS through the proxy. The batch answer is read and rewritten (pure):
//! every action href on the account's host is pointed at the proxy, its
//! `Authorization` header dropped (the proxy injects the token), and the
//! exact path + method put on the run's transfer allowlist. Hrefs on other
//! hosts (presigned storage) stay as they are, minus any header holding the
//! token. Only allowlisted transfers are forwarded, so the proxy never becomes
//! a general API relay with the token.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::rewrite::{https_authority, path_and_query};

/// Longest a transfer stays allowlisted, whatever the server says.
pub const MAX_TTL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Download,
    Upload,
}

/// A batch request as the proxy judged it.
#[derive(Debug, PartialEq, Eq)]
pub struct BatchRequest {
    pub operation: Operation,
    /// `ref.name`, when git-lfs sent a plain `refs/…` name (shown in the prompt).
    pub ref_name: Option<String>,
    /// The parsed request written back: forwarded instead of the raw bytes, so
    /// upstream reads exactly what was judged (a duplicate `operation` key
    /// cannot mean one thing here and another there).
    pub body: Vec<u8>,
}

/// Read a batch request; `None` = unreadable, or neither download nor upload.
pub fn parse_request(raw: &[u8]) -> Option<BatchRequest> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let operation = match v.get("operation")?.as_str()? {
        "download" => Operation::Download,
        "upload" => Operation::Upload,
        _ => return None,
    };
    let ref_name = v
        .pointer("/ref/name")
        .and_then(Value::as_str)
        .filter(|r| r.starts_with("refs/") && r.len() <= 1024 && r.bytes().all(|b| b.is_ascii_graphic()))
        .map(str::to_string);
    Some(BatchRequest { operation, ref_name, body: serde_json::to_vec(&v).ok()? })
}

/// One transfer the rewritten batch answer lets git-lfs make through the proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub method: &'static str,
    /// Upstream `path?query` on the account host (the proxy path after the host).
    pub path: String,
    pub ttl: Duration,
}

/// Rewrite a batch answer. `host`: the account host; `prefix`: the proxy URL
/// up to the host (`http://127.0.0.1:<port>/git/[@u/]<host>`); `token`: the
/// injected token, which must not appear anywhere in the result. `Err` =
/// unreadable answer, or the token would still be in it.
pub fn rewrite_batch(body: &[u8], host: &str, prefix: &str, token: &str) -> Result<(Vec<u8>, Vec<Transfer>), ()> {
    let mut v: Value = serde_json::from_slice(body).map_err(|_| ())?;
    let mut transfers = Vec::new();
    if let Some(objects) = v.get_mut("objects").and_then(Value::as_array_mut) {
        for obj in objects {
            let Some(actions) = obj.get_mut("actions").and_then(Value::as_object_mut) else { continue };
            for (name, action) in actions.iter_mut() {
                let method = match name.as_str() {
                    "download" => "GET",
                    "upload" => "PUT",
                    "verify" => "POST",
                    _ => continue,
                };
                rewrite_action(action, method, host, prefix, token, &mut transfers)?;
            }
        }
    }
    let out = serde_json::to_vec(&v).map_err(|_| ())?;
    if !token.is_empty() && out.windows(token.len()).any(|w| w == token.as_bytes()) {
        return Err(());
    }
    Ok((out, transfers))
}

fn rewrite_action(
    action: &mut Value,
    method: &'static str,
    host: &str,
    prefix: &str,
    token: &str,
    transfers: &mut Vec<Transfer>,
) -> Result<(), ()> {
    let Some(obj) = action.as_object_mut() else { return Err(()) };
    let href = obj.get("href").and_then(Value::as_str).ok_or(())?;
    let url = reqwest::Url::parse(href).map_err(|_| ())?;
    let on_host = https_authority(&url).is_some_and(|a| a == host);
    let ttl = obj
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(Duration::from_secs)
        .map_or(MAX_TTL, |t| t.min(MAX_TTL));
    if on_host {
        let path = path_and_query(&url);
        obj.insert("href".into(), Value::String(format!("{prefix}{path}")));
        transfers.push(Transfer { method, path, ttl });
    }
    if let Some(headers) = obj.get_mut("header").and_then(Value::as_object_mut) {
        headers.retain(|k, val| {
            let auth = on_host && k.eq_ignore_ascii_case("authorization");
            let holds_token = !token.is_empty() && val.as_str().is_some_and(|s| s.contains(token));
            !auth && !holds_token
        });
    }
    Ok(())
}

struct Entry {
    run_id: String,
    host: String,
    method: &'static str,
    path: String,
    until: Instant,
}

/// Transfers the run may make, from the batch answers it got. Entries expire
/// (`Transfer::ttl`) and die with the run's credential (the lookup needs it).
#[derive(Default)]
pub struct TransferList(Mutex<Vec<Entry>>);

impl TransferList {
    pub fn add(&self, run_id: &str, host: &str, transfers: Vec<Transfer>) {
        let now = Instant::now();
        let Ok(mut list) = self.0.lock() else { return };
        list.retain(|e| e.until > now);
        for t in transfers {
            list.push(Entry { run_id: run_id.into(), host: host.into(), method: t.method, path: t.path, until: now + t.ttl });
        }
    }

    pub fn allows(&self, run_id: &str, host: &str, method: &str, path: &str) -> bool {
        let now = Instant::now();
        let Ok(mut list) = self.0.lock() else { return false };
        list.retain(|e| e.until > now);
        list.iter().any(|e| e.run_id == run_id && e.host == host && e.method == method && e.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TOKEN: &str = "glpat-SECRETSECRETSECRET";
    const PREFIX: &str = "http://127.0.0.1:5000/git/gitlab.com";

    #[test]
    fn operation_and_ref_are_read_from_the_request() {
        let op = |b: &[u8]| parse_request(b).map(|r| r.operation);
        assert_eq!(op(br#"{"operation":"download","objects":[]}"#), Some(Operation::Download));
        assert_eq!(op(br#"{"operation":"upload"}"#), Some(Operation::Upload));
        assert_eq!(op(br#"{"operation":"delete"}"#), None);
        assert_eq!(op(b"not json"), None);
        let r = parse_request(br#"{"operation":"upload","ref":{"name":"refs/heads/main"}}"#).unwrap();
        assert_eq!(r.ref_name.as_deref(), Some("refs/heads/main"));
        for bad in [r#"{"name":"main"}"#, r#"{"name":"refs/heads/a b"}"#, r#"{"name":7}"#] {
            let body = format!(r#"{{"operation":"upload","ref":{bad}}}"#);
            assert_eq!(parse_request(body.as_bytes()).unwrap().ref_name, None, "{bad}");
        }
    }

    #[test]
    fn the_forwarded_body_is_the_judged_one() {
        // A parser that kept the first duplicate would read a download here.
        let r = parse_request(br#"{"operation":"download","objects":[],"operation":"upload"}"#).unwrap();
        assert_eq!(r.operation, Operation::Upload);
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v, json!({"operation": "upload", "objects": []}));
        assert_eq!(String::from_utf8(r.body).unwrap().matches("operation").count(), 1);
    }

    #[test]
    fn same_host_actions_point_at_the_proxy_and_lose_their_auth() {
        let body = json!({
            "transfer": "basic",
            "objects": [{
                "oid": "abc", "size": 3,
                "actions": {
                    "upload": {
                        "href": "https://gitlab.com/g/r.git/gitlab-lfs/objects/abc/3",
                        "header": {"Authorization": format!("Basic {TOKEN}"), "Content-Type": "application/octet-stream"},
                        "expires_in": 600
                    },
                    "verify": {"href": "https://gitlab.com/g/r.git/gitlab-lfs/objects/abc/3/verify?x=1", "expires_in": 999999}
                }
            }]
        });
        let (out, transfers) = rewrite_batch(&serde_json::to_vec(&body).unwrap(), "gitlab.com", PREFIX, TOKEN).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        let up = &v["objects"][0]["actions"]["upload"];
        assert_eq!(up["href"], format!("{PREFIX}/g/r.git/gitlab-lfs/objects/abc/3"));
        assert_eq!(up["header"], json!({"Content-Type": "application/octet-stream"}));
        assert_eq!(v["objects"][0]["actions"]["verify"]["href"], format!("{PREFIX}/g/r.git/gitlab-lfs/objects/abc/3/verify?x=1"));
        assert!(!String::from_utf8_lossy(&out).contains(TOKEN));
        assert_eq!(
            transfers,
            [
                Transfer { method: "PUT", path: "/g/r.git/gitlab-lfs/objects/abc/3".into(), ttl: Duration::from_secs(600) },
                Transfer { method: "POST", path: "/g/r.git/gitlab-lfs/objects/abc/3/verify?x=1".into(), ttl: MAX_TTL },
            ]
        );
    }

    #[test]
    fn other_host_actions_stay_but_never_carry_the_token() {
        let body = json!({"objects": [{"oid": "a", "size": 1, "actions": {"download": {
            "href": "https://storage.example/obj?sig=1",
            "header": {"Authorization": "RemoteAuth abc", "X-Leak": format!("x{TOKEN}x")}
        }}}]});
        let (out, transfers) = rewrite_batch(&serde_json::to_vec(&body).unwrap(), "gitlab.com", PREFIX, TOKEN).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        let dl = &v["objects"][0]["actions"]["download"];
        assert_eq!(dl["href"], "https://storage.example/obj?sig=1");
        assert_eq!(dl["header"], json!({"Authorization": "RemoteAuth abc"}));
        assert!(transfers.is_empty());
    }

    #[test]
    fn a_token_left_anywhere_refuses_the_answer() {
        let body = json!({"objects": [], "message": TOKEN});
        assert!(rewrite_batch(&serde_json::to_vec(&body).unwrap(), "gitlab.com", PREFIX, TOKEN).is_err());
        assert!(rewrite_batch(b"{", "gitlab.com", PREFIX, TOKEN).is_err());
        let no_href = json!({"objects": [{"actions": {"download": {"header": {}}}}]});
        assert!(rewrite_batch(&serde_json::to_vec(&no_href).unwrap(), "gitlab.com", PREFIX, TOKEN).is_err());
    }

    #[test]
    fn http_or_lookalike_hosts_are_not_on_the_account_host() {
        for href in ["http://gitlab.com/x", "https://gitlab.com.evil.io/x", "https://gitlab.com:8443/x"] {
            let body = json!({"objects": [{"actions": {"download": {"href": href}}}]});
            let (_, t) = rewrite_batch(&serde_json::to_vec(&body).unwrap(), "gitlab.com", PREFIX, TOKEN).unwrap();
            assert!(t.is_empty(), "{href}");
        }
    }

    #[test]
    fn allowlist_matches_run_host_method_and_exact_path() {
        let list = TransferList::default();
        list.add("r1", "gitlab.com", vec![Transfer { method: "PUT", path: "/g/r.git/o/1".into(), ttl: MAX_TTL }]);
        assert!(list.allows("r1", "gitlab.com", "PUT", "/g/r.git/o/1"));
        assert!(!list.allows("r2", "gitlab.com", "PUT", "/g/r.git/o/1"));
        assert!(!list.allows("r1", "gitlab.com", "GET", "/g/r.git/o/1"));
        assert!(!list.allows("r1", "gitlab.com", "PUT", "/g/r.git/o/1?x"));
        assert!(!list.allows("r1", "other.io", "PUT", "/g/r.git/o/1"));
        list.add("r1", "gitlab.com", vec![Transfer { method: "GET", path: "/old".into(), ttl: Duration::ZERO }]);
        assert!(!list.allows("r1", "gitlab.com", "GET", "/old"));
    }
}
