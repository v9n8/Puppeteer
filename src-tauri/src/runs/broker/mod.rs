//! Credential broker (AU-07).
//!
//! Tools served: `gh`/`glab` (tokens), `aws` (minted creds), `az` (the linked
//! Azure account's config dir), `terraform` (AWS and/or Azure) — all through
//! `exec`: the app runs the tool with the credential in that child's env and
//! relays its stdio, so no reply carries a secret. git, HTTP MCP headers, the
//! conductor bearer and Google go through the loopback `proxy` (AU-08, AU-09);
//! a stdio MCP server with secret env runs through `exec` too (`mcp_creds`).
//!
//! An app-wide local server (a Unix socket; a named pipe on Windows, see
//! `pipe`) that receives NDJSON requests, applies the pure policy engine
//! (`policy`), consults the run's `Approver` on `Ask` and resolves the
//! project's credentials fail-closed (`token`). Every request is audited
//! without a secret.

pub mod approver;
pub mod audit;
pub mod exec;
pub mod github_inbox;
pub(crate) mod git_pick;
pub mod mcp_creds;
#[cfg(windows)]
mod pipe;
pub mod policy;
pub mod proxy;
pub mod run_secret;
pub mod token;
#[cfg(test)]
mod tests_cloud_pick;
#[cfg(test)]
mod tests_run_secret;

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixListener;

use crate::db::Db;
use approver::Approver;
use async_trait::async_trait;
use policy::PolicyDecision;
use tauri::AppHandle;

/// Request sent by the shim over the socket (one NDJSON line).
#[derive(Debug, Default, Deserialize)]
pub struct BrokerRequest {
    pub project_id: String,
    pub tool: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub host: Option<String>,
    /// The run that issued this request. The app-wide singleton broker uses
    /// it to route an `Ask` to the right run's permission modal. Absent, or not
    /// a live run of `project_id` → every request is denied.
    #[serde(default)]
    pub run_id: Option<String>,
    /// The broker secret of `run_id` (see `run_secret`); a wrong or missing one
    /// is denied.
    #[serde(default)]
    pub run_secret: Option<run_secret::RunSecret>,
    /// gh / glab: the account the command picked (`PUPPETEER_GIT_ACCOUNT`) —
    /// label, username or id of one of the project's enabled accounts. Absent →
    /// the default account.
    #[serde(default)]
    pub account: Option<String>,
    /// aws / terraform: the AWS account the command picked (`PUPPETEER_AWS_ACCOUNT`)
    /// — label, account id, profile name or id of an enabled account. Absent →
    /// the default account.
    #[serde(default)]
    pub aws_account: Option<String>,
    /// aws only: the `--profile` value the shim stripped from the command. Picks
    /// that enabled account; with several enabled, an unknown one is denied.
    #[serde(default)]
    pub aws_profile: Option<String>,
    /// az / terraform: the Azure account the command picked
    /// (`PUPPETEER_AZURE_ACCOUNT`) — label, subscription or id of an enabled account.
    /// Absent → the default account.
    #[serde(default)]
    pub azure_account: Option<String>,
    /// mcp only: the user stdio server to start (see `mcp_creds`).
    #[serde(default)]
    pub server: Option<String>,
    /// gh / glab: AI traces in the text to post (`policy::ai_trace`).
    #[serde(default)]
    pub ai_trace_hits: Vec<String>,
    /// `op:"exec"`: the app runs the tool (see `exec`).
    #[serde(flatten)]
    pub exec: exec::ExecFields,
}

/// Response returned to the client (one NDJSON line): a non-secret reply
/// only, for every tool. Never add a secret field (AU-06 ADR, P1).
#[derive(Serialize, Default)]
pub struct BrokerResponse {
    pub decision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Label of the AWS account used (not a secret), so the aws shim can tell
    /// the agent which account a `--profile` resolved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_account_label: Option<String>,
    /// az / terraform: the linked Azure account is used, so the shim watches
    /// stderr for an MFA rejection.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub azure: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl BrokerResponse {
    fn deny(reason: impl Into<String>) -> Self {
        BrokerResponse {
            decision: "deny".into(),
            reason: Some(reason.into()),
            ..Default::default()
        }
    }
}

/// Resolves the right `Approver` for a request at serve time. The singleton
/// broker serves many runs from one socket, so it cannot hold a single
/// run-bound approver; instead it asks this resolver, per request, for the
/// approver of `run_id`. Returning `None` means "no live run to approve
/// against" → the caller fail-closed denies any `Ask`.
#[async_trait]
pub trait ApproverResolver: Send + Sync {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>>;

    /// The project of live run `run_id` as registered when the run started —
    /// not as claimed by the request. `None` (unknown / ended run) → deny.
    fn run_project(&self, _run_id: &str) -> Option<String> {
        None
    }

    /// Whether `presented` is live run `run_id`'s broker secret. Fail-closed:
    /// a resolver that does not say denies everything.
    fn run_secret_matches(&self, _run_id: &str, _presented: Option<&str>) -> bool {
        false
    }
}

/// Config for the app-wide singleton broker.
pub struct BrokerConfig {
    /// Label used for the socket file name (`<label>.sock`), or the end of the
    /// pipe name on Windows. One stable label ("app") gives one long-lived
    /// socket shared by every run.
    pub socket_label: String,
    /// Per-request approver resolver (see `ApproverResolver`).
    pub resolver: Arc<dyn ApproverResolver>,
    /// App handle for user-facing side effects (e.g. an OS notification when an
    /// AWS SSO session expires mid-run). `None` in unit tests — notifications are
    /// then skipped, everything else is unchanged.
    pub app: Option<AppHandle>,
    /// Where `op:"exec"` finds the real tools.
    pub exec: exec::ExecConfig,
}

/// Handle to a running broker. Dropping it aborts the accept loop and removes the
/// socket file (best-effort — never panics if the file is already gone). On
/// Windows the pipe goes away with its last server instance, closed by the abort.
pub struct BrokerHandle {
    /// Unix socket path, or the named-pipe name (`\\.\pipe\…`) on Windows. The
    /// shim's `net.createConnection` takes either.
    pub path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl BrokerHandle {
    /// Explicit stop: abort the loop and remove the socket file.
    #[allow(dead_code)] // used once the broker is wired into the run path
    pub fn stop(self) {
        // Dropping runs the same cleanup.
        drop(self);
    }
}

impl Drop for BrokerHandle {
    fn drop(&mut self) {
        self.task.abort();
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
fn socket_path(label: &str) -> PathBuf {
    socket_dir().join(format!("{label}.sock"))
}

/// macOS: `$TMPDIR` is already per user (`/var/folders/…`, mode 0700).
#[cfg(all(unix, not(target_os = "linux")))]
fn socket_dir() -> PathBuf {
    std::env::temp_dir().join("puppeteer-broker")
}

#[cfg(target_os = "linux")]
fn socket_dir() -> PathBuf {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    linux_socket_dir(std::env::var_os("XDG_RUNTIME_DIR"), &std::env::temp_dir(), uid)
}

/// Linux: `$XDG_RUNTIME_DIR` (per user, mode 0700) when the session has one.
/// Otherwise a per-uid dir in the shared `/tmp`: a fixed name there could be
/// created first by another local user, who could then swap our socket for
/// theirs and answer the shims. A relative value is ignored, as the XDG spec says.
#[cfg(any(target_os = "linux", all(unix, test)))]
fn linux_socket_dir(
    xdg_runtime_dir: Option<std::ffi::OsString>,
    tmp: &std::path::Path,
    uid: u32,
) -> PathBuf {
    match xdg_runtime_dir.map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir.join("puppeteer-broker"),
        _ => tmp.join(format!("puppeteer-broker-{uid}")),
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn prepare_socket_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())
}

/// Create the socket dir private to this user, and refuse one that is not
/// (owned by someone else, open to others, or a symlink).
#[cfg(target_os = "linux")]
fn prepare_socket_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| e.to_string())?;
    let meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(format!("broker socket dir {} is not private to this user", dir.display()));
    }
    Ok(())
}

/// Windows pipe name. Pipe names are machine-wide, so the user SID and the
/// logon session keep two users (or one user in two sessions) apart; the DACL
/// set in `pipe` is what actually keeps other users out.
#[cfg(any(windows, test))]
fn pipe_name(user_sid: &str, session_id: u32, label: &str) -> String {
    format!(r"\\.\pipe\puppeteer-broker-{user_sid}-{session_id}-{label}")
}

/// What each accepted connection needs.
#[derive(Clone)]
struct ConnCtx {
    db: Db,
    resolver: Arc<dyn ApproverResolver>,
    app: Option<AppHandle>,
    exec: exec::ExecConfig,
}

impl ConnCtx {
    /// One task per connection; a bad client must not kill the accept loop.
    fn serve<R, W>(&self, read: R, write: W)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let ctx = self.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(read, write, &ctx.db, ctx.resolver, ctx.app, &ctx.exec).await {
                tracing::warn!(target: "puppeteer::broker", "connection error: {e}");
            }
        });
    }
}

/// Bind the app-wide Unix socket (named pipe on Windows), spawn the accept loop,
/// and return a handle. The socket path is `BrokerHandle.path`; pass it to every
/// run's shim via env.
/// Lives for the whole app lifetime (dropped only on app exit), so runs never
/// race a per-run socket that appears/disappears with them.
pub async fn start_broker(db: Db, cfg: BrokerConfig) -> Result<BrokerHandle, String> {
    let ctx = ConnCtx {
        db,
        resolver: cfg.resolver.clone(),
        app: cfg.app.clone(),
        exec: cfg.exec.clone(),
    };
    #[cfg(unix)]
    let (path, task) = listen_unix(&cfg.socket_label, ctx)?;
    #[cfg(windows)]
    let (path, task) = pipe::listen(&cfg.socket_label, ctx)?;
    Ok(BrokerHandle { path, task })
}

#[cfg(unix)]
fn listen_unix(
    label: &str,
    ctx: ConnCtx,
) -> Result<(PathBuf, tokio::task::JoinHandle<()>), String> {
    let path = socket_path(label);
    if let Some(parent) = path.parent() {
        prepare_socket_dir(parent)?;
    }
    // Remove any stale socket (e.g. from a previous app run) to avoid AddrInUse.
    let _ = std::fs::remove_file(&path);

    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;

    // Best-effort: restrict the socket to the owner.
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&path) {
            let mut perm = meta.permissions();
            perm.set_mode(0o600);
            let _ = std::fs::set_permissions(&path, perm);
        }
    }

    let task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _addr)) => {
                    let (read, write) = stream.into_split();
                    ctx.serve(read, write);
                }
                Err(e) => {
                    // Transient accept error; log and continue — never panic.
                    tracing::warn!(target: "puppeteer::broker", "accept error: {e}");
                }
            }
        }
    });
    Ok((path, task))
}

/// Longest request line read. Any same-user process can write to the socket:
/// past this, the line is not buffered further and the connection is dropped.
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Requests read ahead while one is processed. The shim sends one per connection.
const MAX_QUEUED: usize = 16;

/// `BufReader::lines` that stops at [`MAX_LINE_BYTES`]. Cancel-safe like
/// `Lines::next_line`: a partly read line stays in `line` for the next call.
struct BoundedLines<R> {
    reader: BufReader<R>,
    line: Vec<u8>,
}

impl<R: AsyncRead + Unpin> BoundedLines<R> {
    fn new(read: R) -> Self {
        Self { reader: BufReader::new(read), line: Vec::new() }
    }

    async fn next_line(&mut self) -> std::io::Result<Option<String>> {
        let invalid = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
        loop {
            let buf = self.reader.fill_buf().await?;
            if buf.is_empty() {
                if self.line.is_empty() {
                    return Ok(None);
                }
                break;
            }
            let (taken, ended) = match buf.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (buf.len(), false),
            };
            self.line.extend_from_slice(&buf[..taken]);
            self.reader.consume(taken);
            if self.line.len() > MAX_LINE_BYTES {
                return Err(invalid("request line too long"));
            }
            if ended {
                break;
            }
        }
        let mut line = std::mem::take(&mut self.line);
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        }
        String::from_utf8(line).map(Some).map_err(|_| invalid("request line is not UTF-8"))
    }
}

/// Read NDJSON requests from one connection and reply to each. Loops until EOF.
async fn handle_connection<R, W>(
    read_half: R,
    mut write_half: W,
    db: &Db,
    resolver: Arc<dyn ApproverResolver>,
    app: Option<AppHandle>,
    cfg: &exec::ExecConfig,
) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let mut lines = BoundedLines::new(read_half);
    // Lines that arrived while a previous request was still being processed.
    let mut queued: std::collections::VecDeque<String> = std::collections::VecDeque::new();

    loop {
        let line = match queued.pop_front() {
            Some(l) => l,
            None => match lines.next_line().await.map_err(|e| e.to_string())? {
                Some(l) => l,
                None => break,
            },
        };
        if line.trim().is_empty() {
            continue;
        }
        // Keep watching the peer while the request is processed: an `Ask` can
        // wait a long time on the user, and if the shim goes away meanwhile (its
        // Bash call timed out, the command was killed) nobody can use the answer.
        // Dropping the processing future then withdraws its prompt (see
        // `approver::PendingPromptGuard`). `next_line` is cancel-safe.
        let mut granted = None;
        let processing = process_line(&line, db, resolver.as_ref(), app.as_ref(), cfg, &mut granted);
        let resp = { tokio::pin!(processing); loop {
            tokio::select! {
                resp = &mut processing => break Some(resp),
                next = lines.next_line() => match next {
                    Ok(Some(_)) if queued.len() >= MAX_QUEUED => return Err("too many queued requests".into()),
                    Ok(Some(l)) => queued.push_back(l),
                    // EOF or read error: the requester is gone.
                    _ => break None,
                },
            }
        } };
        let Some(resp) = resp else {
            return Ok(());
        };
        let mut out = serde_json::to_string(&resp).map_err(|e| e.to_string())?;
        out.push('\n');
        write_half
            .write_all(out.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        write_half.flush().await.map_err(|e| e.to_string())?;
        if let Some(g) = granted {
            return exec::serve(g, lines, !queued.is_empty(), write_half, cfg, resolver.as_ref()).await;
        }
    }
    Ok(())
}

/// Process a single request line into a response, auditing along the way.
/// Never returns a token in any log or error path.
async fn process_line(
    line: &str,
    db: &Db,
    resolver: &dyn ApproverResolver,
    app: Option<&AppHandle>,
    cfg: &exec::ExecConfig,
    granted: &mut Option<exec::Granted>,
) -> BrokerResponse {
    // 1. Parse — malformed → deny (fail-closed).
    let mut req: BrokerRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(_) => {
            audit::audit_request("?", "?", &[], "deny", Some("malformed request"));
            return BrokerResponse::deny("malformed request");
        }
    };

    // Only a live run, with its own secret, for the project it was started in.
    if let Err(denied) = run_secret::admit(&req, resolver) {
        return denied;
    }

    // MCP servers and Google are not command invocations; they have their own
    // fail-closed path.
    if mcp_creds::handles(&req.tool) {
        return mcp_creds::process(req, db, resolver, granted).await;
    }
    if github_inbox::handles(&req.tool) {
        return github_inbox::process(req, db, app).await;
    }
    if let Err(reason) = exec::prepare(&mut req, cfg).await {
        audit::audit_request(req.run_id.as_deref().unwrap_or("?"), &req.tool, &req.argv, "deny", Some(&reason));
        return BrokerResponse::deny(reason);
    }

    // Audit under the run that issued the request (falls back to "?").
    let run_id = req.run_id.as_deref().unwrap_or("?");

    // A switched-off cloud is denied before any account lookup or prompt.
    let (aws_on, azure_on) = if is_cloud_tool(&req.tool) {
        cloud_switches(db).await
    } else {
        (false, false)
    };
    if let Some(reason) = cloud_feature_off(&req.tool, aws_on, azure_on) {
        audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(&reason));
        return BrokerResponse::deny(reason);
    }

    // 2. Pure policy.
    let decision = policy::evaluate_policy(&req.tool, &req.argv);
    let decision = match req.tool.as_str() {
        "az" => az_subscription_guard(db, &req, decision).await,
        // The app scans the dir it runs terraform in; a client claim is ignored.
        "terraform" => exec::tf_scan::escalate(decision, &req, cfg).await,
        "glab" => {
            let cwd = std::path::Path::new(req.exec.cwd.as_deref().unwrap_or_default());
            exec::cli_config::escalate_glab(decision, cwd, cfg).await
        }
        _ => decision,
    };
    let decision = exec::check_paths(decision, &req, cfg);
    let decision = policy::ai_trace::deny_ai_traces(decision, &req.tool, &req.ai_trace_hits);

    // gh / glab / git: settle which account the call uses before asking the
    // user — an unknown PUPPETEER_GIT_ACCOUNT is denied up front, and an approval
    // prompt names the account (it matters when several are enabled).
    let sel = token::AccountSelect {
        run_id: req.run_id.as_deref(),
        account: req.account.as_deref(),
        url_username: None,
    };
    let decision = if is_git_tool(&req.tool) && !matches!(decision, PolicyDecision::Deny { .. }) {
        match token::pick_git_account(db, &req.project_id, &req.tool, req.host.as_deref(), sel).await {
            Err(e) if git_pick::selection_code(&e).is_some() => {
                // Lists enabled account labels/usernames only — no secret.
                audit::audit_request(run_id, &req.tool, &req.argv, "deny", git_pick::selection_code(&e));
                return BrokerResponse::deny(e);
            }
            Ok(Some(acct)) => match decision {
                PolicyDecision::Ask { reason } => PolicyDecision::Ask {
                    reason: format!("{reason} (as {} account {})", provider_name(acct.provider), acct.display()),
                },
                d => d,
            },
            // No account / DB error: the resolve step below denies.
            _ => decision,
        }
    } else {
        decision
    };

    // aws / az / terraform: likewise settle the cloud account(s) up front.
    let (aws_sel, azure_sel) = match cloud_selectors(db, &req).await {
        Ok(v) => v,
        Err(e) => {
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(token::UNKNOWN_CLOUD_ACCOUNT));
            return BrokerResponse::deny(e);
        }
    };
    let decision = if is_cloud_tool(&req.tool) && !matches!(decision, PolicyDecision::Deny { .. }) {
        match cloud_ask_suffix(db, &req, aws_sel.as_deref(), azure_sel.as_deref(), aws_on, azure_on).await {
            Err(e) if git_pick::selection_code(&e).is_some() => {
                // Lists enabled account labels/ids only — no secret.
                audit::audit_request(run_id, &req.tool, &req.argv, "deny", git_pick::selection_code(&e));
                return BrokerResponse::deny(e);
            }
            Ok(Some(suffix)) => match decision {
                PolicyDecision::Ask { reason } => PolicyDecision::Ask {
                    reason: format!("{reason} ({suffix})"),
                },
                d => d,
            },
            // No account / DB error: the resolve step below denies.
            _ => decision,
        }
    } else {
        decision
    };

    // 3. Resolve decision → whether we proceed to token resolution.
    let (proceed, base_resp): (bool, Option<BrokerResponse>) = match &decision {
        PolicyDecision::Deny { reason } => {
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
            (false, Some(BrokerResponse::deny(reason.clone())))
        }
        PolicyDecision::Ask { reason } => {
            // Route the Ask to the issuing run's approver. No live run (ended, or
            // no run_id) → fail-closed deny. Only a run the user started in Bypass
            // permissions has its asks approved without a prompt.
            let approved = match resolver.resolve(req.run_id.as_deref()).await {
                Some(approver) => approver.approve(&req, reason).await,
                None => false,
            };
            if approved {
                // Approved Ask → proceed like Allow.
                (true, None)
            } else {
                // Rejected / no live run → fail-closed deny.
                audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
                (false, Some(BrokerResponse::deny(reason.clone())))
            }
        }
        PolicyDecision::Allow => (true, None),
    };

    if !proceed {
        // base_resp is always Some here.
        return base_resp.unwrap_or_else(|| BrokerResponse::deny("denied"));
    }

    if req.tool == "aws" {
        return match token::resolve_aws_credentials_for_project(db, &req.project_id, aws_sel.as_deref()).await {
            Ok(Some(resolved)) => {
                audit::audit_request(run_id, &req.tool, &req.argv, "allow", None);
                exec::grant(granted, req, exec::Creds::aws(resolved))
            }
            Ok(None) => {
                let reason = "no AWS account linked for this project or credential unavailable";
                audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
                BrokerResponse::deny(reason)
            }
            Err(e) => aws_resolve_error_deny(app, &req, run_id, &e),
        };
    }

    if req.tool == "az" {
        return match token::resolve_azure_for_project(db, &req.project_id, azure_sel.as_deref()).await {
            Ok(Some(resolved)) => {
                audit::audit_request(run_id, &req.tool, &req.argv, "allow", None);
                exec::grant(granted, req, exec::Creds::azure(resolved))
            }
            Ok(None) => {
                let reason = "no Azure account linked for this project — link one in Puppeteer project settings";
                audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
                BrokerResponse::deny(reason)
            }
            Err(e) => azure_resolve_error_deny(app, &req, run_id, &e),
        };
    }

    // terraform rides on the project's linked cloud accounts: AWS (provider / S3
    // backend via env creds) and/or Azure (azurerm via Azure CLI auth). Allowed
    // when at least one is linked; every linked account must resolve. A cloud
    // whose switch is off is treated as not linked.
    if req.tool == "terraform" {
        let aws = if aws_on {
            match token::resolve_aws_credentials_for_project(db, &req.project_id, aws_sel.as_deref()).await {
                Ok(v) => v,
                Err(e) => return aws_resolve_error_deny(app, &req, run_id, &e),
            }
        } else {
            None
        };
        let azure = if azure_on {
            match token::resolve_azure_for_project(db, &req.project_id, azure_sel.as_deref()).await {
                Ok(v) => v,
                Err(e) => return azure_resolve_error_deny(app, &req, run_id, &e),
            }
        } else {
            None
        };
        if aws.is_none() && azure.is_none() {
            let reason = "no AWS or Azure account linked for this project or credential unavailable";
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
            return BrokerResponse::deny(reason);
        }
        audit::audit_request(run_id, &req.tool, &req.argv, "allow", None);
        return exec::grant(granted, req, exec::Creds::Cloud { aws, azure });
    }

    // 4. Token resolution (fail-closed). The command may name one of the
    // project's enabled accounts; otherwise the default (or the run's pin) is used.
    let resolved =
        token::resolve_token_for_project(db, &req.project_id, &req.tool, req.host.as_deref(), sel)
            .await;
    match resolved {
        Ok(Some(resolved)) => {
            audit::audit_request(run_id, &req.tool, &req.argv, "allow", None);
            exec::grant(granted, req, exec::Creds::Token(resolved))
        }
        Ok(None) => {
            // Allow policy but no token → fail-closed deny.
            let reason = "no account linked for this project/host";
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
            BrokerResponse::deny(reason)
        }
        Err(e) if e.starts_with(token::GIT_TOKEN_UNAVAILABLE) => {
            // Linked account, unreadable PAT: `e` holds a fixed kind only (token.rs).
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(&e));
            BrokerResponse::deny(e)
        }
        Err(e) if git_pick::selection_code(&e).is_some() => {
            // Lists enabled account labels/usernames only — no secret.
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", git_pick::selection_code(&e));
            BrokerResponse::deny(e)
        }
        Err(_) => {
            // Never surface the underlying error (may reference secrets).
            let reason = "token resolve error";
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
            BrokerResponse::deny(reason)
        }
    }
}

/// `az --subscription X` aimed at a subscription other than the linked
/// account's default (compared case-insensitively against its id and name)
/// upgrades an Allow to an Ask naming the target. The policy engine is pure, so
/// this check lives here where the linked account is known. No linked account →
/// unchanged (the resolve step denies anyway).
async fn az_subscription_guard(
    db: &Db,
    req: &BrokerRequest,
    decision: PolicyDecision,
) -> PolicyDecision {
    if matches!(decision, PolicyDecision::Deny { .. }) {
        return decision;
    }
    let Some(target) = policy::az_subscription_arg(&req.argv) else {
        return decision;
    };
    let Ok(Some(meta)) =
        token::pick_azure_account(db, &req.project_id, req.azure_account.as_deref()).await
    else {
        return decision;
    };
    let target_trim = target.trim();
    let is_default = [&meta.subscription_id, &meta.subscription_name]
        .into_iter()
        .flatten()
        .any(|v| v.trim().eq_ignore_ascii_case(target_trim));
    if is_default {
        return decision;
    }
    let reason = format!(
        "az targets subscription \"{target_trim}\", not the default subscription of Azure account \"{}\" — needs confirmation",
        meta.account_label
    );
    match decision {
        PolicyDecision::Ask { reason: r } => PolicyDecision::Ask {
            reason: format!("{r}; {reason}"),
        },
        _ => PolicyDecision::Ask { reason },
    }
}

/// Deny for a failed AWS credential resolve. An expired SSO session gets an
/// actionable, machine-detectable reason plus a user notification.
fn aws_resolve_error_deny(
    app: Option<&AppHandle>,
    req: &BrokerRequest,
    run_id: &str,
    err: &str,
) -> BrokerResponse {
    if let Some(code) = git_pick::selection_code(err) {
        // Lists enabled account labels/ids only — no secret.
        audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(code));
        return BrokerResponse::deny(err);
    }
    if err == token::AWS_SSO_LOGIN_REQUIRED {
        // Actionable, machine-detectable reason: the linked SSO session
        // expired. The `aws_sso_login_required` prefix lets the UI offer
        // an in-app `aws sso login`; the text guides a human in the run.
        let reason = format!(
            "{}: AWS SSO session expired — run `aws sso login` for the linked profile (Puppeteer can do this from AWS settings)",
            token::AWS_SSO_LOGIN_REQUIRED
        );
        audit::audit_request(
            run_id,
            &req.tool,
            &req.argv,
            "deny",
            Some(token::AWS_SSO_LOGIN_REQUIRED),
        );
        // Alert the user mid-run so they can re-login from AWS settings
        // without hunting through the run output for the cause.
        notify_sso_login_required(app, &req.project_id);
        return BrokerResponse::deny(reason);
    }
    let reason = "AWS credential resolve error";
    audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
    BrokerResponse::deny(reason)
}

/// Deny for a failed Azure account resolve. A dir without a signed-in session
/// gets an actionable, machine-detectable reason plus a user notification.
fn azure_resolve_error_deny(
    app: Option<&AppHandle>,
    req: &BrokerRequest,
    run_id: &str,
    err: &str,
) -> BrokerResponse {
    if let Some(code) = git_pick::selection_code(err) {
        // Lists enabled account labels/ids only — no secret.
        audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(code));
        return BrokerResponse::deny(err);
    }
    if err == token::AZURE_LOGIN_REQUIRED {
        let reason = format!(
            "{}: the linked Azure account is not signed in — sign in again from Puppeteer → Settings → Azure",
            token::AZURE_LOGIN_REQUIRED
        );
        audit::audit_request(
            run_id,
            &req.tool,
            &req.argv,
            "deny",
            Some(token::AZURE_LOGIN_REQUIRED),
        );
        notify_login_required(
            app,
            &format!("azure:{}", req.project_id),
            "Azure sign-in required",
            "A run's Azure command was blocked. Open Puppeteer → Settings → Azure to sign in again.",
        );
        return BrokerResponse::deny(reason);
    }
    let reason = "Azure account resolve error";
    audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
    BrokerResponse::deny(reason)
}

/// Debounced OS notification prompting the user to refresh an expired AWS SSO
/// session. Fires at most once per project per debounce window so a burst of
/// failing `aws` calls in a run does not spam the user. No-op without an
/// `AppHandle` (unit tests). Carries no secret — only a generic hint.
fn notify_sso_login_required(app: Option<&AppHandle>, project_id: &str) {
    notify_login_required(
        app,
        project_id,
        "AWS SSO session expired",
        "A run's aws command was blocked. Open Puppeteer → Settings → AWS to sign in again.",
    );
}

/// Debounced (per `key`) OS notification for a cloud session that needs a new
/// sign-in. No-op without an `AppHandle` (unit tests).
fn notify_login_required(app: Option<&AppHandle>, key: &str, title: &str, body: &str) {
    let Some(app) = app else {
        return;
    };
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    const DEBOUNCE: Duration = Duration::from_secs(60);
    static LAST: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let map = LAST.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let mut guard = match map.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let now = Instant::now();
        if let Some(prev) = guard.get(key) {
            if now.duration_since(*prev) < DEBOUNCE {
                return;
            }
        }
        guard.insert(key.to_string(), now);
    }
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Tools whose credentials are AWS / Azure accounts.
fn is_cloud_tool(tool: &str) -> bool {
    matches!(tool, "aws" | "az" | "terraform")
}

const AWS_FEATURE: &str = "infra_access.aws";
const AZURE_FEATURE: &str = "infra_access.azure";

/// Whether `infra_access.aws` / `infra_access.azure` are on. A failed read
/// counts as off, as in `features::is_on`.
async fn cloud_switches(db: &Db) -> (bool, bool) {
    match crate::features::commands::load(db).await {
        Ok(tree) => (
            crate::features::effective(&tree, AWS_FEATURE),
            crate::features::effective(&tree, AZURE_FEATURE),
        ),
        Err(e) => {
            tracing::warn!(event = "features_load_failed", error = %e);
            (false, false)
        }
    }
}

/// Deny reason for a cloud call whose switch is off. `terraform` needs only one
/// of the two: it then gets just that cloud's account.
fn cloud_feature_off(tool: &str, aws_on: bool, azure_on: bool) -> Option<String> {
    match tool {
        "aws" if !aws_on => Some(format!("feature_disabled: {AWS_FEATURE}")),
        "az" if !azure_on => Some(format!("feature_disabled: {AZURE_FEATURE}")),
        "terraform" if !aws_on && !azure_on => {
            Some(format!("feature_disabled: {AWS_FEATURE}, {AZURE_FEATURE}"))
        }
        _ => None,
    }
}

/// The AWS / Azure account selectors of a cloud call. `aws --profile <p>`
/// selects the enabled account it names; a profile naming none is ignored with
/// a single enabled account (the old behavior) and denied with several, so a
/// call never silently runs as the wrong account. `Err` = deny reason.
async fn cloud_selectors(
    db: &Db,
    req: &BrokerRequest,
) -> Result<(Option<String>, Option<String>), String> {
    let trimmed = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut aws = match req.tool.as_str() {
        "aws" | "terraform" => trimmed(&req.aws_account),
        _ => None,
    };
    let azure = match req.tool.as_str() {
        "az" | "terraform" => trimmed(&req.azure_account),
        _ => None,
    };
    if req.tool == "aws" && aws.is_none() {
        if let Some(profile) = trimmed(&req.aws_profile) {
            match token::pick_aws_account(db, &req.project_id, Some(&profile)).await {
                Ok(_) => aws = Some(profile),
                Err(e) if e.starts_with(token::UNKNOWN_CLOUD_ACCOUNT) => {
                    let several = token::aws_accounts_for(db, &req.project_id)
                        .await
                        .map(|a| a.len() > 1)
                        .unwrap_or(true);
                    if several {
                        return Err(e);
                    }
                }
                // DB error: the resolve step below fails closed.
                Err(_) => {}
            }
        }
    }
    Ok((aws, azure))
}

/// `as AWS account "x"` (and/or Azure) for an approval prompt naming the
/// account(s) the call uses. `Ok(None)` when no account applies.
async fn cloud_ask_suffix(
    db: &Db,
    req: &BrokerRequest,
    aws_sel: Option<&str>,
    azure_sel: Option<&str>,
    aws_on: bool,
    azure_on: bool,
) -> Result<Option<String>, String> {
    let mut parts = Vec::new();
    if aws_on && matches!(req.tool.as_str(), "aws" | "terraform") {
        if let Some(a) = token::pick_aws_account(db, &req.project_id, aws_sel).await? {
            parts.push(format!("as AWS account {}", token::aws_display(&a)));
        }
    }
    if azure_on && matches!(req.tool.as_str(), "az" | "terraform") {
        if let Some(a) = token::pick_azure_account(db, &req.project_id, azure_sel).await? {
            parts.push(format!("as Azure account {}", token::azure_display(&a)));
        }
    }
    Ok(if parts.is_empty() { None } else { Some(parts.join(", ")) })
}

/// Tools whose credentials are GitHub / GitLab accounts.
fn is_git_tool(tool: &str) -> bool {
    matches!(tool, "gh" | "github" | "glab" | "gitlab" | "git")
}

fn provider_name(provider: &str) -> &'static str {
    if provider == "github" {
        "GitHub"
    } else {
        "GitLab"
    }
}

#[cfg(test)]
mod tests;
