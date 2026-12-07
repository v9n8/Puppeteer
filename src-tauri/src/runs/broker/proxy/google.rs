//! AU-09: Google API calls of the built-in Google server, with the account's
//! access token added here. The token never leaves the app: no broker reply
//! carries it, and the proxy only sends it to `googleapis.com` and its
//! subdomains (`route::parse_api`), over verified HTTPS.
//!
//! `/google/<host>/<rest>` → `https://<host><rest>`. Headers from the server:
//! `X-Puppeteer-Google-Account` (label or email; the default account when
//! absent) and `X-Puppeteer-Refresh: 1` (mint a fresh token: the last call got
//! a 401). Gates per request, as the broker had them: the Google feature
//! switch and the run's built-in switch. An upstream 401 goes back as is, so
//! the server retries once with the refresh header. Denials are audited
//! (`tool=google argv=[proxy <host>]`), never with the token.

use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use sqlx::Row;

use super::{headers, Shared};
use crate::db::Db;
use crate::runs::broker::audit;

pub const ACCOUNT_HEADER: &str = "x-puppeteer-google-account";
pub const REFRESH_HEADER: &str = "x-puppeteer-refresh";

pub(super) async fn serve(s: &Shared, run_id: &str, project: &str, host: &str, rest: &str, req: Request) -> Response {
    let deny = |status: StatusCode, reason: &str| {
        audit::audit_request(run_id, "google", &["proxy".into(), host.into()], "deny", Some(reason));
        (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], format!("Puppeteer proxy: {reason}")).into_response()
    };
    if let Err(reason) = gates(&s.db, project, run_id).await {
        return deny(StatusCode::FORBIDDEN, &reason);
    }
    let selector = req.headers().get(ACCOUNT_HEADER).and_then(|v| v.to_str().ok()).and_then(decode_selector);
    let account = match pick_account(&s.db, selector.as_deref()).await {
        Ok(id) => id,
        Err(reason) => return deny(StatusCode::FORBIDDEN, &reason),
    };
    let refresh = req.headers().get(REFRESH_HEADER).is_some_and(|v| v.as_bytes() == b"1");
    let token = match mint(s, &account, refresh).await {
        Ok(t) => t,
        Err(reason) => return deny(StatusCode::FORBIDDEN, &reason),
    };
    let path = match req.uri().query() {
        Some(q) => format!("{rest}?{q}"),
        None => rest.to_string(),
    };
    let Some(url) = s.upstream.url(host, &path) else {
        return deny(StatusCode::BAD_REQUEST, "bad upstream request");
    };
    let mut out = headers::google_request(req.headers());
    headers::inject(&mut out, "authorization", &format!("Bearer {token}"));
    let method = req.method().clone();
    let body = (matches!(method, Method::POST | Method::PUT | Method::PATCH) || out.contains_key(header::CONTENT_LENGTH))
        .then(|| reqwest::Body::wrap_stream(req.into_body().into_data_stream()));
    let resp = match s.upstream.send(method, url, out, body).await {
        Ok(r) => r,
        Err(f) => return deny(StatusCode::BAD_GATEWAY, &f.reason(host)),
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let hdrs = headers::google_response(resp.headers());
    let mut r = Response::new(axum::body::Body::from_stream(resp.bytes_stream()));
    *r.status_mut() = status;
    *r.headers_mut() = hdrs;
    r
}

/// The account header is percent-encoded UTF-8 (`encodeURIComponent`): a
/// label need not be ASCII. Empty → the default account.
fn decode_selector(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(&format!("http://x/?a={}", raw.trim())).ok()?;
    let value = url.query_pairs().next().map(|(_, v)| v.into_owned())?;
    (!value.is_empty()).then_some(value)
}

/// Checked per request: a run launched with the server keeps it after a
/// switch goes off.
async fn gates(db: &Db, project: &str, run_id: &str) -> Result<(), String> {
    crate::features::require(db, crate::commands::google::FEATURE).await?;
    let on = crate::commands::run_mcp::run_uses_builtin(db, project, run_id, "google")
        .await
        .map_err(|_| "Google MCP lookup failed".to_string())?;
    if on {
        Ok(())
    } else {
        Err("the Google MCP server is switched off for this session".into())
    }
}

/// The id of the connected account named by `selector` (label or email), or
/// the default one. An unknown name lists the labels only.
pub async fn pick_account(db: &Db, selector: Option<&str>) -> Result<String, String> {
    let rows = sqlx::query("SELECT id, label, email, is_default FROM google_accounts ORDER BY is_default DESC, label")
        .fetch_all(db)
        .await
        .map_err(|_| "Google account lookup failed".to_string())?;
    let pick = match selector {
        Some(sel) => rows.iter().find(|r| {
            r.get::<String, _>("label") == sel || r.try_get::<String, _>("email").map(|e| e == sel).unwrap_or(false)
        }),
        None => rows.first(),
    };
    match pick {
        Some(row) => Ok(row.get("id")),
        None => {
            let labels: Vec<String> = rows.iter().map(|r| r.get::<String, _>("label")).collect();
            Err(format!("unknown Google account; connected: {}", labels.join(", ")))
        }
    }
}

/// A short-lived access token for `account` (cached app-side; `refresh`
/// mints a fresh one). The messages name the failing step, never a credential.
async fn mint(s: &Shared, account: &str, refresh: bool) -> Result<String, String> {
    #[cfg(test)]
    if let Some(f) = s.upstream.google_token {
        return f(account, refresh);
    }
    let _ = s;
    let client = reqwest::Client::new();
    crate::commands::gcalendar::access_token_for(&client, account, refresh)
        .await
        .map_err(|e| format!("Google token refresh failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::decode_selector;

    #[test]
    fn the_account_header_is_percent_decoded() {
        assert_eq!(decode_selector("work").as_deref(), Some("work"));
        assert_eq!(decode_selector("a%40x.io").as_deref(), Some("a@x.io"));
        assert_eq!(decode_selector("%E4%BB%95%E4%BA%8B%20A").as_deref(), Some("仕事 A"));
        assert_eq!(decode_selector(""), None);
        assert_eq!(decode_selector("  "), None);
    }
}
