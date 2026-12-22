//! Loopback auth-injecting proxy for git smart-HTTP and Git LFS (AU-06 ADR,
//! decision 3). The PAT never leaves the app: a run's git is pointed here by
//! per-run `url.<proxy>/git/<host>/.insteadOf` entries (`wiring`), presents
//! its per-run credential through a 401 challenge answered by the Puppeteer
//! credential helper, and the proxy talks verified TLS to the account host
//! with the token injected (`upstream`). Fetch is allowed; a push is asked
//! once through the run's approver (`git`).
//!
//! AU-09: the same listener and run credential serve MCP servers' secret
//! headers and the conductor bearer (`mcp`), and Google API calls with the
//! account's access token (`google`), presented as `X-Puppeteer-Proxy`.
//!
//! Guard order on every request, before any body byte is read: `Host` must be
//! `127.0.0.1:<port>` (DNS rebinding) → no `Origin` / `Sec-Fetch-Site|Dest` (a
//! browser page) → a live run's credential (`creds`) → a route (`route`).
//! TU-05: git routes also accept the ship dialog's push credential
//! (`app_push`): push routes only, never a prompt, never `/mcp` / `/google`.

pub mod app_push;
pub mod creds;
mod git;
mod google;
mod headers;
mod lfs;
mod mcp;
mod pktline;
mod push_ticket;
mod rewrite;
mod route;
mod sse;
mod upstream;
pub mod wiring;

// Unix only: Git runs the #!/usr/bin/env node credential helper through sh on Windows (MANUAL there).
#[cfg(all(test, unix))]
mod e2e;
#[cfg(test)]
mod testutil;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_app_push;
#[cfg(test)]
mod tests_lfs;
#[cfg(test)]
mod tests_mcp;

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
/// The `host[:port]` an account's token may be sent to (the commit dialog's push checks).
pub(crate) use rewrite::account_authority;

/// What the proxy serves with.
pub struct ProxyConfig {
    pub db: Db,
    /// The broker's approver resolver: a push is asked like a broker `Ask`.
    pub resolver: Arc<dyn ApproverResolver>,
    /// Live runs, with each run's credential digest.
    pub runs: BrokerRuns,
    pub upstream: UpstreamOptions,
    /// The conductor registry (`/mcp/@conductor`); `None` → that route is refused.
    pub conductor: Option<crate::conductor::ConductorState>,
    /// The ship dialog's push credentials (git push routes only, `app_push`).
    pub app_pushes: app_push::AppPushes,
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
    tickets: push_ticket::Tickets,
    transfers: lfs::TransferList,
    conductor: Option<crate::conductor::ConductorState>,
    app_pushes: app_push::AppPushes,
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
        conductor: cfg.conductor,
        app_pushes: cfg.app_pushes,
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
    if route::is_api(req.uri().path()) {
        return api(&s, req).await;
    }
    let Some((user, password)) = headers::basic_credential(req.headers()) else {
        return challenge();
    };
    // A live run's credential, else one the ship dialog registered for its push.
    let caller = match creds::find_run(&s.runs, &password) {
        Some((run_id, ctx)) => git::Caller { run_id, ctx, user, app_push: None },
        None => match s.app_pushes.find(&password) {
            Some(p) => git::Caller::app_push(p, user),
            None => return challenge(),
        },
    };
    let Some(route) = route::parse(req.uri().path(), req.uri().query(), req.method().as_str()) else {
        return plain(StatusCode::NOT_FOUND, "not a git endpoint");
    };
    git::serve(&s, caller, route, req).await
}

/// `/mcp/…` and `/google/…`: the run credential in `X-Puppeteer-Proxy`
/// (none, wrong or ended → 403, nothing read or forwarded), then the route.
async fn api(s: &Shared, req: Request) -> Response {
    let Some((run_id, ctx)) = headers::proxy_credential(req.headers()).and_then(|c| creds::find_run(&s.runs, &c)) else {
        return plain(StatusCode::FORBIDDEN, "Puppeteer proxy: credential required");
    };
    let project = ctx.project_id.clone().unwrap_or_default();
    match route::parse_api(req.uri().path()) {
        Some(route::ApiRoute::Mcp { server, rest }) => mcp::serve(s, &run_id, &project, &server, &rest, req).await,
        Some(route::ApiRoute::Google { host, rest }) => google::serve(s, &run_id, &project, &host, &rest, req).await,
        None => plain(StatusCode::NOT_FOUND, "not a Puppeteer proxy endpoint"),
    }
}

/// The proxy base URL for a run's MCP config, when the proxy runs (then
/// `wiring::wire` gave the run its credential env too).
pub fn run_proxy(app: &tauri::AppHandle) -> Option<String> {
    use tauri::Manager;
    Some(app.try_state::<ProxyHandle>()?.base_url())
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
