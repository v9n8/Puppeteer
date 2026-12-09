//! `op:"exec"`: the app runs gh / glab / aws / az / terraform itself, with the
//! credential only in that child's env, and relays its stdio to the shim. No
//! reply ever carries the secret (AU-06 ADR).
//!
//! Wire: the request line, the decision line (`allow` / `deny`, non-secret),
//! then binary frames both ways (`frame`) on the same socket or named pipe.
//! The client sends nothing before the decision. The child runs in its own
//! process group (Unix) or Job Object (Windows), and its whole tree is killed
//! when the requester disconnects or the run ends (`children`).

pub(crate) mod aws_home;
mod aws_profile;
pub mod children;
pub mod cli_config;
mod env;
pub mod frame;
mod out_args;
pub mod out_paths;
mod plan;
mod redact;
mod resolve;
pub mod tf_packages;
pub mod tf_scan;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::mpsc;

use super::token::{ResolvedAwsCredentials, ResolvedAzureAccount, ResolvedToken};
use super::{ApproverResolver, BoundedLines, BrokerRequest, BrokerResponse};
use crate::procs::HideConsole;
pub use out_paths::check_paths;

/// Tools that run only through `op:"exec"`.
const EXEC_TOOLS: [&str; 5] = ["gh", "glab", "aws", "az", "terraform"];
pub const NOT_EXEC: &str = "run gh/glab/aws/az/terraform through the Puppeteer shim";
/// A raw `git` request (the pre-AU-08 credential helper): git gets no token
/// from the broker, it goes through the loopback proxy (`proxy`).
pub const GIT_VIA_PROXY: &str = "git authenticates through the Puppeteer proxy";
/// How long the child's pipes may stay open after it exited (a background
/// grandchild holding them) before the tree is killed.
const DRAIN_GRACE: Duration = Duration::from_secs(2);
const READ_CHUNK: usize = 32 * 1024;
/// How often an idle relay writes an empty stdout frame, so a requester that
/// is gone shows up as a write error even when the client reader is stalled
/// (a child that never reads stdin) and the child prints nothing.
const HEARTBEAT: Duration = Duration::from_secs(1);

/// Request fields only `op:"exec"` uses. `env` is the caller's env, filtered
/// app-side (`env`), so its values are never printed.
#[derive(Default, Deserialize)]
pub struct ExecFields {
    #[serde(default)]
    pub op: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// terraform: the provider packages seen at decision time (`tf_packages`).
    /// App-side only, never read from the request.
    #[serde(skip)]
    pub tf_pending: tf_packages::Pending,
}

impl std::fmt::Debug for ExecFields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut keys: Vec<&String> = self.env.keys().collect();
        keys.sort();
        f.debug_struct("ExecFields").field("op", &self.op).field("cwd", &self.cwd).field("env_keys", &keys).finish()
    }
}

impl ExecFields {
    pub fn is_exec(&self) -> bool {
        self.op.as_deref() == Some("exec")
    }
}

/// Where the app looks for the real tools. `search_path: None` = the app's
/// trusted PATH (`augmented_path()`), read per call; tests pass their own.
/// `node_bin: None` = the app's node (`resolve_node_bin`), for the terraform scan.
/// `runs`: the live runs, for the folders a run may write output files to
/// (`out_paths`); `None` = no run has any. `tf_store`: the app DB holding the
/// trusted terraform provider packages; `None` = none is trusted.
#[derive(Default, Clone)]
pub struct ExecConfig {
    pub search_path: Option<String>,
    pub shim_dir: Option<PathBuf>,
    pub node_bin: Option<String>,
    pub runs: Option<crate::runs::BrokerRuns>,
    pub tf_store: Option<crate::db::Db>,
}

impl ExecConfig {
    /// Search dirs (also the child's `PATH`), without the shim dir.
    fn dirs(&self) -> Vec<String> {
        let path = self.search_path.clone().unwrap_or_else(|| {
            crate::runs::sidecar::augmented_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
        });
        resolve::child_search_dirs(&path, self.shim_dir.as_deref())
    }

    /// The run's own folders, app-side (never from the request); empty for an
    /// unknown run.
    fn run_roots(&self, run_id: Option<&str>) -> Vec<PathBuf> {
        let (Some(runs), Some(id)) = (&self.runs, run_id) else { return Vec::new() };
        runs.lock().ok().and_then(|m| m.get(id).map(|c| c.roots.clone())).unwrap_or_default()
    }
}

/// Resolved credentials for one call. Internal: never serialized or logged.
pub enum Creds {
    Token(ResolvedToken),
    Cloud { aws: Option<ResolvedAwsCredentials>, azure: Option<ResolvedAzureAccount> },
    /// A user stdio MCP server: its saved command and its secret env.
    Mcp(McpCommand),
}

/// What the app runs for a stdio MCP server (`mcp_creds`): the command from
/// the server's saved config, never from the request. Holds secret env values.
pub struct McpCommand {
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

impl Creds {
    pub fn aws(a: ResolvedAwsCredentials) -> Self {
        Creds::Cloud { aws: Some(a), azure: None }
    }
    pub fn azure(a: ResolvedAzureAccount) -> Self {
        Creds::Cloud { aws: None, azure: Some(a) }
    }
}

/// An allowed exec request with its credentials, handed from the decision to
/// [`serve`].
pub struct Granted {
    req: BrokerRequest,
    creds: Creds,
    cli_config: Option<cli_config::CliConfigDir>,
    aws_home: Option<aws_home::AwsHome>,
}

/// Before policy: refuse what never runs, check the cwd, and pick glab's host
/// app-side (whatever the request's `host` said). `Err` = deny reason.
pub async fn prepare(req: &mut BrokerRequest, cfg: &ExecConfig) -> Result<(), String> {
    if !req.exec.is_exec() {
        return Err(if req.tool == "git" { GIT_VIA_PROXY } else { NOT_EXEC }.into());
    }
    if !EXEC_TOOLS.contains(&req.tool.as_str()) {
        return Err(format!("{} does not run through the Puppeteer broker", req.tool));
    }
    aws_profile::refuse(&req.tool, &req.argv)?;
    let cwd = match req.exec.cwd.as_deref().map(PathBuf::from) {
        Some(p) if p.is_absolute() && p.is_dir() => p,
        _ => return Err("cwd is not a directory".into()),
    };
    req.host = None;
    if req.tool == "glab" {
        let app_env = app_env();
        let dirs = cfg.dirs();
        let origin = plan::origin_url(&cwd, &dirs, &app_env).await;
        req.host = plan::glab_target_host(&req.argv, &req.exec.env, || origin);
    }
    Ok(())
}

/// Record an allowed exec request and build its decision line; a request
/// whose credentials cannot run the tool is denied instead.
pub fn grant(out: &mut Option<Granted>, req: BrokerRequest, creds: Creds) -> BrokerResponse {
    if !plan::usable(&req.tool, &creds) {
        return BrokerResponse::deny(format!("{} — credential unavailable", req.tool));
    }
    let cli_config = match cli_config::for_grant(&req.tool, &creds) {
        Ok(c) => c,
        Err(e) => return BrokerResponse::deny(e),
    };
    let aws_home = match aws_home::for_grant(&req.tool, &creds) {
        Ok(h) => h,
        Err(e) => return BrokerResponse::deny(e),
    };
    let mut resp = BrokerResponse { decision: "allow".into(), ..Default::default() };
    if let Creds::Cloud { aws, azure } = &creds {
        resp.aws_account_label = aws.as_ref().map(|a| a.account_label.clone());
        resp.azure = azure.is_some();
    }
    *out = Some(Granted { req, creds, cli_config, aws_home });
    resp
}

/// The app's own env (UTF-8 entries).
fn app_env() -> Vec<(String, String)> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

fn pathext(app_env: &[(String, String)]) -> Option<&str> {
    app_env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT")).map(|(_, v)| v.as_str())
}

fn join_dirs(dirs: &[String]) -> String {
    dirs.join(if cfg!(windows) { ";" } else { ":" })
}

/// One line in the broker audit log for how an exec ended. Takes no argv and
/// no secret: the request itself was audited when it was decided.
pub fn exec_audit_line(run_id: &str, tool: &str, outcome: &str) -> String {
    format!("broker-exec run={run_id} tool={tool} outcome={outcome}")
}

fn audit_exec(run_id: &str, tool: &str, outcome: &str) {
    tracing::info!(target: "puppeteer::broker::audit", "{}", exec_audit_line(run_id, tool, outcome));
}

async fn write_frames<W: AsyncWrite + Unpin>(w: &mut W, kind: u8, data: &[u8]) -> std::io::Result<()> {
    for chunk in frame::chunks(data) {
        w.write_all(&frame::encode(kind, chunk)).await?;
    }
    w.flush().await
}

/// Forgets the child in `children` however `serve` ends.
struct Registered<'a> {
    run_id: &'a str,
    pid: u32,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        children::remove(self.run_id, self.pid);
    }
}

enum ClientEvent {
    Signal(Vec<u8>),
    Gone,
    Bad,
}

/// Spawn the granted child and relay until it exits, the requester leaves,
/// or the client breaks the protocol. `read_ahead`: lines the client sent
/// after its request (a protocol error).
pub(super) async fn serve<R, W>(
    granted: Granted,
    lines: BoundedLines<R>,
    read_ahead: bool,
    mut writer: W,
    cfg: &ExecConfig,
    resolver: &dyn ApproverResolver,
) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let Granted { req, creds, cli_config, aws_home } = granted;
    let run_id = req.run_id.clone().unwrap_or_default();
    let tool = req.tool.clone();
    if read_ahead {
        audit_exec(&run_id, &tool, "protocol_error");
        return Err("frames before the decision".into());
    }
    let app_env = app_env();
    let dirs = cfg.dirs();
    let cwd = req.exec.cwd.clone().unwrap_or_default();
    let (bin, argv) = match &creds {
        Creds::Mcp(m) => (resolve::command_binary(&m.command, Path::new(&cwd), &dirs, pathext(&app_env)), m.args.clone()),
        _ => (resolve::real_binary(&tool, &dirs, pathext(&app_env)), req.argv.clone()),
    };
    let bin = match bin {
        Ok(bin) => bin,
        Err(e) => {
            let kind = if e == resolve::ResolveError::BatchRefused { "batch_refused" } else { "not_found" };
            audit_exec(&run_id, &tool, kind);
            return write_frames(&mut writer, frame::SPAWN_FAILED, kind.as_bytes()).await.map_err(|e| e.to_string());
        }
    };
    let boxes = plan::Sandboxes::current();
    let mut injected = plan::injected(&tool, &req.project_id, &creds, &app_env, &boxes);
    // Removed when `serve` returns, after the child exited.
    if let Some(dir) = &cli_config {
        injected.vars.extend(dir.env());
    }
    if let Some(home) = &aws_home {
        injected.vars.extend(home.env().iter().cloned());
    }
    // An MCP server's stdout is its JSON-RPC stream: relayed unchanged (a
    // saved env value may well appear in a reply). Its stderr is redacted.
    let stdout_secrets: &[String] = if matches!(creds, Creds::Mcp(_)) { &[] } else { &injected.secrets };
    drop(creds);
    let env = env::build(&env::EnvInput {
        tool: &tool,
        windows: cfg!(windows),
        app_env: &app_env,
        request_env: &req.exec.env,
        path: &join_dirs(&dirs),
        defaults: &injected.defaults,
        injected: &injected.vars,
    });
    tf_packages::record_approved(&req, cfg.tf_store.as_ref()).await;
    let mut child = match spawn(&bin, &argv, Path::new(&cwd), env) {
        Ok(child) => child,
        Err(_) => {
            audit_exec(&run_id, &tool, "exec_failed");
            return write_frames(&mut writer, frame::SPAWN_FAILED, b"exec_failed").await.map_err(|e| e.to_string());
        }
    };
    let Some(pid) = child.id() else {
        audit_exec(&run_id, &tool, "exec_failed");
        return write_frames(&mut writer, frame::SPAWN_FAILED, b"exec_failed").await.map_err(|e| e.to_string());
    };
    crate::runs::process_tree::adopt(Some(pid));
    children::add(&run_id, pid);
    let _registered = Registered { run_id: &run_id, pid };
    // The run may have ended between the decision and the spawn; its
    // `kill_all` then ran before this child was registered.
    if resolver.run_project(&run_id).is_none() {
        children::kill_tree(pid);
        audit_exec(&run_id, &tool, "run_ended");
        return Ok(());
    }

    let BoundedLines { reader, line } = lines;
    let (events_tx, mut events) = mpsc::channel(8);
    let reader_task = AbortOnDrop(tokio::spawn(read_client(reader, line, child.stdin.take(), events_tx)));
    let mut stdout = child.stdout.take().ok_or("no stdout pipe")?;
    let mut stderr = child.stderr.take().ok_or("no stderr pipe")?;
    let mut out_redact = redact::Redactor::new(stdout_secrets);
    let mut err_redact = redact::Redactor::new(&injected.secrets);
    let (mut obuf, mut ebuf) = (vec![0u8; READ_CHUNK], vec![0u8; READ_CHUNK]);
    let (mut out_open, mut err_open) = (true, true);
    let mut status = None;
    let grace = tokio::time::sleep(Duration::MAX);
    tokio::pin!(grace);
    let mut grace_armed = false;
    let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let gone = |outcome: &str| {
        children::kill_tree(pid);
        audit_exec(&run_id, &tool, outcome);
    };
    while out_open || err_open || status.is_none() {
        let sent = tokio::select! {
            n = stdout.read(&mut obuf), if out_open => match n {
                Ok(n) if n > 0 => write_frames(&mut writer, frame::STDOUT, &out_redact.push(&obuf[..n])).await,
                _ => {
                    out_open = false;
                    write_frames(&mut writer, frame::STDOUT, &out_redact.finish()).await
                }
            },
            n = stderr.read(&mut ebuf), if err_open => match n {
                Ok(n) if n > 0 => write_frames(&mut writer, frame::STDERR, &err_redact.push(&ebuf[..n])).await,
                _ => {
                    err_open = false;
                    write_frames(&mut writer, frame::STDERR, &err_redact.finish()).await
                }
            },
            st = child.wait(), if status.is_none() => {
                match st {
                    Ok(st) => status = Some(st),
                    Err(_) => {
                        gone("wait_failed");
                        return Err("wait failed".into());
                    }
                }
                grace.as_mut().reset(tokio::time::Instant::now() + DRAIN_GRACE);
                grace_armed = true;
                Ok(())
            },
            _ = &mut grace, if grace_armed && (out_open || err_open) => {
                // Something the child left behind holds its pipes open.
                children::kill_tree(pid);
                let (o, e) = (out_redact.finish(), err_redact.finish());
                out_open = false;
                err_open = false;
                match write_frames(&mut writer, frame::STDOUT, &o).await {
                    Ok(()) => write_frames(&mut writer, frame::STDERR, &e).await,
                    err => err,
                }
            },
            _ = heartbeat.tick() => match writer.write_all(&frame::encode(frame::STDOUT, b"")).await {
                Ok(()) => writer.flush().await,
                err => err,
            },
            ev = events.recv() => match ev {
                Some(ClientEvent::Signal(sig)) => {
                    signal_tree(pid, &sig);
                    Ok(())
                }
                Some(ClientEvent::Bad) => {
                    gone("protocol_error");
                    return Err("bad relay frame".into());
                }
                Some(ClientEvent::Gone) | None => {
                    gone("requester_gone");
                    return Ok(());
                }
            },
        };
        if sent.is_err() {
            gone("requester_gone");
            return Ok(());
        }
    }
    drop(reader_task);
    let status = status.ok_or("no exit status")?;
    let (code, signal) = exit_parts(&status);
    // Before the exit frame, so the client's next command sees the record.
    tf_packages::record_after_init(&req, cfg.tf_store.as_ref(), code, tf_scan::TIMEOUT).await;
    audit_exec(&run_id, &tool, &signal.as_deref().map_or_else(|| format!("exit={}", code.unwrap_or(-1)), |s| format!("signal={s}")));
    let exit = serde_json::json!({ "code": code, "signal": signal }).to_string();
    write_frames(&mut writer, frame::EXIT, exit.as_bytes()).await.map_err(|e| e.to_string())?;
    let _ = writer.shutdown().await;
    Ok(())
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn spawn(bin: &Path, argv: &[String], cwd: &Path, env: Vec<(String, String)>) -> std::io::Result<tokio::process::Child> {
    let mut cmd = Command::new(bin);
    cmd.args(argv).current_dir(cwd).env_clear().envs(env);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    crate::runs::sidecar::detach_process_group(&mut cmd);
    cmd.hide_console();
    cmd.spawn()
}

/// Read client frames: stdin goes to the child through a bounded writer
/// task, signals and the end of the client go to the relay loop. When the
/// child does not read stdin and that queue is full, this task waits (the
/// client is back-pressured through the socket) and cannot see the client
/// leave; the relay loop's heartbeat write catches that case instead.
async fn read_client<R: AsyncRead + Unpin>(
    mut reader: BufReader<R>,
    mut buf: Vec<u8>,
    stdin: Option<ChildStdin>,
    events: mpsc::Sender<ClientEvent>,
) {
    let (stdin_tx, stdin_rx) = mpsc::channel::<Vec<u8>>(64);
    let mut stdin_tx = Some(stdin_tx);
    if let Some(stdin) = stdin {
        tokio::spawn(write_stdin(stdin, stdin_rx));
    }
    let mut chunk = vec![0u8; READ_CHUNK];
    loop {
        loop {
            match frame::decode_client(&mut buf) {
                Ok(Some(f)) => match f.kind {
                    frame::STDIN => {
                        if let Some(tx) = &stdin_tx {
                            if tx.send(f.payload).await.is_err() {
                                stdin_tx = None; // the child closed its stdin
                            }
                        }
                    }
                    frame::STDIN_EOF => stdin_tx = None,
                    _ => {
                        let _ = events.send(ClientEvent::Signal(f.payload)).await;
                    }
                },
                Ok(None) => break,
                Err(_) => {
                    let _ = events.send(ClientEvent::Bad).await;
                    return;
                }
            }
        }
        match reader.read(&mut chunk).await {
            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => {
                let _ = events.send(ClientEvent::Gone).await;
                return;
            }
        }
    }
}

async fn write_stdin(mut stdin: ChildStdin, mut rx: mpsc::Receiver<Vec<u8>>) {
    while let Some(data) = rx.recv().await {
        if stdin.write_all(&data).await.is_err() {
            return;
        }
    }
    let _ = stdin.shutdown().await;
}

/// Deliver a client signal to the child's tree. Windows has no console
/// signal to send: the tree is killed.
fn signal_tree(pid: u32, sig: &[u8]) {
    #[cfg(unix)]
    {
        let signo = match sig {
            b"INT" => libc::SIGINT,
            b"TERM" => libc::SIGTERM,
            b"HUP" => libc::SIGHUP,
            _ => return,
        };
        // SAFETY: killpg has no memory preconditions; a gone group just fails.
        unsafe {
            libc::killpg(pid as libc::pid_t, signo);
        }
    }
    #[cfg(not(unix))]
    {
        if matches!(sig, b"INT" | b"TERM" | b"HUP") {
            children::kill_tree(pid);
        }
    }
}

fn exit_parts(status: &std::process::ExitStatus) -> (Option<i32>, Option<String>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let signal = status.signal().map(|s| match s {
            libc::SIGINT => "SIGINT".to_string(),
            libc::SIGTERM => "SIGTERM".to_string(),
            libc::SIGHUP => "SIGHUP".to_string(),
            libc::SIGKILL => "SIGKILL".to_string(),
            n => format!("SIG{n}"),
        });
        (status.code(), signal)
    }
    #[cfg(not(unix))]
    {
        (status.code(), None)
    }
}

#[cfg(test)]
pub(super) mod tests;
#[cfg(test)]
mod tests_aws_home;
#[cfg(test)]
mod tests_cli_config;
#[cfg(test)]
mod tests_out_paths;
#[cfg(test)]
mod tests_sweep;
#[cfg(test)]
mod tests_tf_packages;
