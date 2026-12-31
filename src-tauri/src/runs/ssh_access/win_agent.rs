//! Transparent SSH on Windows (AU-30): passphrase keys go into the user's
//! "OpenSSH Authentication Agent" service for the run, not into a per-run agent.
//!
//! Win32 `ssh-agent.exe` only starts that service and ignores `-a`, so there is
//! one agent per user, shared with the user's own ssh and with parallel runs:
//!   - prepare: ask the agent (`ssh-add -L`), pin key Hosts at its pipe only
//!     when it answered, `ssh-add` each passphrase key that is not already
//!     there, and note in the run dir which identities the run put in. When the
//!     key's public blob is known (openssh-key-v1 header or `.pub`) the note is
//!     written before adding, so a crash cannot leave an unrecorded one. Known
//!     limit: a key with no derivable blob (legacy PEM / PKCS#8, no `.pub`) is
//!     identified by diffing `ssh-add -L` after the add — recorded only after it,
//!     not shared between runs (no lease: a second run's release can remove it
//!     early), and left in the agent when another add races the diff;
//!   - guard drop: remove (`ssh-add -d`) what no other live run still holds,
//!     on a thread of its own, then delete the run dir;
//!   - app start: remove what the records of leftover run dirs name.
//!
//! Decisions live in `agent_core` / `agent_leases` (pure, tested on every OS);
//! this file only runs processes and touches files. It compiles everywhere and
//! is called only on Windows. No passphrase or key body is ever logged: the
//! passphrase is set on the `ssh-add` child's env only.

use super::agent_core::{self, Availability, AgentPlan};
use super::agent_leases::{Joined, Leases};
use super::owner_acl::restrict_to_owner;
use super::{build_ssh_config, MappedServer, MappedServerWithId};
use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use crate::procs::HideConsole;

/// Which lease holds which identity, for this app process.
static LEASES: LazyLock<Mutex<Leases>> = LazyLock::new(|| Mutex::new(Leases::default()));
/// Serializes "look + add" in prepare with "re-check + remove" at run end, so a
/// run never counts on a key whose removal is under way.
static AGENT_OP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static NEXT_LEASE: AtomicU64 = AtomicU64::new(1);

/// Per-run record of the identities the run holds.
pub(crate) const RECORD_FILE: &str = "agent-identities";
/// Identities a startup sweep could not remove (agent not answering then).
pub(crate) const PENDING_FILE: &str = "ssh-agent-pending";
/// Bound of every `ssh-add` call, so a wedged agent pipe cannot hold a run,
/// the release thread or app start.
pub(super) const SSH_ADD_TIMEOUT: Duration = Duration::from_secs(30);

fn leases() -> std::sync::MutexGuard<'static, Leases> {
    LEASES.lock().unwrap_or_else(|e| e.into_inner())
}

/// `ssh-add` talking to the default pipe: `SSH_AUTH_SOCK` removed, as Win32
/// ssh uses it literally and a stale value would hide the service.
fn ssh_add() -> std::process::Command {
    let root = std::env::var("SystemRoot").ok();
    let program = agent_core::ssh_add_program(cfg!(windows), root.as_deref(), |p| p.is_file());
    let mut cmd = std::process::Command::new(program);
    cmd.env_remove("SSH_AUTH_SOCK").stdin(Stdio::null());
    cmd.hide_console();
    cmd
}

fn classify(out: std::io::Result<std::process::Output>) -> Availability {
    match out {
        Ok(o) => agent_core::classify_list(
            o.status.code(),
            &String::from_utf8_lossy(&o.stdout),
            &String::from_utf8_lossy(&o.stderr),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            Availability::Unavailable(agent_core::SSH_ADD_NO_ANSWER.into())
        }
        Err(_) => Availability::Unavailable("ssh-add could not be started".into()),
    }
}

/// Whether the user's agent answers, and what it holds.
pub(crate) async fn probe() -> Availability {
    let mut cmd = tokio::process::Command::from(ssh_add());
    cmd.arg("-L");
    classify(output_async(&mut cmd, SSH_ADD_TIMEOUT).await)
}

/// `cmd.output()` bounded by `limit`; the child is killed when the limit cuts
/// it off (`kill_on_drop`), so a wedged agent pipe holds nothing.
async fn output_async(cmd: &mut tokio::process::Command, limit: Duration) -> std::io::Result<std::process::Output> {
    cmd.kill_on_drop(true);
    match tokio::time::timeout(limit, cmd.output()).await {
        Ok(out) => out,
        Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "ssh-add timed out")),
    }
}

/// [`probe`] as ok / the reason, for the status command.
pub(crate) async fn probe_ok() -> Result<(), String> {
    match probe().await {
        Availability::Available(_) => Ok(()),
        Availability::Unavailable(reason) => Err(reason),
    }
}

fn probe_blocking() -> Availability {
    classify(output_within(ssh_add().arg("-L"), SSH_ADD_TIMEOUT))
}

/// `cmd.output()` that kills the child after `limit` (std has no timeout).
fn output_within(cmd: &mut std::process::Command, limit: Duration) -> std::io::Result<std::process::Output> {
    use std::io::Read as _;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let pipe = |r: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = pipe(child.stdout.take().map(|p| Box::new(p) as _));
    let err = pipe(child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "ssh-add timed out"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

/// `ssh-add -d` of one blob, through a `.pub` file holding only that blob.
fn remove_blob(dir: &Path, n: usize, blob: &str) -> bool {
    let Some(line) = agent_core::record_line(blob) else {
        return true;
    };
    let file = dir.join(format!("rm-{n}.pub"));
    if std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&file, line)).is_err() {
        return false;
    }
    let done = match output_within(ssh_add().arg("-d").arg(&file), SSH_ADD_TIMEOUT) {
        Ok(o) => agent_core::removal_done(o.status.code(), &String::from_utf8_lossy(&o.stderr)),
        Err(_) => false,
    };
    let _ = std::fs::remove_file(&file);
    done
}

fn append_blobs(file: &Path, blobs: &[String]) -> std::io::Result<()> {
    let fresh = !file.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file)?;
    if fresh {
        writeln!(f, "{}", agent_core::RECORD_HEADER)?;
    }
    for b in blobs {
        if let Some(line) = agent_core::record_line(b) {
            f.write_all(line.as_bytes())?;
        }
    }
    f.sync_all()
}

/// The agent identity of a key file: its `openssh-key-v1` header, else the
/// `.pub` beside it.
fn key_blob(path: &str) -> Option<String> {
    let text = std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    if let Some(blob) = text.as_deref().and_then(agent_core::openssh_public_blob) {
        return Some(blob);
    }
    let public = std::fs::read_to_string(format!("{path}.pub")).ok()?;
    public.lines().find_map(agent_core::blob_of_line)
}

/// `ssh-add <key>` with the passphrase on this child's env only.
async fn add_one(key_path: &str, askpass: &Path, passphrase: &str) -> bool {
    let mut cmd = tokio::process::Command::from(ssh_add());
    cmd.arg(key_path)
        .env("SSH_ASKPASS", askpass)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("DISPLAY", ":0")
        .env("PUPPETEER_ASKPASS_PASS", passphrase)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    matches!(tokio::time::timeout(SSH_ADD_TIMEOUT, cmd.status()).await, Ok(Ok(s)) if s.success())
}

pub(super) fn restrict(path: &Path) {
    if let Err(e) = restrict_to_owner(path) {
        tracing::warn!(
            event = "ssh_file_acl_failed",
            error = %e,
            "could not restrict an ssh file to its owner; run continues"
        );
    }
}

/// What the Windows prepare hands back to `prepare_ssh_access`.
pub(crate) struct WinPrepared {
    pub config_path: PathBuf,
    pub lease: u64,
    /// Run-log line when passphrase keys could not be loaded.
    pub notice: Option<String>,
    /// Passphrase keys wanted but not loaded although the agent answered (no
    /// passphrase, no askpass, ssh-add failed). A run only logs them; the
    /// connection test fails on them.
    pub not_loaded: usize,
}

/// The Windows body of `prepare_ssh_access`. `dir` exists
/// already. No `AppHandle`: askpass, the managed-key test and the passphrase
/// lookup are passed in, so the runner harness drives this same code.
pub(super) async fn prepare_run(
    dir: &Path,
    mapped: &[MappedServerWithId],
    user_sock: Option<&str>,
    askpass: Option<PathBuf>,
    is_managed: impl Fn(&str) -> bool,
    secret: impl Fn(&str) -> Option<String>,
) -> Result<WinPrepared, String> {
    restrict(dir);
    let key_path = |m: &MappedServerWithId| {
        Some(m.server.private_key_path.as_deref()?)
            .filter(|p| m.server.auth_method == "key" && !p.is_empty())
            .map(str::to_string)
    };
    // Self-heal keys imported before owner-only ACLs existed; user paths are not ours.
    for p in mapped.iter().filter_map(key_path).filter(|p| is_managed(p)) {
        restrict(Path::new(&p));
    }
    let keys: Vec<&MappedServerWithId> =
        mapped.iter().filter(|m| m.server.has_passphrase && key_path(m).is_some()).collect();
    let lease = NEXT_LEASE.fetch_add(1, Ordering::Relaxed);
    let servers: Vec<MappedServer> = mapped.iter().map(|m| m.server.clone()).collect();
    let config_path = dir.join("config");
    let write_config = |available: bool| -> Result<(), String> {
        let plan = AgentPlan::decide(true, available, user_sock);
        let body = build_ssh_config(&servers, plan.user_agent.as_deref(), plan.key_agent.as_deref());
        std::fs::write(&config_path, body).map_err(|e| e.to_string())?;
        restrict(&config_path);
        Ok(())
    };
    if keys.is_empty() {
        write_config(false)?;
        return Ok(WinPrepared { config_path, lease, notice: None, not_loaded: 0 });
    }

    let _op = AGENT_OP.lock().await;
    let mut listing = match probe().await {
        Availability::Available(listing) => listing,
        Availability::Unavailable(reason) => {
            write_config(false)?;
            let aliases: Vec<String> = keys.iter().map(|m| m.server.alias.clone()).collect();
            tracing::warn!(
                event = "ssh_agent_unavailable",
                reason = %reason,
                "ssh agent not available; passphrase keys not loaded"
            );
            let notice = Some(agent_core::unavailable_notice(&aliases, &reason));
            return Ok(WinPrepared { config_path, lease, notice, not_loaded: 0 });
        }
    };
    write_config(true)?;
    remove_pending(dir, &mut listing);

    let record = dir.join(RECORD_FILE);
    let mut not_loaded = 0;
    for m in keys {
        let Some(path) = key_path(m) else { continue };
        let Some(passphrase) = secret(&m.server_id) else {
            tracing::warn!(event = "ssh_passphrase_missing", "no stored passphrase for a mapped key; key not loaded");
            not_loaded += 1;
            continue;
        };
        let Some(askpass) = askpass.as_deref() else {
            tracing::warn!(event = "ssh_askpass_missing", "askpass helper not found; key with passphrase not loaded");
            not_loaded += 1;
            continue;
        };
        let blob = key_blob(&path);
        if let Some(b) = &blob {
            if leases().join(b, lease) == Joined::AlreadyHeld {
                let _ = append_blobs(&record, std::slice::from_ref(b));
                continue; // another run put it there and still holds it
            }
            if listing.contains(b) {
                continue; // loaded by the user: not ours, never removed
            }
            if append_blobs(&record, std::slice::from_ref(b)).is_err() {
                tracing::warn!(event = "ssh_identity_record_failed", "could not record an ssh identity; key not loaded");
                not_loaded += 1;
                continue;
            }
        }
        if !add_one(&path, askpass, &passphrase).await {
            tracing::warn!(event = "ssh_add_failed", "ssh-add failed or timed out for a mapped key; transparent ssh degraded");
            not_loaded += 1;
            continue;
        }
        let added = match blob {
            Some(b) => Some(b),
            // No public key known: the one new identity is this key.
            None => match probe().await {
                Availability::Available(after) => {
                    let new: Vec<String> = after.into_iter().filter(|b| !listing.contains(b)).collect();
                    (new.len() == 1).then(|| new[0].clone()).filter(|b| append_blobs(&record, std::slice::from_ref(b)).is_ok())
                }
                Availability::Unavailable(_) => None,
            },
        };
        match added {
            Some(b) => {
                leases().added(&b, lease);
                listing.push(b);
            }
            None => {
                tracing::warn!(event = "ssh_key_unidentified", "could not identify an added ssh key; it stays in the agent")
            }
        }
    }
    Ok(WinPrepared { config_path, lease, notice: None, not_loaded })
}

/// Remove identities a startup sweep could not, unless a live run holds them.
fn remove_pending(dir: &Path, listing: &mut Vec<String>) {
    let Some(root) = dir.parent().and_then(Path::parent) else { return };
    let file = root.join(PENDING_FILE);
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let live = leases().live_blobs();
    let mut tried = Vec::new();
    for (n, b) in agent_core::pending_to_remove(&agent_core::parse_record(&text), &live).iter().enumerate() {
        if listing.contains(b) {
            let removed = remove_blob(dir, n, b);
            if removed {
                listing.retain(|x| x != b);
            }
            tried.push((b.clone(), removed));
        }
    }
    // Keep what still failed for the next try (S-2); the rest leaves the file.
    let _ = rewrite_pending(&file, &agent_core::still_pending(&tried));
}

/// Replace the pending file with `left` (none: remove it). Written beside it and
/// renamed over it, so a failed write leaves the old blobs for the next try.
fn rewrite_pending(file: &Path, left: &[String]) -> std::io::Result<()> {
    if left.is_empty() {
        return std::fs::remove_file(file);
    }
    let temp = file.with_extension("tmp");
    let _ = std::fs::remove_file(&temp);
    if let Err(e) = append_blobs(&temp, left).and_then(|()| std::fs::rename(&temp, file)) {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

/// Run end (guard drop): release `lease` on a thread of its own, as `ssh-add`
/// must not block the caller (it may be an async worker). The run dir is first
/// renamed, right here, out of `ssh-runs/<run_id>`: a resume of the same run
/// re-creates that path at once, and the late thread must not delete it.
/// The record moves with it, so the startup sweep still finds it.
pub(crate) fn release(lease: u64, dir: PathBuf) -> Option<std::thread::JoinHandle<()>> {
    let retired = retired_dir(&dir, lease);
    let dir = if std::fs::rename(&dir, &retired).is_ok() { retired } else { dir };
    std::thread::Builder::new()
        .name("ssh-agent-release".into())
        .spawn(move || release_now(lease, &dir))
        .ok()
}

/// `<run_id>.rm-<lease>` beside the run dir: unique per guard.
fn retired_dir(dir: &Path, lease: u64) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.with_file_name(format!("{name}.rm-{lease}"))
}

/// Remove what only `lease` held, then the run dir. When a removal fails the
/// dir (and its record) stays for the next startup sweep.
fn release_now(lease: u64, dir: &Path) {
    let _op = AGENT_OP.blocking_lock();
    let freed = leases().release(lease);
    let mut all_done = true;
    for (n, blob) in freed.iter().enumerate() {
        if leases().confirm_remove(blob) {
            all_done &= remove_blob(dir, n, blob);
        }
    }
    if all_done {
        let _ = std::fs::remove_dir_all(dir);
    } else {
        tracing::warn!(
            event = "ssh_key_remove_failed",
            "an ssh key could not be removed from the agent; retried at next start"
        );
    }
}

/// App start, before leftover run dirs are deleted: remove from the
/// agent the identities their records name. When the agent does not answer,
/// they are kept in `<data root>/ssh-agent-pending` for the next prepare.
pub(crate) fn sweep_records(ssh_runs: &Path, data_root: &Path) {
    let mut found: Vec<(PathBuf, String)> = Vec::new();
    let mut seen = HashSet::new();
    for d in std::fs::read_dir(ssh_runs).into_iter().flatten().flatten() {
        let Ok(text) = std::fs::read_to_string(d.path().join(RECORD_FILE)) else { continue };
        for b in agent_core::parse_record(&text) {
            if seen.insert(b.clone()) {
                found.push((d.path(), b));
            }
        }
    }
    if found.is_empty() || !cfg!(windows) {
        return;
    }
    match probe_blocking() {
        Availability::Available(listing) => {
            let tried: Vec<(String, bool)> = found
                .iter()
                .enumerate()
                .filter(|(_, (_, b))| listing.contains(b))
                .map(|(n, (dir, b))| (b.clone(), remove_blob(dir, n, b)))
                .collect();
            // The run dirs are deleted next (`install`): failures go to the pending file (S-2).
            let left = agent_core::still_pending(&tried);
            if !left.is_empty() {
                tracing::warn!(
                    event = "ssh_leftover_key_remove_failed",
                    "a leftover ssh key could not be removed from the agent; retried later"
                );
                let _ = append_blobs(&data_root.join(PENDING_FILE), &left);
            }
        }
        Availability::Unavailable(_) => {
            let blobs: Vec<String> = found.into_iter().map(|(_, b)| b).collect();
            let _ = append_blobs(&data_root.join(PENDING_FILE), &blobs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_runs() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pp-au30-{}", uuid::Uuid::new_v4().simple())).join("ssh-runs");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// D-1: a resume re-creates `ssh-runs/<run_id>` while the old guard's
    /// release thread still waits for `AGENT_OP`; the late thread must not
    /// delete the new run's config.
    #[test]
    fn a_late_release_does_not_delete_the_next_run_in_the_same_dir() {
        let runs = temp_runs();
        let dir = runs.join("run-1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(RECORD_FILE), format!("{}\n", agent_core::RECORD_HEADER)).unwrap();
        let held = AGENT_OP.try_lock().expect("AGENT_OP free in this test");
        let lease = NEXT_LEASE.fetch_add(1, Ordering::Relaxed);
        let thread = release(lease, dir.clone()).expect("release thread");
        // The resumed run prepares the same dir before the old release ran.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config"), "Host a\n").unwrap();
        drop(held);
        thread.join().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("config")).ok().as_deref(), Some("Host a\n"));
        let left: Vec<_> = std::fs::read_dir(&runs).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(retired_dir(&dir, 7), runs.join("run-1.rm-7"));
        assert_eq!(left, vec![std::ffi::OsString::from("run-1")], "the old dir is gone, the new one stays");
        let _ = std::fs::remove_dir_all(runs.parent().unwrap());
    }

    /// R2-1: the pending file is replaced whole; a write that fails keeps the old blobs.
    #[test]
    fn a_failed_pending_rewrite_keeps_the_old_blobs() {
        let blob = |c: char| format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5{}", c.to_string().repeat(16));
        let root = temp_runs();
        let file = root.join(PENDING_FILE);
        append_blobs(&file, &[blob('a'), blob('b')]).unwrap();
        let temp = file.with_extension("tmp");
        std::fs::create_dir_all(&temp).unwrap(); // the temp file cannot be written
        assert!(rewrite_pending(&file, &[blob('b')]).is_err());
        let read = || agent_core::parse_record(&std::fs::read_to_string(&file).unwrap_or_default());
        assert_eq!(read(), vec![blob('a'), blob('b')]);
        std::fs::remove_dir(&temp).unwrap();
        rewrite_pending(&file, &[blob('b')]).unwrap();
        assert_eq!(read(), vec![blob('b')]);
        assert!(!temp.exists());
        rewrite_pending(&file, &[]).unwrap();
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    /// S-1: a probe that timed out is "unavailable", with its own reason.
    #[test]
    fn a_timed_out_probe_is_unavailable() {
        let timed_out = Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "x"));
        assert_eq!(classify(timed_out), Availability::Unavailable("ssh-add did not answer".into()));
    }

    /// S-1: the async path (prepare, status) is bounded too and kills the child.
    #[test]
    fn an_async_child_that_hangs_is_cut_at_the_bound() {
        let mut cmd = if cfg!(windows) {
            let mut c = tokio::process::Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = tokio::process::Command::new("sleep");
            c.arg("30");
            c
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let started = std::time::Instant::now();
        let out = rt.block_on(output_async(&mut cmd, Duration::from_millis(300)));
        assert_eq!(out.map(|_| ()).unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    /// U-1: a wedged `ssh-add` cannot hold the caller (app start) past the bound.
    #[test]
    fn a_child_that_hangs_is_killed_at_the_bound() {
        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("30");
            c
        };
        let started = std::time::Instant::now();
        let out = output_within(&mut cmd, Duration::from_millis(300));
        assert!(out.is_err(), "timed out");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        let mut ok = if cfg!(windows) { std::process::Command::new("cmd") } else { std::process::Command::new("sh") };
        if cfg!(windows) { ok.args(["/c", "echo hi"]); } else { ok.args(["-c", "echo hi"]); }
        let o = output_within(&mut ok, Duration::from_secs(10)).expect("finishes");
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hi");
    }
}
