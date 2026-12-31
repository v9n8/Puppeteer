//! A server's SSH host key: the fingerprint this computer's `~/.ssh/known_hosts` holds for it, and
//! "trust the new host key" after a test failed with `host_key_changed`.
//!
//! known_hosts is only read and changed by OpenSSH's own `ssh-keygen` (`-F`, `-R`), never edited
//! here, and the probe keeps `StrictHostKeyChecking=accept-new`. The probe and a run's ssh read
//! the user's known_hosts under the same name as this module (their ssh config sets no other
//! file or alias), so what is shown and removed here is what they check. Host and port always come from
//! the server row; the UI sends only the id (and the fingerprint it showed the user, which is
//! compared, never passed to a process). Nothing a server sends (keyscan output, banners) is
//! stored or put into an error text.

use super::vps_servers::{fetch_server, run_ssh_probe, ssh_word_ok, TestConnectionResult, FEATURE};
use super::vps_ssh_diagnosis::save_test_result;
use crate::db::Db;
use crate::procs::HideConsole;
use serde::Serialize;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;
use tauri::{AppHandle, State};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

// ---- Wire types ------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct ServerHostKey {
    /// `SHA256:<base64> (<TYPE>)`; `None` when known_hosts has no entry for the server.
    pub known_fingerprint: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct HostKeyPreview {
    /// The key the server presents now, in the same format as `known_fingerprint`.
    pub fingerprint: String,
}

/// Each `ssh-keygen` call is local and quick.
const KEYGEN_TIMEOUT: Duration = Duration::from_secs(5);
/// `ssh-keyscan -T 5` bounds the network wait; the rest is spawn headroom.
const KEYSCAN_WAIT_SECS: &str = "5";
const KEYSCAN_TIMEOUT: Duration = Duration::from_secs(8);
const EXPECTED_MAX_CHARS: usize = 128;
/// OpenSSH's own host-key preference, so the key shown is the one ssh most likely negotiates.
const TYPE_ORDER: [&str; 3] = ["ED25519", "ECDSA", "RSA"];
/// A pattern or list character turns a known_hosts lookup into something other than this host.
const PATTERN_CHARS: [char; 6] = ['*', '?', '!', ',', '[', ']'];
const CHANGED_AGAIN: &str = "The server's host key changed again since the preview; nothing was removed";
const NOT_PINNABLE: &str = "This host key type can't be pinned for the check after trusting; nothing was removed";
const OTHER_KEY_KEPT: &str = "The server presented a host key other than the one you confirmed; it was not kept";
const UNCHECKED_KEY: &str = "Couldn't check the host key stored after trusting, so it was not kept";

// ---- Pure parts --------------------------------------------------------------

/// One host key: its type (`ED25519`) and SHA256 fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyPrint {
    key_type: String,
    hash: String,
}

impl KeyPrint {
    fn label(&self) -> String {
        format!("{} ({})", self.hash, self.key_type)
    }
}

/// A server's address as ssh looks it up in known_hosts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HostTarget {
    host: String,
    port: u16,
}

impl HostTarget {
    /// The known_hosts name: `host` on port 22, `[host]:port` otherwise.
    fn known_hosts_name(&self) -> String {
        known_hosts_target(&self.host, self.port)
    }
}

/// ssh lowercases the host name before it reads or writes known_hosts (a hashed entry only
/// matches the lowercase name), so the lookup does too.
pub(crate) fn known_hosts_target(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

/// Re-checks the stored host and port (a row may come from an older build or the sidecar):
/// no option-like or blank host, no known_hosts pattern characters, a real port.
pub(crate) fn host_target(host: &str, port: i64) -> Result<HostTarget, String> {
    if host.is_empty() || !ssh_word_ok(host) || host.contains(PATTERN_CHARS) {
        return Err("This server's host name can't be looked up in known_hosts".into());
    }
    let port = u16::try_from(port)
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| "This server's port is out of range".to_string())?;
    Ok(HostTarget { host: host.to_string(), port })
}

pub(crate) fn known_hosts_file(home: &Path) -> PathBuf {
    home.join(".ssh").join("known_hosts")
}

/// `ssh-keygen -l -F <name>` output: `# Host <name> found: line <n> [CA|REVOKED]`, then
/// `<name> <TYPE> SHA256:<b64>`. A CA or revoked entry is not the server's own key.
pub(crate) fn parse_known_fingerprints(out: &str) -> Vec<KeyPrint> {
    let mut keys = Vec::new();
    let mut skip_next = false;
    for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('#') {
            skip_next = matches!(line.split_whitespace().last(), Some("CA" | "REVOKED"));
            continue;
        }
        if std::mem::take(&mut skip_next) {
            continue;
        }
        let mut fields = line.split_whitespace().skip(1);
        if let (Some(key_type), Some(hash)) = (fields.next(), fields.next()) {
            if hash.starts_with("SHA256:") {
                keys.push(KeyPrint { key_type: key_type.into(), hash: hash.into() });
            }
        }
    }
    keys
}

/// `ssh-keygen -l -f -` output: `<bits> SHA256:<b64> <comment…> (<TYPE>)`.
pub(crate) fn parse_scanned_fingerprints(out: &str) -> Vec<KeyPrint> {
    out.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (bits, hash, last) = (fields.first()?, fields.get(1)?, fields.last()?);
            let key_type = last.strip_prefix('(')?.strip_suffix(')')?;
            let valid = fields.len() >= 3
                && bits.chars().all(|c| c.is_ascii_digit())
                && hash.starts_with("SHA256:")
                && !key_type.is_empty();
            valid.then(|| KeyPrint { key_type: key_type.into(), hash: (*hash).into() })
        })
        .collect()
}

/// One known_hosts entry `ssh-keygen -F <name>` (no `-l`) found: its line number and host field.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FoundEntry {
    line: String,
    hosts: String,
}

/// `ssh-keygen -F <name>` output: `# Host <name> found: line <n> [CA|REVOKED]`, then the raw
/// entry. CA and revoked entries are skipped: `ssh-keygen -R` keeps them.
pub(crate) fn parse_found_entries(out: &str) -> Vec<FoundEntry> {
    let mut entries = Vec::new();
    let mut pending: Option<String> = None;
    for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(header) = line.strip_prefix('#') {
            let words: Vec<&str> = header.split_whitespace().collect();
            let marker = matches!(words.last(), Some(&"CA" | &"REVOKED"));
            // The last `line` word: a host may itself be called `line`.
            let number = words.iter().rposition(|w| *w == "line").and_then(|i| words.get(i + 1));
            pending = number.filter(|_| !marker).map(|n| n.to_string());
            continue;
        }
        if let Some(number) = pending.take() {
            if let Some(hosts) = line.split_whitespace().next().filter(|h| !h.starts_with('@')) {
                entries.push(FoundEntry { line: number, hosts: hosts.into() });
            }
        }
    }
    entries
}

/// The first entry that also covers another host, so `ssh-keygen -R` would drop that host's
/// key too (a `*.example.com` pattern, an `a.com,b.com` list). A hashed entry holds one name;
/// a list may also hold `own` names: this server's addresses, as ssh writes them with
/// `CheckHostIP`.
pub(crate) fn foreign_entry<'a>(entries: &'a [FoundEntry], name: &str, own: &[String]) -> Option<&'a FoundEntry> {
    entries.iter().find(|entry| {
        !entry.hosts.starts_with("|1|")
            && entry.hosts.split(',').any(|part| {
                let part = part.to_ascii_lowercase();
                part != name && !own.contains(&part)
            })
    })
}

/// The key to show: of `same_type` when there is one (so old and new compare like with like),
/// else by OpenSSH's preference, else the first.
pub(crate) fn pick<'a>(keys: &'a [KeyPrint], same_type: Option<&str>) -> Option<&'a KeyPrint> {
    same_type
        .and_then(|t| keys.iter().find(|k| k.key_type == t))
        .or_else(|| TYPE_ORDER.iter().find_map(|t| keys.iter().find(|k| k.key_type == *t)))
        .or_else(|| keys.first())
}

/// The fingerprint the user confirmed: trimmed, present, bounded. Only ever compared.
pub(crate) fn check_expected(expected: &str) -> Result<&str, String> {
    let expected = expected.trim();
    if expected.is_empty() || expected.chars().count() > EXPECTED_MAX_CHARS {
        return Err("Missing or invalid expected fingerprint".into());
    }
    Ok(expected)
}

/// The confirmed label's (`SHA256:<b64> (<TYPE>)`) hash, and the host-key algorithms of its type
/// for the test after trusting, so ssh negotiates the confirmed key and not another type the
/// server also offers. No SHA-1 `ssh-rsa`: OpenSSH 8.8+ refuses it by default, so a run does too.
pub(crate) fn host_key_pin(expected: &str) -> Result<(&str, &'static str), String> {
    let (hash, key_type) = expected
        .split_once(' ')
        .and_then(|(hash, rest)| Some((hash, rest.strip_prefix('(')?.strip_suffix(')')?)))
        .filter(|(hash, _)| hash.len() > "SHA256:".len() && hash.starts_with("SHA256:"))
        .ok_or_else(|| NOT_PINNABLE.to_string())?;
    let algorithms = match key_type {
        "ED25519" => "ssh-ed25519",
        "ECDSA" => "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521",
        "RSA" => "rsa-sha2-512,rsa-sha2-256",
        _ => return Err(NOT_PINNABLE.into()),
    };
    Ok((hash, algorithms))
}

/// Reads the server's key again and removes the old entry only when it is still the one the
/// user confirmed: a key that changed since the preview (or a failed read) removes nothing.
pub(crate) async fn trust_with<S, SF, R, RF>(expected: &str, scan: S, remove: R) -> Result<(), String>
where
    S: FnOnce() -> SF,
    SF: Future<Output = Result<String, String>>,
    R: FnOnce() -> RF,
    RF: Future<Output = Result<(), String>>,
{
    if scan().await? != expected {
        return Err(CHANGED_AGAIN.into());
    }
    remove().await
}

// ---- Process layer -----------------------------------------------------------

fn tool(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.hide_console();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A timed-out call drops the future: the process must die with it.
        .kill_on_drop(true);
    cmd
}

/// Runs a tool under `limit`, feeding `stdin` when given. Errors name the program only: its
/// output may hold what a server sent.
pub(crate) async fn run_tool(mut cmd: Command, stdin: Option<Vec<u8>>, limit: Duration) -> Result<Output, String> {
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    if stdin.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let run = async move {
        let mut child = cmd.spawn()?;
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(&bytes).await?;
            // Dropping the pipe closes it, so the tool sees the end of its input.
        }
        child.wait_with_output().await
    };
    match tokio::time::timeout(limit, run).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(e)) if e.kind() == ErrorKind::NotFound => Err(format!("{program} not found (install the OpenSSH client)")),
        Ok(Err(e)) => Err(format!("Failed to run {program}: {e}")),
        Err(_) => Err(format!("{program} timed out after {}s", limit.as_secs())),
    }
}

fn exit_text(output: &Output) -> String {
    output.status.code().map_or_else(|| "signal".to_string(), |c| c.to_string())
}

/// Every key `file` holds for `name`; none when the file does not exist yet.
pub(crate) async fn known_fingerprints(file: &Path, name: &str) -> Result<Vec<KeyPrint>, String> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let mut cmd = tool("ssh-keygen");
    cmd.args(["-l", "-E", "sha256", "-F", name, "-f"]).arg(file);
    let output = run_tool(cmd, None, KEYGEN_TIMEOUT).await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match output.status.code() {
        Some(0) => Ok(parse_known_fingerprints(&stdout)),
        // Exit 1 with nothing printed: no entry for this name.
        Some(1) if stdout.trim().is_empty() => Ok(Vec::new()),
        _ => Err(format!("Couldn't read known_hosts (ssh-keygen exit {})", exit_text(&output))),
    }
}

/// Every key the server presents now: `ssh-keyscan` output fed to `ssh-keygen -l -f -` (two
/// processes, the bytes passed here; no shell).
async fn scan_fingerprints(target: &HostTarget) -> Result<Vec<KeyPrint>, String> {
    let no_key = || format!("No host key received from {}:{}", target.host, target.port);
    let mut scan = tool("ssh-keyscan");
    // `--` ends the options, so a host can never be read as one.
    scan.args(["-T", KEYSCAN_WAIT_SECS, "-p", &target.port.to_string(), "--", &target.host]);
    let scanned = run_tool(scan, None, KEYSCAN_TIMEOUT).await?;
    if scanned.stdout.iter().all(u8::is_ascii_whitespace) {
        return Err(no_key());
    }
    let mut keygen = tool("ssh-keygen");
    keygen.args(["-l", "-E", "sha256", "-f", "-"]);
    let listed = run_tool(keygen, Some(scanned.stdout), KEYGEN_TIMEOUT).await?;
    let keys = parse_scanned_fingerprints(&String::from_utf8_lossy(&listed.stdout));
    if keys.is_empty() {
        return Err(no_key());
    }
    Ok(keys)
}

/// The fingerprint to confirm: what the server presents now, of the known key's type when the
/// server still offers that type.
async fn new_fingerprint(file: &Path, target: &HostTarget) -> Result<String, String> {
    let known = known_fingerprints(file, &target.known_hosts_name()).await?;
    let scanned = scan_fingerprints(target).await?;
    let known_type = pick(&known, None).map(|k| k.key_type.as_str());
    pick(&scanned, known_type)
        .map(KeyPrint::label)
        .ok_or_else(|| format!("No host key received from {}:{}", target.host, target.port))
}

/// `ssh-keygen -R <name>`: drops every entry of `name` (hashed ones too) and keeps
/// `known_hosts.old` as its own backup. No file: nothing to remove.
pub(crate) async fn remove_known_host(file: &Path, name: &str) -> Result<(), String> {
    if !file.exists() {
        return Ok(());
    }
    let mut cmd = tool("ssh-keygen");
    cmd.args(["-R", name, "-f"]).arg(file);
    let output = run_tool(cmd, None, KEYGEN_TIMEOUT).await?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("Couldn't update known_hosts (ssh-keygen exit {})", exit_text(&output)))
    }
}

/// Every entry `file` holds for `name`, raw (`ssh-keygen -F` without `-l`).
async fn found_entries(file: &Path, name: &str) -> Result<Vec<FoundEntry>, String> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let mut cmd = tool("ssh-keygen");
    cmd.args(["-F", name, "-f"]).arg(file);
    let output = run_tool(cmd, None, KEYGEN_TIMEOUT).await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match output.status.code() {
        Some(0) => Ok(parse_found_entries(&stdout)),
        Some(1) if stdout.trim().is_empty() => Ok(Vec::new()),
        _ => Err(format!("Couldn't read known_hosts (ssh-keygen exit {})", exit_text(&output))),
    }
}

/// The known_hosts names of the addresses `target.host` resolves to. Empty when it does not
/// resolve: an address-list entry then counts as covering another host, and is refused.
async fn own_addresses(target: &HostTarget) -> Vec<String> {
    let lookup = tokio::net::lookup_host((target.host.as_str(), target.port));
    match tokio::time::timeout(KEYGEN_TIMEOUT, lookup).await {
        Ok(Ok(addrs)) => addrs.map(|a| known_hosts_target(&a.ip().to_string(), target.port)).collect(),
        Ok(Err(e)) => {
            tracing::debug!(event = "server_host_key_lookup_failed", error = %e);
            Vec::new()
        }
        Err(_) => Vec::new(),
    }
}

/// Refuses when an entry for the server also covers other hosts: `ssh-keygen -R` would drop it
/// and those hosts would then accept any key on their next connection.
async fn ensure_only_this_host(file: &Path, target: &HostTarget) -> Result<(), String> {
    let name = target.known_hosts_name();
    let entries = found_entries(file, &name).await?;
    if foreign_entry(&entries, &name, &[]).is_none() {
        return Ok(());
    }
    let own = own_addresses(target).await;
    match foreign_entry(&entries, &name, &own) {
        None => Ok(()),
        Some(entry) => Err(format!(
            "known_hosts line {} also covers other hosts, so it can't be removed safely; nothing was removed",
            entry.line
        )),
    }
}

/// After the test that follows trusting, `name` may hold only the confirmed key. Any other key
/// (stored by `accept-new` from whoever answered) or an unreadable file drops every entry of
/// `name` and fails the result; the shared-entry check already passed before the first removal.
pub(crate) async fn keep_only_confirmed(
    file: &Path,
    name: &str,
    confirmed_hash: &str,
    result: TestConnectionResult,
) -> TestConnectionResult {
    let (mut message, code) = match known_fingerprints(file, name).await {
        Ok(keys) if keys.iter().all(|k| k.hash == confirmed_hash) => return result,
        Ok(_) => (OTHER_KEY_KEPT.to_string(), "host_key_changed"),
        Err(e) => (format!("{UNCHECKED_KEY}: {e}"), "unknown"),
    };
    if let Err(e) = remove_known_host(file, name).await {
        tracing::warn!(event = "server_host_key_drop_failed", error = %e, "could not drop an unconfirmed host key");
        message = format!("{message}. {e}");
    }
    TestConnectionResult::failed(message, code, None)
}

/// Drops the server's own entries; nothing when one of them also covers other hosts.
pub(crate) async fn remove_this_host(file: &Path, target: &HostTarget) -> Result<(), String> {
    ensure_only_this_host(file, target).await?;
    remove_known_host(file, &target.known_hosts_name()).await
}

// ---- Commands ----------------------------------------------------------------

/// Read at call time, like ssh does.
fn user_known_hosts() -> Result<PathBuf, String> {
    crate::home::home_dir()
        .map(|home| known_hosts_file(&home))
        .ok_or_else(|| "No home folder; can't find known_hosts".to_string())
}

/// The host-key fingerprint this computer knows for a live server.
#[tauri::command]
pub async fn server_host_key(db: State<'_, Db>, id: String) -> Result<ServerHostKey, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let server = fetch_server(db.inner(), &id).await?;
    let target = host_target(&server.host, server.port)?;
    let known = known_fingerprints(&user_known_hosts()?, &target.known_hosts_name()).await?;
    Ok(ServerHostKey { known_fingerprint: pick(&known, None).map(KeyPrint::label) })
}

/// The key the server presents now, for the user to compare before trusting it.
#[tauri::command]
pub async fn preview_new_host_key(db: State<'_, Db>, id: String) -> Result<HostKeyPreview, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let server = fetch_server(db.inner(), &id).await?;
    let target = host_target(&server.host, server.port)?;
    let file = user_known_hosts()?;
    // Said before the dialog, not after the user confirmed; trust checks it again.
    ensure_only_this_host(&file, &target).await?;
    let fingerprint = new_fingerprint(&file, &target).await?;
    Ok(HostKeyPreview { fingerprint })
}

/// Removes the old known_hosts entry when the server still presents `expected_fingerprint`
/// and no entry of the server also covers other hosts, then tests again like the Test button
/// with the confirmed key type pinned (the result is recorded on the row; the probe's
/// `accept-new` saves the new key). A stored key other than the confirmed one is dropped again
/// and fails the test. A changed key, a shared entry, a failed read or a key type that can't be
/// pinned removes nothing.
#[tauri::command]
pub async fn trust_new_host_key(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    expected_fingerprint: String,
) -> Result<TestConnectionResult, String> {
    crate::features::require(db.inner(), FEATURE).await?;
    let server = fetch_server(db.inner(), &id).await?;
    let target = host_target(&server.host, server.port)?;
    let expected = check_expected(&expected_fingerprint)?;
    let (confirmed_hash, algorithms) = host_key_pin(expected)?;
    let file = user_known_hosts()?;
    trust_with(expected, || new_fingerprint(&file, &target), || remove_this_host(&file, &target)).await?;
    tracing::info!(event = "server_host_key_trusted", server_id = %id);

    let result = run_ssh_probe(&app, db.inner(), &server, Some(algorithms)).await;
    let result = keep_only_confirmed(&file, &target.known_hosts_name(), confirmed_hash, result).await;
    Ok(save_test_result(db.inner(), &server, result).await)
}

#[cfg(test)]
#[path = "vps_server_host_key_tests.rs"]
mod tests;
