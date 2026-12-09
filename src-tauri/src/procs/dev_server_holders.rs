//! Who a dev server is, per OS: the processes writing its log.
//!
//! - macOS: `lsof` on the log;
//! - Linux: `/proc/*/fd` + `fdinfo` (`dev_server_proc`), no `lsof` needed;
//!   a list of servers walks `/proc` once;
//! - Windows: the `node` (or command) processes holding the log open, from the
//!   Restart Manager (`dev_server_rm`); never the port owner. A list asks about
//!   every log under one time budget and reads the snapshot once. Stop ends
//!   each holder with its tree, and only while its pid still belongs to the
//!   process found (its creation stamp is re-checked).
//!
//! Three answers: `Some(pids)`, `Some([])` (none), `None` (cannot tell). Start
//! goes on when it cannot tell, Stop then needs the copy this app started.

use super::dev_servers::DevServer;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// `lsof -F pa` output → pids holding the file open for writing (`w` / `u`
/// access); a reader such as `tail -f` is not one. Never pid 1 or `me`.
#[cfg_attr(any(target_os = "linux", windows), allow(dead_code))]
fn parse_lsof(out: &str, me: u32) -> Vec<u32> {
    let mut pids = BTreeSet::new();
    let mut pid = 0u32;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.trim().parse().unwrap_or(0);
        } else if let Some(mode) = line.strip_prefix('a') {
            if mode.contains(['w', 'u']) && pid > 1 && pid != me {
                pids.insert(pid);
            }
        }
    }
    pids.into_iter().collect()
}

#[cfg(not(any(target_os = "linux", windows)))]
async fn lsof_writers(file: &Path) -> Option<Vec<u32>> {
    use super::HideConsole;
    const LSOF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    let out = tokio::process::Command::new("lsof").hide_console()
        .args(["-F", "pa", "--"])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(LSOF_TIMEOUT, out).await.ok()?.ok()?;
    // lsof exits 1 when nobody has the file open; anything else means it cannot tell.
    match out.status.code() {
        Some(0) | Some(1) => Some(parse_lsof(&String::from_utf8_lossy(&out.stdout), std::process::id())),
        _ => None,
    }
}

/// Pids writing `file`, `entry`'s log: the processes its launch command
/// started. `Some([])` when none, `None` when this system cannot tell.
pub(super) async fn log_writers(file: &Path, entry: &DevServer) -> Option<Vec<u32>> {
    if !file.exists() {
        return Some(Vec::new());
    }
    #[cfg(target_os = "linux")]
    {
        let _ = entry;
        let file = file.to_path_buf();
        let lookup = move || super::dev_server_proc::log_writers_many(std::slice::from_ref(&file))?.pop();
        tokio::task::spawn_blocking(lookup).await.ok().flatten()
    }
    #[cfg(windows)]
    {
        let found = rm_lookup(vec![(file.to_path_buf(), entry.command.clone())]).await.pop().flatten();
        found.map(|servers| servers.into_iter().map(|(pid, _)| pid).collect())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = entry;
        lsof_writers(file).await
    }
}

/// The Restart Manager servers (`(pid, created ticks)`) of each `(log,
/// command)`, all within one 5 s budget; a row that did not answer in time
/// reads `None`.
#[cfg(windows)]
async fn rm_lookup(logs: Vec<(PathBuf, String)>) -> Vec<Option<Vec<(u32, u64)>>> {
    const RM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    let rows = logs.len();
    let lookup = tokio::task::spawn_blocking(move || super::dev_server_rm::log_writers_many(logs, RM_TIMEOUT));
    // The lookups stop at RM_TIMEOUT; the rest is the snapshot.
    match tokio::time::timeout(2 * RM_TIMEOUT, lookup).await {
        Ok(Ok(found)) => found,
        _ => vec![None; rows],
    }
}

/// [`log_writers`] for Stop: each pid with the stamp its process must still
/// have when Stop reads the process list (Windows: the creation time found at
/// lookup, so a pid reused since then is spared), an empty stamp elsewhere.
pub(super) async fn stop_writers(file: &Path, entry: &DevServer) -> Option<Vec<(u32, String)>> {
    #[cfg(windows)]
    {
        if !file.exists() {
            return Some(Vec::new());
        }
        let found = rm_lookup(vec![(file.to_path_buf(), entry.command.clone())]).await.pop().flatten()?;
        Some(super::dev_server_rm::stamped(&found))
    }
    #[cfg(not(windows))]
    {
        let pids = log_writers(file, entry).await?;
        Some(pids.into_iter().map(|pid| (pid, String::new())).collect())
    }
}

/// [`log_writers`] of each log with its entry, in order. Linux walks `/proc`
/// once and Windows asks about every log under one budget; elsewhere it is one
/// lookup per log.
pub(super) async fn log_writers_many(logs: &[PathBuf], entries: &[DevServer]) -> Vec<Option<Vec<u32>>> {
    #[cfg(any(target_os = "linux", windows))]
    {
        let exists: Vec<bool> = logs.iter().map(|l| l.exists()).collect();
        let live: Vec<(PathBuf, String)> = logs
            .iter()
            .zip(entries)
            .zip(&exists)
            .filter(|(_, e)| **e)
            .map(|((l, entry), _)| (l.clone(), entry.command.clone()))
            .collect();
        #[cfg(target_os = "linux")]
        let found: Vec<Option<Vec<u32>>> = {
            let rows = live.len();
            let live: Vec<PathBuf> = live.into_iter().map(|(l, _)| l).collect();
            let found = tokio::task::spawn_blocking(move || super::dev_server_proc::log_writers_many(&live)).await;
            match found.ok().flatten() {
                Some(found) => found.into_iter().map(Some).collect(),
                None => vec![None; rows],
            }
        };
        #[cfg(windows)]
        let found: Vec<Option<Vec<u32>>> = rm_lookup(live)
            .await
            .into_iter()
            .map(|row| row.map(|servers| servers.into_iter().map(|(pid, _)| pid).collect()))
            .collect();
        let mut found = found.into_iter();
        exists.iter().map(|e| if *e { found.next().flatten() } else { Some(Vec::new()) }).collect()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let mut out = Vec::with_capacity(logs.len());
        for (log, entry) in logs.iter().zip(entries) {
            out.push(log_writers(log, entry).await);
        }
        out
    }
}

/// Pids listening on `port`, to name the owner when a port is taken; `None`
/// when this system cannot tell (macOS: the probe alone).
async fn port_owners(port: u16) -> Option<Vec<u32>> {
    #[cfg(target_os = "linux")]
    {
        tokio::task::spawn_blocking(move || super::dev_server_proc::port_owners(port)).await.ok().flatten()
    }
    #[cfg(windows)]
    {
        super::dev_server_netstat::port_owners(port).await
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = port;
        None
    }
}

fn port_taken_message(name: &str, port: u16, owners: Option<&[u32]>) -> String {
    let owner = match owners {
        Some(p) if !p.is_empty() => format!(" (pid {})", p.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")),
        _ => String::new(),
    };
    format!("Port {port} is already in use by a process Puppeteer did not start{owner}, so \"{name}\" would not come up.")
}

/// The refusal when something Puppeteer did not start answers on `port`.
pub(super) async fn port_taken(name: &str, port: u16) -> String {
    port_taken_message(name, port, port_owners(port).await.as_deref())
}

fn already_running(entry: &DevServer, pids: &[u32]) -> String {
    let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
    format!(
        "\"{}\" is already running (pid {}{}). A second copy would fight for the same port and log.",
        entry.name,
        pids.join(", "),
        entry.port.map(|p| format!(", port {p}")).unwrap_or_default()
    )
}

/// `live`: the pid of the copy started here; `writers`: [`log_writers`].
/// When the writers are unknown, Start goes on: the port check after this one
/// still refuses a copy that listens.
pub(super) fn not_running(entry: &DevServer, live: Option<u32>, writers: Option<Vec<u32>>) -> Result<(), String> {
    if let Some(pid) = live {
        return Err(already_running(entry, &[pid]));
    }
    match writers {
        Some(pids) if !pids.is_empty() => Err(already_running(entry, &pids)),
        Some(_) => Ok(()),
        None => {
            // Start truncates the log: a copy nobody could see loses its output.
            tracing::warn!(event = "dev_server_start_unchecked", server = %entry.name, "cannot tell who writes the log; starting anyway");
            Ok(())
        }
    }
}

fn cannot_find(name: &str, mac: bool) -> String {
    let why = if mac { "lsof is not available" } else { "this system does not show which process writes its log" };
    format!("Cannot find the processes of \"{name}\": {why}.")
}

/// What Stop signals: the log writers plus the copy started here (`own`).
pub(super) fn stop_targets(entry: &DevServer, own: Option<u32>, writers: Option<Vec<u32>>) -> Result<Vec<u32>, String> {
    if writers.is_none() && own.is_none() {
        return Err(cannot_find(&entry.name, cfg!(not(any(target_os = "linux", windows)))));
    }
    let mut pids = writers.unwrap_or_default();
    if let Some(p) = own.filter(|p| !pids.contains(p)) {
        pids.push(p);
    }
    if pids.is_empty() {
        return Err(format!("\"{}\" is not running from its declared command.", entry.name));
    }
    Ok(pids)
}

/// The pids Stop ends with their whole tree: on Windows every target (a holder
/// may be the `pnpm` root of a `cmd` and `node`), elsewhere only the copy started
/// here (the writers there already are every process of the tree).
pub(super) fn stop_groups(own: Option<u32>, pids: &[u32], windows: bool) -> Vec<u32> {
    let mut groups = if windows { pids.to_vec() } else { Vec::new() };
    if let Some(p) = own.filter(|p| !groups.contains(p)) {
        groups.push(p);
    }
    groups
}

/// What Stop hands `terminate`: [`stop_targets`] each with its stamp from
/// `writers` ([`stop_writers`]), and [`stop_groups`]. The copy started here
/// keeps an empty stamp unless it is also a writer.
pub(super) fn stop_plan(
    entry: &DevServer,
    own: Option<u32>,
    writers: Option<Vec<(u32, String)>>,
    windows: bool,
) -> Result<(Vec<(u32, String)>, Vec<u32>), String> {
    let pids = stop_targets(entry, own, writers.as_ref().map(|w| w.iter().map(|(pid, _)| *pid).collect()))?;
    let groups = stop_groups(own, &pids, windows);
    let stamp = |pid: u32| writers.iter().flatten().find(|(p, _)| *p == pid).map(|(_, s)| s.clone()).unwrap_or_default();
    Ok((pids.iter().map(|pid| (*pid, stamp(*pid))).collect(), groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> DevServer {
        DevServer { name: "web".into(), command: "pnpm".into(), args: vec!["dev".into()], cwd: ".".into(), port: Some(5173), description: None }
    }

    #[test]
    fn lsof_writers_only() {
        let out = "p100\nf1\naw\nf2\nau\np200\nf3\nar\np1\naw\np300\nf9\nau\n";
        assert_eq!(parse_lsof(out, 300), [100]);
    }

    // Unknown no longer refuses: a live copy or a writer still does, and the
    // port check that follows refuses one that listens.
    #[test]
    fn start_goes_on_when_nobody_can_tell() {
        let e = web();
        assert!(not_running(&e, None, Some(vec![])).is_ok());
        assert!(not_running(&e, None, Some(vec![42])).unwrap_err().contains("already running"));
        assert!(not_running(&e, Some(7), None).unwrap_err().contains("already running"));
        assert!(not_running(&e, Some(7), Some(vec![])).unwrap_err().contains("pid 7"));
        assert!(not_running(&e, None, None).is_ok());
    }

    // Started here, then started again while the lookup cannot tell: the live
    // pid refuses the second copy.
    #[test]
    fn start_twice_with_an_unknown_lookup() {
        let e = web();
        assert!(not_running(&e, None, None).is_ok(), "first start");
        let err = not_running(&e, Some(4242), None).unwrap_err();
        assert!(err.contains("already running") && err.contains("4242") && !err.contains("lsof"), "{err}");
    }

    #[test]
    fn stop_targets_writers_and_the_own_copy() {
        let e = web();
        assert_eq!(stop_targets(&e, Some(7), Some(vec![9, 7])).unwrap(), [9, 7]);
        assert_eq!(stop_targets(&e, Some(7), None).unwrap(), [7]);
        assert_eq!(stop_targets(&e, None, Some(vec![9])).unwrap(), [9]);
        let err = stop_targets(&e, None, Some(vec![])).unwrap_err();
        assert!(err.contains("not running from its declared command"), "{err}");
        let err = stop_targets(&e, None, None).unwrap_err();
        assert!(err.starts_with("Cannot find the processes of \"web\""), "{err}");
    }

    #[test]
    fn windows_stop_ends_every_holder_with_its_tree() {
        assert_eq!(stop_groups(Some(7), &[9, 7], true), [9, 7]);
        assert_eq!(stop_groups(None, &[9, 11], true), [9, 11]);
        assert_eq!(stop_groups(Some(7), &[9], true), [9, 7]);
        assert_eq!(stop_groups(Some(7), &[9, 7], false), [7], "Unix: the writers stay plain pids");
        assert!(stop_groups(None, &[9], false).is_empty());
    }

    #[test]
    fn stop_plan_stamps_holders_not_the_own_copy() {
        let e = web();
        let writers = Some(vec![(9, "S9".to_string()), (7, "S7".to_string())]);
        let (targets, groups) = stop_plan(&e, Some(7), writers, true).unwrap();
        assert_eq!(targets, [(9, "S9".to_string()), (7, "S7".to_string())], "the own copy, also a holder, keeps its stamp");
        assert_eq!(groups, [9, 7]);
        let (targets, groups) = stop_plan(&e, Some(7), Some(vec![(9, "S9".to_string())]), true).unwrap();
        assert_eq!(targets, [(9, "S9".to_string()), (7, String::new())]);
        assert_eq!(groups, stop_groups(Some(7), &[9, 7], true));
        let (targets, _) = stop_plan(&e, Some(7), None, true).unwrap();
        assert_eq!(targets, [(7, String::new())]);
    }

    #[test]
    fn unix_stop_plan_keeps_empty_stamps() {
        let e = web();
        let writers = Some(vec![(9, String::new()), (7, String::new())]);
        let (targets, groups) = stop_plan(&e, Some(7), writers, false).unwrap();
        assert_eq!(targets, [(9, String::new()), (7, String::new())]);
        assert_eq!(groups, [7]);
    }

    #[test]
    fn stop_plan_fails_as_stop_targets() {
        let e = web();
        assert_eq!(stop_plan(&e, None, None, true).unwrap_err(), stop_targets(&e, None, None).unwrap_err());
        assert_eq!(stop_plan(&e, None, Some(vec![]), true).unwrap_err(), stop_targets(&e, None, Some(vec![])).unwrap_err());
    }

    // The holder found at lookup (pid 9, with child 10) exits and Windows hands
    // pid 9 to a new process before Stop reads the list: neither it nor its
    // tree is ended. The same pid with the same creation still is.
    #[test]
    fn a_holder_pid_reused_before_stop_is_spared_with_its_tree() {
        use crate::procs::win_ps::{plan_stop, stamp, WinProc};
        const FOUND: u64 = 134_000_000_000_000_000;
        let proc = |pid: u32, ppid: u32, created: u64| WinProc {
            pid,
            ppid,
            created,
            start: stamp(created).unwrap(),
            command: "node.exe".into(),
            rss_bytes: 0,
            cpu_ticks: 0,
            exited: false,
        };
        let writers = Some(super::super::dev_server_rm::stamped(&[(9, FOUND)]));
        let (targets, groups) = stop_plan(&web(), None, writers, true).unwrap();
        let reused = [proc(9, 0, FOUND + 30_000_000), proc(10, 9, FOUND + 40_000_000)];
        let plan = plan_stop(&reused, &targets, &groups, 1);
        assert!(plan.victims.is_empty() && plan.roots.is_empty(), "{plan:?}");
        let same = [proc(9, 0, FOUND), proc(10, 9, FOUND + 10_000_000)];
        let plan = plan_stop(&same, &targets, &groups, 1);
        assert_eq!(plan.roots, [9]);
        assert_eq!(plan.victims, [(9, FOUND), (10, FOUND + 10_000_000)]);
    }

    #[test]
    fn cannot_find_names_lsof_only_on_macos() {
        assert!(cannot_find("web", true).contains("lsof is not available"));
        let other = cannot_find("web", false);
        assert!(!other.contains("lsof") && other.contains("does not show"), "{other}");
        assert!(!other.contains("not running"), "distinct from the not-running message");
    }

    #[test]
    fn a_taken_port_names_its_owner_when_known() {
        assert_eq!(
            port_taken_message("web", 5173, Some(&[7400, 7401])),
            "Port 5173 is already in use by a process Puppeteer did not start (pid 7400, 7401), so \"web\" would not come up."
        );
        assert!(!port_taken_message("web", 5173, Some(&[])).contains("pid"));
        assert!(!port_taken_message("web", 5173, None).contains("pid"));
    }
}
