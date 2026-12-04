//! Loopback auth-injecting proxy for git smart-HTTP and Git LFS (AU-06 ADR,
//! decision 3). The PAT never leaves the app: a run's git is pointed here by
//! per-run `url.<proxy>/git/<host>/.insteadOf` entries (`wiring`), presents
//! its per-run credential through a 401 challenge answered by the Puppeteer
//! credential helper, and the proxy talks verified TLS to the account host
//! with the token injected (`upstream`). Fetch is allowed; a push is asked
//! once through the run's approver (`git`).
//!
//! Guard order on every request, before any body byte is read: `Host` must be
//! `127.0.0.1:<port>` (DNS rebinding) → no `Origin` / `Sec-Fetch-*` (a
//! browser page) → a live run's credential (`creds`) → a git route (`route`).

pub mod creds;
mod git;
mod headers;
mod lfs;
mod pktline;
mod rewrite;
mod route;
mod upstream;
pub mod wiring;

#[cfg(all(test, unix))]
mod e2e;
#[cfg(test)]
mod testutil;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_lfs;

use std::net::Ipv4Addr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;

use super::ApproverResolver;
use crate::db::Db;
use crate::runs::BrokerRuns;
pub use upstream::UpstreamOptions;

/// What the proxy serves with.
pub struct ProxyConfig {
    pub db: Db,
    /// The broker's approver resolver: a push is asked like a broker `Ask`.
    pub resolver: Arc<dyn ApproverResolver>,
    /// Live runs, with each run's credential digest.
    pub runs: BrokerRuns,
    pub upstream: UpstreamOptions,
}

/// The running proxy, kept in managed state for the app's lifetime. Dropping
/// it stops the listener.
pub struct ProxyHandle {
    /// The bound address (always `127.0.0.1:<ephemeral port>`).
    pub addr: std::net::SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl ProxyHandle {
    /// `http://127.0.0.1:<port>`, the base of every rewritten git URL.
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Shared {
    db: Db,
    resolver: Arc<dyn ApproverResolver>,
    runs: BrokerRuns,
    port: u16,
    upstream: upstream::Upstream,
    tickets: git::Tickets,
    transfers: lfs::TransferList,
}

/// Bind `127.0.0.1:<ephemeral>` and serve until the handle drops.
pub async fn start_proxy(cfg: ProxyConfig) -> Result<ProxyHandle, String> {
    let upstream = upstream::Upstream::new(&cfg.upstream)?;
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|e| format!("git proxy bind failed: {e}"))?;
    let addr = listener.local_addr().map_err(|e| format!("git proxy has no address: {e}"))?;
    let port = addr.port();
    let shared = Arc::new(Shared {
        db: cfg.db,
        resolver: cfg.resolver,
        runs: cfg.runs,
        port,
        upstream,
        tickets: Default::default(),
        transfers: Default::default(),
    });
    let app = Router::new().fallback(handle).with_state(shared);
    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::warn!(target: "puppeteer::broker", "git proxy stopped: {e}");
        }
    });
    Ok(ProxyHandle { addr, task })
}

async fn handle(State(s): State<Arc<Shared>>, req: Request) -> Response {
    let want = format!("127.0.0.1:{}", s.port);
    let host_ok = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).is_some_and(|h| h.eq_ignore_ascii_case(&want));
    if !host_ok || headers::from_browser(req.headers()) {
        return plain(StatusCode::FORBIDDEN, "forbidden");
    }
    let Some((user, password)) = headers::basic_credential(req.headers()) else {
        return challenge();
    };
    let Some((run_id, ctx)) = creds::find_run(&s.runs, &password) else {
        return challenge();
    };
    let Some(route) = route::parse(req.uri().path(), req.uri().query(), req.method().as_str()) else {
        return plain(StatusCode::NOT_FOUND, "not a git endpoint");
    };
    git::serve(&s, git::Caller { run_id, ctx, user }, route, req).await
}

/// No / wrong / ended credential: git asks its credential helper and retries.
fn challenge() -> Response {
    let mut r = plain(StatusCode::UNAUTHORIZED, "Puppeteer git proxy: credential required");
    r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"Puppeteer\""));
    r
}

fn plain(status: StatusCode, msg: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], Body::from(msg)).into_response()
}
