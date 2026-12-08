//! Pure decisions of transparent SSH on Windows (AU-30), with no OS call and no
//! `#[cfg]`: the OS is a parameter, so every rule is tested on every OS.
//!
//! On Windows there is no per-run agent: `ssh-agent.exe` is a launcher of the
//! "OpenSSH Authentication Agent" service and ignores `-a`. Passphrase keys go
//! into that service (pipe `\\.\pipe\openssh-ssh-agent`) for the run and are
//! removed when it ends. The rules below decide what the shell around them
//! (`win_agent.rs`) does; none of them ever sees a passphrase (SEC-301).
//!
//! The `ssh-add` results matched here were observed on Win32-OpenSSH 9.5p2
//! (probe run 48049643017, AU-30 `test-checklist.md`).

use base64::Engine as _;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The service agent's pipe as an ssh_config value. ssh_config reads `\` as an
/// escape, so `\\.\pipe\…` would arrive as `\.\pipe\…`; forward slashes survive.
pub(crate) const SERVICE_PIPE: &str = "//./pipe/openssh-ssh-agent";

/// First line of a run's record of the identities it put in the agent.
pub(crate) const RECORD_HEADER: &str = "puppeteer-ssh-agent-record v1";

/// What became of `ssh-agent -a <sock>` (FR-11): its pid, or why there is none.
/// Exit 0 with no `SSH_AGENT_PID` is what Win32's launcher does when the
/// service is running, and no agent was started.
pub(crate) fn classify_agent_output(success: bool, pid: Option<u32>) -> Result<u32, &'static str> {
    match (success, pid) {
        (true, Some(pid)) => Ok(pid),
        (true, None) => Err("ssh-agent exited without starting an agent (no SSH_AGENT_PID)"),
        (false, _) => Err("ssh-agent exited with an error"),
    }
}

/// Whether the user's agent answers, from `ssh-add -L` (FR-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Availability {
    /// The agent answered; the public keys it holds (`<type> <base64>`).
    Available(Vec<String>),
    /// It did not; a short reason with no path and no secret.
    Unavailable(String),
}

/// The reason when the agent service does not answer: the only one the service fixes.
pub(crate) const SERVICE_NOT_RUNNING: &str = "the OpenSSH Authentication Agent service is not running";
/// The reason when `ssh-add` outlived its time limit.
pub(crate) const SSH_ADD_NO_ANSWER: &str = "ssh-add did not answer";

/// Classify `ssh-add -L` (exit code, stdout, stderr). Observed on Win32:
/// service stopped or disabled → exit 2 + "Error connecting to agent"; running
/// and empty → exit 1 + "The agent has no identities." (on stdout); running with
/// keys → exit 0 + one key per line. Anything else counts as unavailable, so an
/// unknown answer never pins the run at an agent that may not work.
pub(crate) fn classify_list(exit: Option<i32>, stdout: &str, stderr: &str) -> Availability {
    let said = |needle: &str| stdout.contains(needle) || stderr.contains(needle);
    match exit {
        Some(0) => Availability::Available(parse_identities(stdout)),
        Some(1) if said("has no identities") => Availability::Available(Vec::new()),
        _ if said("Error connecting to agent") || said("Could not open a connection") => {
            Availability::Unavailable(SERVICE_NOT_RUNNING.into())
        }
        Some(n) => Availability::Unavailable(format!("unexpected ssh-add result (exit {n})")),
        None => Availability::Unavailable("ssh-add was stopped by a signal".into()),
    }
}

/// The key blobs (`<type> <base64>`, comment dropped) of `ssh-add -L` output.
pub(crate) fn parse_identities(stdout: &str) -> Vec<String> {
    stdout.lines().filter_map(blob_of_line).collect()
}

/// `<type> <base64>` of a public-key line, or `None` when it is not one.
pub(crate) fn blob_of_line(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let (kind, data) = (parts.next()?, parts.next()?);
    is_blob(kind, data).then(|| format!("{kind} {data}"))
}

fn is_blob(kind: &str, data: &str) -> bool {
    let kind_ok = !kind.is_empty()
        && kind.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@'));
    let data_ok = data.len() >= 16
        && data.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    kind_ok && data_ok
}

/// An agent value as ssh_config must see it: a Windows pipe `\\.\pipe\<name>`
/// becomes `//./pipe/<name>`; anything else (a unix socket path) is unchanged.
pub(crate) fn agent_value(v: &str) -> String {
    match v.strip_prefix(r"\\.\pipe\") {
        Some(name) => format!("//./pipe/{}", name.replace('\\', "/")),
        None => v.to_string(),
    }
}

fn is_pipe(v: &str) -> bool {
    v.starts_with(r"\\.\pipe\") || v.starts_with("//./pipe/")
}

/// The user's own agent for agent-auth Hosts. Windows: only a pipe is kept,
/// rewritten; a path that is not a pipe would break auth, as Win32 ssh does
/// not fall back (FR-4). Elsewhere: unchanged.
pub(crate) fn user_agent_value(raw: Option<&str>, is_windows: bool) -> Option<String> {
    let raw = raw.filter(|v| !v.is_empty())?;
    if !is_windows {
        return Some(raw.to_string());
    }
    is_pipe(raw).then(|| agent_value(raw))
}

/// How a run is pointed at agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentPlan {
    /// Set `SSH_AUTH_SOCK` on the run (the per-run agent's socket).
    pub set_auth_sock: bool,
    /// `IdentityAgent` of key Hosts; on Windows the service pipe, when it answered.
    pub key_agent: Option<String>,
    /// `IdentityAgent` of agent Hosts (the user's agent).
    pub user_agent: Option<String>,
}

impl AgentPlan {
    /// Windows: no per-run agent and never `SSH_AUTH_SOCK` (FR-2); key Hosts are
    /// pinned at the service pipe only when it answered (FR-4). Elsewhere the
    /// per-run agent decides (`ssh_access.rs`): this only keeps the user's agent.
    pub(crate) fn decide(is_windows: bool, agent_available: bool, user_sock: Option<&str>) -> Self {
        AgentPlan {
            set_auth_sock: !is_windows,
            key_agent: (is_windows && agent_available).then(|| SERVICE_PIPE.to_string()),
            user_agent: user_agent_value(user_sock, is_windows),
        }
    }
}

/// File name of the askpass helper: Win32 `CreateProcessW` cannot run the
/// extensionless node script, so Windows gets its `.cmd` wrapper (FR-8).
pub(crate) fn askpass_name(is_windows: bool) -> &'static str {
    if is_windows {
        "puppeteer-askpass.cmd"
    } else {
        "puppeteer-askpass"
    }
}

/// The `ssh-add` to run. Windows: the Win32 one in `System32\OpenSSH` when it
/// exists, as Git for Windows' `ssh-add` (often earlier on PATH) cannot reach
/// the service; else whatever PATH gives.
pub(crate) fn ssh_add_program(
    is_windows: bool,
    system_root: Option<&str>,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if is_windows {
        if let Some(root) = system_root.filter(|r| !r.is_empty()) {
            let p = Path::new(root).join("System32").join("OpenSSH").join("ssh-add.exe");
            if exists(&p) {
                return p;
            }
        }
    }
    PathBuf::from("ssh-add")
}

/// The public key of an `openssh-key-v1` private key file, read from its
/// unencrypted header, so no passphrase is needed. `None` for another format
/// or a file holding more than one key.
pub(crate) fn openssh_public_blob(file_text: &str) -> Option<String> {
    let body: String = file_text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "-----BEGIN OPENSSH PRIVATE KEY-----")
        .skip(1)
        .take_while(|l| !l.starts_with("-----END"))
        .collect();
    let raw = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
    let mut r = raw.strip_prefix(b"openssh-key-v1\0".as_slice())?;
    for _ in 0..3 {
        read_string(&mut r)?; // cipher, kdf name, kdf options
    }
    if read_u32(&mut r)? != 1 {
        return None;
    }
    let public = read_string(&mut r)?;
    let mut p = public;
    let kind = std::str::from_utf8(read_string(&mut p)?).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(public);
    is_blob(kind, &data).then(|| format!("{kind} {data}"))
}

fn read_u32(r: &mut &[u8]) -> Option<u32> {
    let (head, rest) = r.split_at_checked(4)?;
    *r = rest;
    Some(u32::from_be_bytes(head.try_into().ok()?))
}

fn read_string<'a>(r: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = read_u32(r)? as usize;
    let (head, rest) = r.split_at_checked(len)?;
    *r = rest;
    Some(head)
}

/// One record line for `blob`, or `None` when it is not a public-key blob, so
/// nothing else (a path, a comment, a secret) can reach the file.
pub(crate) fn record_line(blob: &str) -> Option<String> {
    blob_of_line(blob).map(|b| format!("{b}\n"))
}

/// The blobs of a record; an unknown header gives none.
pub(crate) fn parse_record(text: &str) -> Vec<String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(RECORD_HEADER) {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    lines.filter_map(blob_of_line).filter(|b| seen.insert(b.clone())).collect()
}

/// Pending blobs (left by a startup sweep that found no agent) that a prepare
/// may remove now: those no live run holds.
pub(crate) fn pending_to_remove(pending: &[String], live: &HashSet<String>) -> Vec<String> {
    pending.iter().filter(|b| !live.contains(*b)).cloned().collect()
}

/// Blobs whose removal failed (`(blob, removed)` pairs): they stay in the
/// pending file for the next try, once each; removed or untried ones leave it.
pub(crate) fn still_pending(tried: &[(String, bool)]) -> Vec<String> {
    let mut seen = HashSet::new();
    tried.iter().filter(|(b, ok)| !ok && seen.insert(b.clone())).map(|(b, _)| b.clone()).collect()
}

/// Whether `ssh-add -d` left the agent without the key: removed (exit 0), or
/// the agent answered that it has no such key ("agent refused operation",
/// exit 1 on Win32). "Cannot connect" is not done: the key may still be there.
pub(crate) fn removal_done(exit: Option<i32>, stderr: &str) -> bool {
    exit == Some(0) || (exit == Some(1) && stderr.contains("Could not remove identity"))
}

/// The run-log line when passphrase keys could not be loaded (FR-5): aliases
/// and the fix for `reason` (S-4), never a path or a secret.
pub(crate) fn unavailable_notice(aliases: &[String], reason: &str) -> String {
    let fix = match reason {
        SERVICE_NOT_RUNNING => {
            "Enable and start the \"OpenSSH Authentication Agent\" service once as an administrator \
             (PowerShell: Set-Service ssh-agent -StartupType Automatic; Start-Service ssh-agent)"
        }
        SSH_ADD_NO_ANSWER => "The agent may be busy: try the run again",
        _ => "Check that the Windows \"OpenSSH Client\" optional feature is installed and its ssh-add works",
    };
    format!("[stderr] --- ssh: passphrase keys not loaded for {} ({reason}). {fix} ---\n", aliases.join(", "))
}

#[cfg(test)]
#[path = "agent_core_tests.rs"]
mod tests;
