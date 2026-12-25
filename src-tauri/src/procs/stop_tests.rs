//! Stop real process trees through the public `procs` API, on every OS: `ps` +
//! signals on Unix, the Toolhelp snapshot + `TerminateProcess` on Windows
//! (`win_ps`). Each test starts a `node` leader that starts a `node` sleeper.

use super::dev_servers::{clean_env, log_path, DevServer, DevServers};
use super::win_ps::{sanitize, to_rows, RawProc};
use super::{ps, terminate, terminate_blocking, ProcKind, ProcSpec, ProcTracker};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

/// Starts a sleeper, prints its pid, idles. Both give up on their own after
/// 90 s, so nothing outlives a test run for long even if the cleanup fails.
/// On Windows Node puts a child that is not `detached` in its own kill-on-close
/// job, so the sleeper would die with the leader whatever Puppeteer does; a
/// detached one stays the leader's child (same parent link) but outlives it, as
/// on Unix. On Unix `detached` would move it out of the leader's group.
const LEADER: &str = r#"
const c = require('child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 90000)'], { stdio: 'ignore', detached: process.platform === 'win32' });
process.stdout.write(c.pid + '\n');
setTimeout(() => {}, 90000);
"#;
const STALE: &str = "Mon Jan 1 00:00:00 2001";

/// Stops what a test started even when an assert fails first. By stamp, so a
/// pid the OS has reused since is never hit.
#[derive(Default)]
struct Cleanup(Vec<(u32, String)>);

impl Cleanup {
    /// Remember `pid` (just started by this test); its stamp.
    fn add(&mut self, pid: u32) -> String {
        let start = ps::snapshot()
            .unwrap_or_default()
            .into_iter()
            .find(|r| r.pid == pid && !r.is_zombie())
            .map(|r| r.start)
            .unwrap_or_else(|| panic!("{pid} is running"));
        self.0.push((pid, start.clone()));
        start
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        terminate_blocking(&self.0, &[], true, Duration::ZERO);
    }
}

/// The leader, killed when dropped, in its own process group on Unix.
fn spawn_leader() -> Child {
    let mut cmd = Command::new("node");
    cmd.arg("-e")
        .arg(LEADER)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::runs::sidecar::detach_process_group(&mut cmd);
    cmd.spawn().expect("node on PATH")
}

async fn sleeper_pid(leader: &mut Child) -> u32 {
    let stdout = leader.stdout.take().unwrap();
    let line = tokio::time::timeout(Duration::from_secs(20), BufReader::new(stdout).lines().next_line())
        .await
        .expect("the leader printed its sleeper's pid")
        .unwrap()
        .expect("a line");
    line.trim().parse().unwrap()
}

fn alive(pid: u32, start: &str) -> bool {
    ps::snapshot().unwrap_or_default().iter().any(|r| r.pid == pid && r.start == start && !r.is_zombie())
}

/// Every `(pid, start)` gone within 5 s.
async fn gone(pids: &[(u32, String)]) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if !pids.iter().any(|(p, s)| alive(*p, s)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn reap(leader: &mut Child) {
    let _ = tokio::time::timeout(Duration::from_secs(5), leader.wait()).await;
}

#[tokio::test]
async fn terminate_stops_a_node_tree() {
    let mut cleanup = Cleanup::default();
    let mut leader = spawn_leader();
    let pid = leader.id().unwrap();
    cleanup.add(pid);
    let sleeper = sleeper_pid(&mut leader).await;
    cleanup.add(sleeper);

    let t = ProcTracker::default();
    let _guard = t.register(ProcSpec::new(ProcKind::Probe, "p"), pid);
    let deadline = Instant::now() + Duration::from_secs(20);
    let target = loop {
        t.apply_sample(&ps::snapshot().expect("process list"));
        let target = t.targets(None).pop();
        if let Some(target) = target.filter(|t| t.pids.iter().any(|(p, _)| *p == sleeper)) {
            break target;
        }
        assert!(Instant::now() < deadline, "the tracker never saw the sleeper");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(target.groups, [pid], "the leader's group (Unix) or tree (Windows)");

    let n = terminate(target.pids.clone(), target.groups.clone(), false, Duration::from_secs(2)).await;

    assert!(n >= 2, "leader and sleeper matched: {n}");
    reap(&mut leader).await;
    assert!(gone(&target.pids).await, "the whole tree is gone: {:?}", target.pids);
}

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn dev_server_stop_ends_its_tree() {
    let dir = std::env::temp_dir().join(format!("puppeteer-stop-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    // macOS tmp is a symlink; lsof reports resolved paths.
    let root = TempRoot(std::fs::canonicalize(&dir).unwrap());
    let entry = DevServer {
        name: "web".into(),
        command: "node".into(),
        args: vec!["-e".into(), LEADER.into()],
        cwd: ".".into(),
        port: None,
        description: None,
    };
    let servers = DevServers::default();
    let mut cleanup = Cleanup::default();
    let pid = servers.start(&root.0, &entry, clean_env(std::env::vars_os()), None).await.unwrap();
    cleanup.add(pid);
    let log = log_path(&root.0, "web");
    let deadline = Instant::now() + Duration::from_secs(20);
    let sleeper: u32 = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if let Some(pid) = text.lines().next().and_then(|l| l.trim().parse().ok()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "the server never logged its sleeper: {text:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    cleanup.add(sleeper);
    let started = cleanup.0.clone();

    let n = servers.stop(&root.0, &entry).await.unwrap();

    assert!(n >= 1, "the server matched: {n}");
    assert!(gone(&started).await, "server and sleeper are gone: {started:?}");
}

#[tokio::test]
async fn stopping_one_process_leaves_its_children() {
    let mut cleanup = Cleanup::default();
    let mut leader = spawn_leader();
    let pid = leader.id().unwrap();
    let leader_start = cleanup.add(pid);
    let sleeper = sleeper_pid(&mut leader).await;
    let sleeper_start = cleanup.add(sleeper);

    let n = terminate(vec![(pid, leader_start.clone())], vec![], false, Duration::from_secs(2)).await;

    assert_eq!(n, 1);
    reap(&mut leader).await;
    assert!(gone(&[(pid, leader_start)]).await, "the leader is gone");
    assert!(alive(sleeper, &sleeper_start), "its child was not asked to stop");
}

#[tokio::test]
async fn a_stale_stamp_is_never_signalled() {
    let mut cleanup = Cleanup::default();
    let mut leader = spawn_leader();
    let pid = leader.id().unwrap();
    let leader_start = cleanup.add(pid);
    let sleeper = sleeper_pid(&mut leader).await;
    let sleeper_start = cleanup.add(sleeper);

    let n = terminate(vec![(pid, STALE.into())], vec![pid], true, Duration::ZERO).await;

    assert_eq!(n, 0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(pid, &leader_start), "another process's pid is never signalled");
    assert!(alive(sleeper, &sleeper_start));
}

/// Windows keeps a dead parent's pid in its children's rows; the tracker must
/// not follow that link to whatever process has the pid now.
#[test]
fn tracker_never_adopts_a_stale_parent_link() {
    // 2026-10-06T10:01:02Z in FILETIME ticks.
    const T: u64 = 116_444_736_000_000_000 + 1_791_280_862 * 10_000_000;
    const SEC: u64 = 10_000_000;
    let t = ProcTracker::default();
    let _guard = t.register(ProcSpec::new(ProcKind::Probe, "p"), 100);
    let raw = vec![
        RawProc { pid: 100, ppid: 4, created: Some(T + 50 * SEC), exe_name: "node.exe".into(), ..RawProc::default() },
        // Started long before 100 by a parent that had pid 100 back then.
        RawProc { pid: 200, ppid: 100, created: Some(T + 10 * SEC), exe_name: "explorer.exe".into(), ..RawProc::default() },
    ];
    let now = T + 100 * SEC;

    t.apply_sample(&to_rows(&sanitize(raw, now), now));

    let pids: Vec<u32> = t.view()[0].processes.iter().map(|r| r.pid).collect();
    assert_eq!(pids, [100]);
}

/// `sh -c script` with `arg` as `$1`, leading its own group (as a run sidecar
/// does), killed when dropped. It prints `ready` once its trap is set.
#[cfg(unix)]
async fn spawn_sh_group(script: &str, arg: &str) -> Child {
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(script)
        .arg("sh")
        .arg(arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::runs::sidecar::detach_process_group(&mut cmd);
    let mut child = cmd.spawn().expect("sh");
    let stdout = child.stdout.take().unwrap();
    let line = tokio::time::timeout(Duration::from_secs(20), BufReader::new(stdout).lines().next_line())
        .await
        .expect("the script got ready")
        .unwrap();
    assert_eq!(line.as_deref(), Some("ready"));
    child
}

/// No live process of `pgid` within 5 s.
#[cfg(unix)]
async fn group_gone(pgid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rows = ps::snapshot().unwrap_or_default();
        if !rows.iter().any(|r| r.pgid == pgid && !r.is_zombie()) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the registry holds for a run whose sidecar is `child`.
#[cfg(unix)]
fn run_handles(child: Child) -> crate::runs::RunHandles {
    use std::sync::Arc;
    use tokio::sync::Mutex;
    crate::runs::RunHandles {
        proc: None,
        pgid: child.id(),
        child,
        stdin: None,
        session_id: Arc::new(Mutex::new(None)),
        log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
        broker_run: None,
        ssh_access: None,
        claude_account_id: None,
        codex_account_id: None,
        turn_gate: crate::runs::TurnGate::default(),
        generation: crate::runs::generation::next(),
    }
}

/// A temp dir with the path of a mark file in it.
#[cfg(unix)]
fn mark_dir() -> (TempRoot, PathBuf) {
    let dir = std::env::temp_dir().join(format!("puppeteer-quit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mark = dir.join("term");
    (TempRoot(dir), mark)
}

#[cfg(unix)]
#[tokio::test]
async fn quit_sends_a_run_group_sigterm_first() {
    use super::quit::stop_runs;
    let (_root, mark) = mark_dir();
    let mut cleanup = Cleanup::default();
    let leader = spawn_sh_group(
        r#"trap 'echo term > "$1"; exit 0' TERM; echo ready; while :; do sleep 0.1; done"#,
        mark.to_str().unwrap(),
    )
    .await;
    let pgid = leader.id().unwrap();
    cleanup.add(pgid);

    let t = ProcTracker::default();
    let _guard = t.register(ProcSpec::new(ProcKind::Run, "Session"), pgid);
    t.apply_sample(&ps::snapshot().expect("process list"));
    let targets = t.targets(None);
    assert!(targets.iter().any(|t| t.groups.contains(&pgid)), "the run is a tracker target: {targets:?}");

    // The group is a tracker target and a registry run, as for a live run on
    // quit. A long grace: only the order is under test.
    let runs = vec![run_handles(leader)];
    let n = tokio::task::spawn_blocking(move || stop_runs(runs, targets, Duration::from_secs(10))).await.unwrap();

    assert!(mark.exists(), "the run's group got SIGTERM before any SIGKILL");
    assert!(n >= 1, "the leader matched: {n}");
    assert!(group_gone(pgid).await, "the run's group is gone");
}

#[cfg(unix)]
#[tokio::test]
async fn quit_kills_a_run_group_that_ignores_sigterm() {
    use super::quit::{stop_runs, QUIT_GRACE};
    let mut cleanup = Cleanup::default();
    let leader = spawn_sh_group("trap '' TERM; echo ready; while :; do sleep 0.1; done", "").await;
    let pgid = leader.id().unwrap();
    cleanup.add(pgid);

    // Registry only: a run the last sample missed.
    let runs = vec![run_handles(leader)];
    let started = Instant::now();
    let n = tokio::task::spawn_blocking(move || stop_runs(runs, Vec::new(), QUIT_GRACE)).await.unwrap();
    let elapsed = started.elapsed();

    assert!(elapsed >= QUIT_GRACE, "the group had the grace first: {elapsed:?}");
    assert!(n >= 1, "the leader matched: {n}");
    assert!(group_gone(pgid).await, "SIGKILL after the grace");
}

/// A sidecar exits on SIGTERM at once; its CLI, in the same group, still gets
/// the grace to finish writing.
#[cfg(unix)]
#[tokio::test]
async fn quit_gives_the_cli_the_grace_when_its_sidecar_exits_first() {
    use super::quit::stop_runs;
    let (_root, mark) = mark_dir();
    let mut cleanup = Cleanup::default();
    // The inner `sh` stands for the CLI: on SIGTERM it needs 0.5 s to write.
    let leader = spawn_sh_group(
        r#"sh -c 'trap "sleep 0.5; echo term > \"\$1\"; exit 0" TERM; echo ready; while :; do sleep 0.1; done' sh "$1" & wait"#,
        mark.to_str().unwrap(),
    )
    .await;
    let pgid = leader.id().unwrap();
    cleanup.add(pgid);

    // Registry only: a run the last sample missed.
    let runs = vec![run_handles(leader)];
    let n = tokio::task::spawn_blocking(move || stop_runs(runs, Vec::new(), Duration::from_secs(10))).await.unwrap();

    assert!(mark.exists(), "the CLI finished before any SIGKILL");
    assert!(n >= 2, "sidecar and CLI matched: {n}");
    assert!(group_gone(pgid).await, "the run's group is gone");
}
