//! git smart-HTTP and LFS routes: pick the account, decide, inject the token,
//! forward. Fetch (`upload-pack`) is allowed; a push (`receive-pack`, an LFS
//! upload batch) is asked once through the run's approver — Bypass approves,
//! "allow for this run" never applies to it (`run_memory` has no key for
//! git). An approval opens a single-use push ticket for that repo, so an LFS
//! push asks once, before any object is uploaded, and its receive-pack POST
//! rides on it. A denial reaches git as an `ERR` pkt-line for fetch
//! (`remote error:`), as a rejected push status or side-band error for a push
//! (`[remote rejected]` / `remote:`), as a JSON `message` for git-lfs; nothing
//! is forwarded.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;

use super::pktline::{self, Commands};
use super::route::{GitRoute, Kind, Service};
use super::rewrite::account_authority;
use super::{headers, lfs, Shared};
use crate::runs::broker::policy::{self, PolicyDecision};
use crate::runs::broker::token::{self, AccountSelect, GitAccount};
use crate::runs::broker::{audit, BrokerRequest};
use crate::runs::BrokerRunCtx;

/// Command section of a push read for the prompt, at most.
const MAX_COMMANDS: usize = 1024 * 1024;
/// Push body read while the prompt waits, so a git that goes away is seen.
const WATCH_BUFFER: usize = 8 * 1024 * 1024;
const MAX_LFS_REQUEST: usize = 1024 * 1024;
const MAX_LFS_ANSWER: usize = 8 * 1024 * 1024;
const TICKET_TTL: Duration = Duration::from_secs(600);
/// The helper's username when the command picked no account.
const NO_SELECTOR: &str = "puppeteer";
const LFS_JSON: &str = "application/vnd.git-lfs+json";

/// Who is calling: the run the credential belongs to, and the Basic username
/// (`PUPPETEER_GIT_ACCOUNT`, or [`NO_SELECTOR`]).
pub(super) struct Caller {
    pub run_id: String,
    pub ctx: BrokerRunCtx,
    pub user: String,
}

/// Open push approvals, keyed by run + host + repo.
#[derive(Default)]
pub(super) struct Tickets(Mutex<HashMap<(String, String, String), Instant>>);

impl Tickets {
    fn key(run_id: &str, r: &GitRoute) -> (String, String, String) {
        (run_id.to_string(), r.host.clone(), r.repo_key())
    }
    fn open(&self, run_id: &str, r: &GitRoute) {
        if let Ok(mut m) = self.0.lock() {
            m.retain(|_, until| *until > Instant::now());
            m.insert(Self::key(run_id, r), Instant::now() + TICKET_TTL);
        }
    }
    fn holds(&self, run_id: &str, r: &GitRoute) -> bool {
        self.0.lock().is_ok_and(|m| m.get(&Self::key(run_id, r)).is_some_and(|u| *u > Instant::now()))
    }
    /// The push's receive-pack POST closes its ticket.
    fn take(&self, run_id: &str, r: &GitRoute) -> bool {
        self.0.lock().is_ok_and(|mut m| m.remove(&Self::key(run_id, r)).is_some_and(|u| u > Instant::now()))
    }
}

/// A body to forward: bytes already read, then (maybe) the rest of the stream.
enum Upload {
    None,
    Bytes(Bytes),
    Stream(Vec<Bytes>, axum::body::BodyDataStream),
}

impl Upload {
    /// Read the rest of git's body, so a denial reaches it as an answer and
    /// not as a broken pipe in the middle of its upload.
    async fn drain(self) {
        if let Upload::Stream(_, mut rest) = self {
            while let Some(Ok(_)) = rest.next().await {}
        }
    }

    fn into_body(self) -> Option<reqwest::Body> {
        match self {
            Upload::None => None,
            Upload::Bytes(b) => Some(reqwest::Body::from(b)),
            Upload::Stream(head, rest) => {
                let head = futures_util::stream::iter(head.into_iter().map(Ok::<Bytes, axum::Error>));
                Some(reqwest::Body::wrap_stream(head.chain(rest)))
            }
        }
    }
}

pub(super) async fn serve(s: &Shared, caller: Caller, route: GitRoute, req: Request) -> Response {
    let deny = |reason: &str| denial(&route, reason);
    let selector = Some(caller.user.trim()).filter(|u| !u.is_empty() && !u.eq_ignore_ascii_case(NO_SELECTOR));
    let sel = AccountSelect { run_id: Some(&caller.run_id), account: selector, url_username: route.url_user.as_deref() };
    let project = caller.ctx.project_id.clone().unwrap_or_default();
    let acct = match token::pick_git_account(&s.db, &project, "git", Some(&route.host), sel).await {
        Ok(Some(a)) if account_authority(&a.host).as_deref() == Some(route.host.as_str()) => a,
        other => {
            let reason = match other {
                Err(e) if e.starts_with(token::UNKNOWN_GIT_ACCOUNT) => e,
                Err(_) => "account lookup failed".to_string(),
                Ok(_) => no_account(&route),
            };
            Upload::Stream(Vec::new(), req.into_body().into_data_stream()).drain().await;
            return deny(&reason);
        }
    };

    let (method, headers_in) = (req.method().clone(), req.headers().clone());
    let mut query = None;
    let upload = match route.kind {
        Kind::InfoRefs(svc) => {
            if svc == Service::UploadPack {
                audit::audit_request(&caller.run_id, "git", &["fetch".into(), route.target()], "allow", None);
            }
            query = req.uri().query().map(str::to_string);
            Upload::None
        }
        Kind::UploadPack => Upload::Stream(Vec::new(), req.into_body().into_data_stream()),
        Kind::LfsLocksVerify => match axum::body::to_bytes(req.into_body(), MAX_LFS_REQUEST).await {
            Ok(b) => Upload::Bytes(b),
            Err(_) => return deny("Git LFS request too large"),
        },
        Kind::LfsLocksList => {
            query = req.uri().query().map(str::to_string);
            Upload::None
        }
        Kind::ReceivePack => match receive_pack(s, &caller, &project, &acct, &route, req).await {
            Ok(u) => u,
            Err(r) => return r,
        },
        Kind::LfsBatch => {
            let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_LFS_REQUEST).await else {
                return deny("Git LFS batch request too large");
            };
            let Some(batch) = lfs::parse_request(&body) else {
                return deny("unknown Git LFS batch operation");
            };
            if batch.operation == lfs::Operation::Upload && !s.tickets.holds(&caller.run_id, &route) {
                // The approval opens the push ticket: the ref push that follows
                // goes through without a second prompt, so the prompt says so.
                let mut argv = vec!["push".into(), route.target()];
                argv.extend(batch.ref_name.clone());
                argv.push("(Git LFS objects, then the ref push that follows)".into());
                if !ask(s, &caller.run_id, &project, &acct, argv, "push", Upload::None).await.0 {
                    return deny(&push_reason(&acct));
                }
                s.tickets.open(&caller.run_id, &route);
            }
            Upload::Bytes(Bytes::from(batch.body))
        }
        Kind::LfsLockWrite => {
            let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_LFS_REQUEST).await else {
                return deny("Git LFS request too large");
            };
            if !s.tickets.holds(&caller.run_id, &route) {
                let argv = vec!["lfs-lock".into(), route.target()];
                if !ask(s, &caller.run_id, &project, &acct, argv, "lfs-lock", Upload::None).await.0 {
                    return deny(&reason_for(&acct, "lfs-lock"));
                }
            }
            Upload::Bytes(body)
        }
        Kind::Transfer => {
            query = req.uri().query().map(str::to_string);
            let full = match &query {
                Some(q) => format!("{}?{q}", route.rest),
                None => route.rest.clone(),
            };
            if !s.transfers.allows(&caller.run_id, &route.host, method.as_str(), &full) {
                return super::plain(StatusCode::NOT_FOUND, "not a git endpoint");
            }
            if method == Method::GET {
                Upload::None
            } else {
                Upload::Stream(Vec::new(), req.into_body().into_data_stream())
            }
        }
    };

    let tok = match token::resolve_token_for_project(&s.db, &project, "git", Some(&route.host), sel).await {
        Ok(Some(t)) if account_authority(&t.host).as_deref() == Some(route.host.as_str()) => t,
        other => {
            let reason = match other {
                Err(e) if e.starts_with(token::GIT_TOKEN_UNAVAILABLE) || e.starts_with(token::UNKNOWN_GIT_ACCOUNT) => e,
                Err(_) => "token resolve error".to_string(),
                Ok(_) => no_account(&route),
            };
            upload.drain().await;
            return deny(&reason);
        }
    };
    let user = tok.username.clone().unwrap_or_else(|| fallback_user(acct.provider).to_string());
    let path = match &query {
        Some(q) => format!("{}?{q}", route.rest),
        None => route.rest.clone(),
    };
    let (Some(url), Some(auth)) = (s.upstream.url(&route.host, &path), headers::basic_value(&user, &tok.token)) else {
        upload.drain().await;
        return deny("bad upstream request");
    };
    let mut out_headers = headers::request(&headers_in, route.kind != Kind::LfsBatch);
    if route.kind == Kind::LfsBatch {
        // The re-written batch request has its own length.
        out_headers.remove(header::CONTENT_LENGTH);
    }
    out_headers.insert(header::AUTHORIZATION, auth);
    let resp = match s.upstream.send(method, url, out_headers, upload.into_body()).await {
        Ok(r) => r,
        Err(f) => {
            tracing::warn!(target: "puppeteer::broker", "git proxy: upstream {f:?} for {}", route.host);
            return deny(&f.reason(&route.host));
        }
    };
    respond(s, &caller.run_id, &acct, &route, &tok.token, resp).await
}

/// A push: read the refs, take the push ticket or ask, keep watching git
/// while the prompt waits. `Ok` = forward this body.
async fn receive_pack(
    s: &Shared,
    caller: &Caller,
    project: &str,
    acct: &GitAccount,
    route: &GitRoute,
    req: Request,
) -> Result<Upload, Response> {
    let gzip = req.headers().get(header::CONTENT_ENCODING).is_some_and(|v| v.as_bytes() != b"identity");
    let mut stream = req.into_body().into_data_stream();
    let mut head: Vec<u8> = Vec::new();
    let mut ended = false;
    let commands = loop {
        let c = if gzip { Commands::Unreadable } else { pktline::parse_commands(&head, ended) };
        if c != Commands::NeedMore {
            break c;
        }
        if head.len() >= MAX_COMMANDS {
            break Commands::Unreadable;
        }
        match stream.next().await {
            Some(Ok(b)) => head.extend_from_slice(&b),
            Some(Err(_)) => return Err(gone()),
            None => ended = true,
        }
    };
    let head = vec![Bytes::from(head)];
    let (updates, caps) = match commands {
        // git's auth probe before a big push writes nothing.
        Commands::Probe => return Ok(Upload::Stream(head, stream)),
        Commands::Refs(r, c) => (r, c),
        _ => (Vec::new(), Vec::new()),
    };
    let mut argv = vec!["push".to_string(), route.target()];
    if updates.is_empty() {
        argv.push("(refs not shown)".to_string());
    }
    argv.extend(pktline::shown_refs(&updates));
    if s.tickets.take(&caller.run_id, route) {
        audit::audit_request(&caller.run_id, "git", &argv, "allow", Some("push approved with its Git LFS upload"));
        return Ok(Upload::Stream(head, stream));
    }
    let watch = Upload::Stream(head, stream);
    match ask(s, &caller.run_id, project, acct, argv, "push", watch).await {
        (true, Some(body)) => Ok(body),
        (_, None) => Err(gone()),
        (false, Some(rest)) => {
            rest.drain().await;
            let body = pktline::push_denial(&updates, &caps, &push_reason(acct));
            Err(git_answer("application/x-git-receive-pack-result", body))
        }
    }
}

/// Ask the run's approver. With a streamed `watch` body, the body is read on
/// (up to [`WATCH_BUFFER`]) while the prompt waits: git going away drops the
/// prompt (`None` back). Otherwise the body comes back to be forwarded.
async fn ask(
    s: &Shared,
    run_id: &str,
    project: &str,
    acct: &GitAccount,
    argv: Vec<String>,
    op: &str,
    watch: Upload,
) -> (bool, Option<Upload>) {
    let reason = reason_for(acct, op);
    let req = BrokerRequest {
        project_id: project.to_string(),
        tool: "git".into(),
        argv: argv.clone(),
        run_id: Some(run_id.to_string()),
        ..Default::default()
    };
    let approve = async {
        match s.resolver.resolve(Some(run_id)).await {
            Some(a) => a.approve(&req, &reason).await,
            None => false,
        }
    };
    tokio::pin!(approve);
    let (approved, watch) = match watch {
        Upload::Stream(mut head, mut rest) => {
            let (mut read, mut ended) = (0usize, false);
            let approved = loop {
                tokio::select! {
                    ok = &mut approve => break Some(ok),
                    chunk = rest.next(), if !ended && read < WATCH_BUFFER => match chunk {
                        Some(Ok(b)) => { read += b.len(); head.push(b); }
                        Some(Err(_)) => break None,
                        None => ended = true,
                    },
                }
            };
            match approved {
                Some(ok) => (ok, Some(Upload::Stream(head, rest))),
                None => {
                    audit::audit_request(run_id, "git", &argv, "deny", Some("git disconnected before the answer"));
                    return (false, None);
                }
            }
        }
        other => (approve.await, Some(other)),
    };
    let decision = if approved { "allow" } else { "deny" };
    audit::audit_request(run_id, "git", &argv, decision, (!approved).then_some(reason.as_str()));
    (approved, watch)
}

/// The policy's own wording (`gitPush` in the prompt), with the account.
fn reason_for(acct: &GitAccount, op: &str) -> String {
    let base = match policy::evaluate_policy("git", &[op.to_string()]) {
        PolicyDecision::Ask { reason } => reason,
        _ => "git write — needs confirmation".to_string(),
    };
    format!("{base} (as {} account {})", provider(acct.provider), acct.display())
}

fn push_reason(acct: &GitAccount) -> String {
    reason_for(acct, "push")
}

fn provider(p: &str) -> &'static str {
    if p == "github" {
        "GitHub"
    } else {
        "GitLab"
    }
}

/// Upstream user when the account row has none (as the old helper sent).
fn fallback_user(p: &str) -> &'static str {
    if p == "github" {
        "x-access-token"
    } else {
        "oauth2"
    }
}

/// The upstream answer, passed back: a rejected token and an off-host
/// redirect become denials; an LFS batch answer is rewritten.
async fn respond(s: &Shared, run_id: &str, acct: &GitAccount, route: &GitRoute, token: &str, resp: reqwest::Response) -> Response {
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED {
        // Passing it on would make git retry and erase the credential.
        return denial(
            route,
            &format!("{} rejected the linked {} account's token — reconnect it in Puppeteer", route.host, provider(acct.provider)),
        );
    }
    let mut out = headers::response(resp.headers());
    if status.is_redirection() {
        let prefix = format!("http://127.0.0.1:{}{}", s.port, route.prefix());
        let loc = resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok());
        let Some(to) = loc.and_then(|l| super::rewrite::rewrite_location(l, &route.host, &prefix)) else {
            return denial(route, &format!("{} redirected outside the account host — refused", route.host));
        };
        let Ok(v) = HeaderValue::from_str(&to) else {
            return denial(route, "bad redirect");
        };
        out.insert(header::LOCATION, v);
        out.remove(header::CONTENT_LENGTH);
        return (status, out, Body::empty()).into_response();
    }
    if route.kind == Kind::LfsBatch && status.is_success() {
        let prefix = format!("http://127.0.0.1:{}{}", s.port, route.prefix());
        let body = match read_capped(resp, MAX_LFS_ANSWER).await {
            Some(b) => b,
            None => return denial(route, "Git LFS batch answer too large or broken"),
        };
        let Ok((rewritten, transfers)) = lfs::rewrite_batch(&body, &route.host, &prefix, token) else {
            return denial(route, "Git LFS batch answer refused");
        };
        s.transfers.add(run_id, &route.host, transfers);
        out.remove(header::CONTENT_LENGTH);
        return (status, out, Body::from(rewritten)).into_response();
    }
    (status, out, Body::from_stream(resp.bytes_stream())).into_response()
}

async fn read_capped(resp: reqwest::Response, cap: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        out.extend_from_slice(&chunk.ok()?);
        if out.len() > cap {
            return None;
        }
    }
    Some(out)
}

/// git went away mid-request; nobody reads this answer.
fn gone() -> Response {
    StatusCode::BAD_REQUEST.into_response()
}

fn no_account(route: &GitRoute) -> String {
    format!("no GitHub or GitLab account for {} is linked to this project", route.host)
}

/// A refusal in the form the caller shows: an `ERR` pkt-line for fetch and
/// ref advertisements (`remote error: <reason>`), a side-band error for a push
/// (`remote: <reason>`), a JSON `message` for git-lfs.
fn denial(route: &GitRoute, reason: &str) -> Response {
    match route.kind {
        Kind::InfoRefs(svc) => git_answer(&format!("application/x-{}-advertisement", svc.name()), pktline::err_packet(reason)),
        Kind::UploadPack => git_answer("application/x-git-upload-pack-result", pktline::err_packet(reason)),
        Kind::ReceivePack => git_answer("application/x-git-receive-pack-result", pktline::push_error(reason)),
        _ => {
            let body = serde_json::json!({ "message": reason }).to_string();
            (StatusCode::FORBIDDEN, [(header::CONTENT_TYPE, LFS_JSON)], body).into_response()
        }
    }
}

/// A `200` smart-HTTP answer: git reads the denial from the body.
fn git_answer(content_type: &str, body: Vec<u8>) -> Response {
    let headers = [(header::CONTENT_TYPE, content_type.to_string()), (header::CACHE_CONTROL, "no-cache".to_string())];
    (StatusCode::OK, headers, body).into_response()
}
