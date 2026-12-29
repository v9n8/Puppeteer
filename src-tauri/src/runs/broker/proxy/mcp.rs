//! AU-09: HTTP / SSE MCP servers and the conductor, with their secret headers
//! injected here so they are never in a config, an env or a helper's output.
//!
//! - `/mcp/<id>/<rest>`: a user server enabled for the run (`run_mcp`, as the
//!   broker checks a stdio server). The upstream is the origin of the
//!   server's saved URL — never client-chosen — plus `<rest>` and the query;
//!   the server's secret headers replace same-name client headers. An
//!   `http://` URL is used only because the user saved it so.
//! - `/mcp/@conductor/<rest>`: the loopback conductor, with the bearer of the
//!   calling run's own conductor session (same project), as the broker gave
//!   it before.
//!
//! Bodies stream both ways (POSTs, SSE answers, long GETs). A legacy `sse`
//! server's `endpoint` event is mapped onto the proxy (`sse`). Denials are
//! audited (`tool=mcp argv=[proxy <id>]`), never with a header value.

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;

use super::sse::SseRewriter;
use super::{headers, Shared};
use crate::runs::broker::audit;
use crate::runs::broker::mcp_creds::{self, CONDUCTOR_SERVER};

/// Where one request goes and what it carries. Holds secret header values:
/// never `Debug`, never logged.
struct Target {
    /// `scheme://host[:port]`
    origin: String,
    inject: Vec<(String, String)>,
    /// Legacy SSE: rewrite the `endpoint` event under this prefix.
    sse_prefix: Option<String>,
}

pub(super) async fn serve(s: &Shared, run_id: &str, project: &str, server: &str, rest: &str, req: Request) -> Response {
    let deny = |status: StatusCode, reason: &str| {
        audit::audit_request(run_id, "mcp", &["proxy".into(), server.into()], "deny", Some(reason));
        (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], format!("Puppeteer proxy: {reason}")).into_response()
    };
    let target = match target(s, run_id, project, server).await {
        Ok(t) => t,
        Err(reason) => return deny(StatusCode::FORBIDDEN, &reason),
    };
    let path = match req.uri().query() {
        Some(q) => format!("{rest}?{q}"),
        None => rest.to_string(),
    };
    let Ok(url) = reqwest::Url::parse(&format!("{}{path}", target.origin)) else {
        return deny(StatusCode::BAD_REQUEST, "bad upstream request");
    };
    let mut out = headers::mcp_request(req.headers());
    for (k, v) in &target.inject {
        if !headers::inject(&mut out, k, v) {
            // The header's name only: its value is a secret.
            tracing::warn!(target: "puppeteer::broker", "mcp proxy: server {server} has an unusable secret header {k:?}");
        }
    }
    let method = req.method().clone();
    let body = (matches!(method, Method::POST | Method::PUT | Method::PATCH) || out.contains_key(header::CONTENT_LENGTH))
        .then(|| reqwest::Body::wrap_stream(req.into_body().into_data_stream()));
    let resp = match s.upstream.send(method, url, out, body).await {
        Ok(r) => r,
        Err(f) => {
            let host = target.origin.split("://").nth(1).unwrap_or_default().to_string();
            return deny(StatusCode::BAD_GATEWAY, &f.reason(&host));
        }
    };
    respond(resp, target.sse_prefix.map(|p| (p, target.origin)))
}

async fn target(s: &Shared, run_id: &str, project: &str, server: &str) -> Result<Target, String> {
    if server == CONDUCTOR_SERVER {
        let cst = s.conductor.as_ref().ok_or("conductor unavailable")?;
        // The session is keyed by the conductor's own run id: a run only ever
        // reaches the conductor with its own session's token.
        let session = cst.session(run_id).filter(|x| x.project_id == project).ok_or("not a conductor run")?;
        let port = cst.port();
        if port == 0 {
            return Err("conductor unavailable".into());
        }
        let bearer = format!("Bearer {}", session.token);
        return Ok(Target { origin: format!("http://127.0.0.1:{port}"), inject: vec![("authorization".into(), bearer)], sse_prefix: None });
    }
    let saved = mcp_creds::server_for_run(&s.db, project, run_id, server).await?;
    if !matches!(saved.transport.as_str(), "http" | "sse") {
        return Err("MCP server is not an HTTP server".into());
    }
    let url = saved.url.as_deref().and_then(|u| reqwest::Url::parse(u).ok()).ok_or("MCP server has no valid URL")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("MCP server has no valid URL".into());
    }
    let origin = url.origin().ascii_serialization();
    let mut inject: Vec<(String, String)> =
        crate::commands::mcp_secret_reads::stored(server.to_string()).await?.headers.into_iter().collect();
    inject.sort();
    let sse_prefix = (saved.transport == "sse").then(|| format!("/mcp/{server}"));
    Ok(Target { origin, inject, sse_prefix })
}

fn respond(resp: reqwest::Response, sse: Option<(String, String)>) -> Response {
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut hdrs = headers::mcp_response(resp.headers());
    let event_stream = hdrs
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("text/event-stream"));
    let body = match sse.filter(|_| event_stream) {
        Some((prefix, origin)) => {
            hdrs.remove(header::CONTENT_LENGTH);
            Body::from_stream(rewritten(resp.bytes_stream(), SseRewriter::new(&prefix, &origin)))
        }
        None => Body::from_stream(resp.bytes_stream()),
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    *r.headers_mut() = hdrs;
    r
}

/// The upstream SSE body through `rw`, chunk by chunk; what it still holds
/// goes out at the end.
fn rewritten<S>(upstream: S, rw: SseRewriter) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static
where
    S: futures_util::Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
{
    futures_util::stream::unfold((Box::pin(upstream), rw, false), |(mut up, mut rw, done)| async move {
        if done {
            return None;
        }
        match up.next().await {
            Some(Ok(chunk)) => {
                let out = Bytes::from(rw.push(&chunk));
                Some((Ok(out), (up, rw, false)))
            }
            Some(Err(_)) => Some((Err(std::io::Error::other("the MCP server's stream broke")), (up, rw, true))),
            None => {
                let tail = Bytes::from(rw.finish());
                Some((Ok(tail), (up, rw, true)))
            }
        }
    })
}
