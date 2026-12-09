//! Stopping a sign-in CLI on Windows without closing the user's browser.
//!
//! A sign-in CLI opens the browser itself (`start`, PowerShell, or
//! ShellExecute inside `codex.exe`). A browser that was not running yet is
//! cold-started as a child of that opener, so a Job Object around the CLI would
//! take the browser in too, and ending the job on Cancel would close it. A job
//! that lets the browser out lets `node` behind the `.cmd` shim out as well.
//! So a sign-in gets no job: on stop, one snapshot is walked down from the CLI,
//! and only the CLI chain is ended — the leader (whatever its name) and the
//! processes below it whose image is one of [`CLI_IMAGES`]. A process with
//! another image is neither ended nor walked into, so a browser and its
//! renderers are spared even while their opener still lives.
//!
//! Node's own jobs end the rest: libuv puts every non-detached child in a
//! kill-on-close job that allows silent breakaway, so a helper dies with the
//! `node` ended here, while a process that helper starts (the browser) has
//! already left that job.
//!
//! Known gap: with no job, a crash of the app no longer ends a waiting sign-in
//! CLI; it waits until it ends by itself, as on macOS and Linux.

use super::{RawProc, StopOs};
use std::collections::{HashMap, HashSet};

/// Images of the sign-in CLI chain: an npm `.cmd` shim runs `cmd.exe` →
/// `node.exe`; native installs are `claude.exe` / `codex.exe` (npm Codex runs
/// node → `codex.exe`).
#[cfg_attr(not(windows), allow(dead_code))]
const CLI_IMAGES: [&str; 4] = ["cmd.exe", "node.exe", "claude.exe", "codex.exe"];

#[cfg_attr(not(windows), allow(dead_code))]
fn is_cli_image(exe_name: &str) -> bool {
    CLI_IMAGES.iter().any(|name| name.eq_ignore_ascii_case(exe_name))
}

/// `(pid, created)` of every process one stop ends: the leader first (it comes
/// from the caller's pin, so the walk works after the leader was already
/// killed), then each CLI-image process reached from it through parent links.
/// A link counts only when the child is not older than its parent (Windows
/// reuses pids) and was created before the snapshot. An exited CLI process is
/// walked through but not listed, as in `plan_stop`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn plan_cli_stop(raw: &[RawProc], taken_at: u64, leader: (u32, u64), me: u32) -> Vec<(u32, u64)> {
    let mut children: HashMap<u32, Vec<(&RawProc, u64)>> = HashMap::new();
    for r in raw.iter().filter(|r| r.pid != r.ppid && r.pid != me) {
        if let Some(created) = r.created.filter(|c| *c <= taken_at) {
            children.entry(r.ppid).or_default().push((r, created));
        }
    }
    let mut victims = vec![leader];
    let mut seen: HashSet<u32> = HashSet::from([leader.0]);
    let mut stack = vec![leader];
    while let Some((parent, parent_created)) = stack.pop() {
        for (c, created) in children.get(&parent).into_iter().flatten() {
            if *created < parent_created || !is_cli_image(&c.exe_name) || !seen.insert(c.pid) {
                continue;
            }
            if !c.exited {
                victims.push((c.pid, *created));
            }
            stack.push((c.pid, *created));
        }
    }
    victims
}

/// Snapshot, plan, pin every victim, then terminate each; how many were
/// terminated. No wait: it runs where the sign-in guard is dropped. Without a
/// readable list only the leader is ended.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn stop_cli_with<O: StopOs>(os: &O, leader: (u32, u64), me: u32) -> usize {
    let taken_at = os.now();
    let victims = match os.procs() {
        Some(raw) => plan_cli_stop(&raw, taken_at, leader, me),
        None => {
            tracing::warn!(event = "cli_tree_snapshot_failed", pid = leader.0);
            vec![leader]
        }
    };
    // Pinned before the first terminate: a freed pid must not be hit later.
    let pinned: Vec<O::Pin> = victims.iter().filter_map(|(pid, created)| os.pin(*pid, *created)).collect();
    for pin in &pinned {
        os.terminate(pin);
    }
    pinned.len()
}

/// A sign-in CLI pinned at spawn (Windows: an open handle and its creation
/// time, so its pid is not reused while the sign-in runs). Elsewhere a no-op:
/// `kill_on_drop` ends the CLI there.
pub(crate) struct CliTree {
    #[cfg(windows)]
    leader: Option<Leader>,
}

#[cfg(windows)]
struct Leader {
    pid: u32,
    created: u64,
    /// Held only to keep the pid taken.
    _process: std::os::windows::io::OwnedHandle,
}

impl CliTree {
    #[cfg(windows)]
    pub(crate) fn pin(pid: Option<u32>) -> Self {
        let leader = pid.and_then(|pid| match super::win::open_live(pid) {
            Ok((process, created)) => Some(Leader { pid, created, _process: process }),
            Err(error) => {
                tracing::warn!(event = "cli_tree_pin_failed", pid, %error);
                None
            }
        });
        Self { leader }
    }

    #[cfg(not(windows))]
    pub(crate) fn pin(_pid: Option<u32>) -> Self {
        Self {}
    }

    /// End the CLI chain; spare everything else it started.
    #[cfg(windows)]
    pub(crate) fn stop(&self) {
        if let Some(leader) = &self.leader {
            stop_cli_with(&super::win::Native, (leader.pid, leader.created), std::process::id());
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn stop(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::time::Duration;

    const T: u64 = 1_000;
    const TAKEN: u64 = 100 * T;
    const LEADER: (u32, u64) = (10, T);

    fn raw(pid: u32, ppid: u32, created: u64, exe: &str) -> RawProc {
        RawProc { pid, ppid, created: Some(created), exe_name: exe.into(), ..RawProc::default() }
    }

    fn pids_of(victims: &[(u32, u64)]) -> Vec<u32> {
        let mut pids: Vec<u32> = victims.iter().map(|(p, _)| *p).collect();
        pids.sort_unstable();
        pids
    }

    fn chain() -> Vec<RawProc> {
        vec![
            raw(10, 1, T, "cmd.exe"),
            raw(11, 10, 2 * T, "node.exe"),
            raw(12, 11, 3 * T, "codex.exe"),
            raw(13, 12, 4 * T, "chrome.exe"),
            raw(14, 13, 5 * T, "chrome.exe"),
            raw(15, 11, 3 * T, "NODE.EXE"),
        ]
    }

    #[test]
    fn walks_the_cli_chain_and_spares_the_browser() {
        let victims = plan_cli_stop(&chain(), TAKEN, LEADER, 1);
        assert_eq!(victims[0], LEADER, "the leader comes first");
        assert_eq!(pids_of(&victims), [10, 11, 12, 15], "the browser a CLI opened is spared");
        assert!(victims.contains(&(12, 3 * T)), "victims carry the creation time to pin");
    }

    #[test]
    fn does_not_descend_through_a_foreign_image() {
        let mut procs = chain();
        procs.push(raw(16, 13, 6 * T, "node.exe"));
        assert_eq!(pids_of(&plan_cli_stop(&procs, TAKEN, LEADER, 1)), [10, 11, 12, 15]);
    }

    #[test]
    fn orphan_is_not_reached() {
        let mut procs = chain();
        procs.push(raw(20, 99, 6 * T, "PING.EXE"));
        procs.push(raw(21, 99, 6 * T, "node.exe"));
        assert_eq!(pids_of(&plan_cli_stop(&procs, TAKEN, LEADER, 1)), [10, 11, 12, 15]);
    }

    #[test]
    fn pid_reuse_is_refused() {
        let unreadable = RawProc { created: None, ..raw(32, 11, 0, "node.exe") };
        let procs = vec![
            raw(11, 10, 2 * T, "node.exe"),
            raw(30, 11, T, "node.exe"),          // older than its "parent": another 11 was its parent
            raw(31, 11, TAKEN + 1, "node.exe"),  // created after the snapshot
            unreadable,                          // no creation time
            raw(33, 11, 3 * T, "node.exe"),      // the app itself
            raw(34, 34, 3 * T, "node.exe"),      // its own parent
            raw(35, 11, 2 * T, "node.exe"),      // same tick as its parent: kept
        ];
        assert_eq!(pids_of(&plan_cli_stop(&procs, TAKEN, LEADER, 33)), [10, 11, 35]);
    }

    #[test]
    fn exited_cli_process_is_walked_not_killed() {
        let mut gone = raw(11, 10, 2 * T, "node.exe");
        gone.exited = true;
        let procs = vec![gone, raw(12, 11, 3 * T, "node.exe")];
        let victims = plan_cli_stop(&procs, TAKEN, LEADER, 1);
        assert_eq!(pids_of(&victims), [10, 12], "the leader is listed although the snapshot lacks it");
    }

    #[test]
    fn custom_leader_name_is_still_stopped() {
        let procs = vec![raw(10, 1, T, "my-claude.exe"), raw(11, 10, 2 * T, "node.exe")];
        assert_eq!(pids_of(&plan_cli_stop(&procs, TAKEN, LEADER, 1)), [10, 11]);
        let cycle = vec![raw(11, 10, 2 * T, "node.exe"), raw(10, 11, T, "cmd.exe")];
        assert_eq!(pids_of(&plan_cli_stop(&cycle, TAKEN, LEADER, 1)), [10, 11], "a cycle ends");
    }

    #[derive(Default)]
    struct FakeOs {
        procs: Option<Vec<RawProc>>,
        /// Pids whose process changed between the snapshot and the pin.
        recycled: Vec<u32>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeOs {
        fn log(&self, call: String) {
            self.calls.borrow_mut().push(call);
        }
    }

    impl StopOs for FakeOs {
        type Pin = u32;

        fn now(&self) -> u64 {
            self.log("now".into());
            TAKEN
        }

        fn procs(&self) -> Option<Vec<RawProc>> {
            self.log("procs".into());
            self.procs.clone()
        }

        fn pin(&self, pid: u32, _created: u64) -> Option<u32> {
            self.log(format!("pin {pid}"));
            (!self.recycled.contains(&pid)).then_some(pid)
        }

        fn kill_job(&self, root: u32) -> bool {
            self.log(format!("job {root}"));
            true
        }

        fn terminate(&self, pin: &u32) {
            self.log(format!("terminate {pin}"));
        }

        fn wait_gone(&self, pins: &[u32], wait: Duration) {
            self.log(format!("wait {pins:?} {}ms", wait.as_millis()));
        }
    }

    #[test]
    fn stop_pins_everything_before_terminating() {
        let os = FakeOs { procs: Some(chain()), recycled: vec![12], ..FakeOs::default() };
        assert_eq!(stop_cli_with(&os, LEADER, 1), 3);
        assert_eq!(
            os.calls.borrow().as_slice(),
            ["now", "procs", "pin 10", "pin 11", "pin 12", "pin 15", "terminate 10", "terminate 11", "terminate 15"],
            "no job is used; 12 changed hands after the snapshot: never terminated"
        );

        let unreadable = FakeOs::default();
        assert_eq!(stop_cli_with(&unreadable, LEADER, 1), 1);
        assert_eq!(unreadable.calls.borrow().as_slice(), ["now", "procs", "pin 10", "terminate 10"]);
    }
}

/// Real processes, so only on the Windows CI leg. The fake CLI has the npm
/// shim shape (`cmd.exe` → `node`); `PING.EXE` stands in for the browser
/// because its image is not a CLI image.
#[cfg(all(test, windows))]
mod win_tests {
    use super::super::win::{has_exited, open_live, Native};
    use super::super::StopOs;
    use crate::commands::cli_login::TreeGuard;
    use crate::procs::HideConsole;
    use std::os::windows::io::OwnedHandle;
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::process::{Child, Command};

    /// Modes: `exit-opener` (the opener exits before the report, so the
    /// browser is orphaned), `live-opener` (it stays), `exit-cli` (the CLI
    /// exits after the report). Everything gives up by itself in 90-120 s.
    const FAKE_CLI: &str = r#"const { spawn } = require('child_process');
const mode = process.argv[2];
const idle = 'setTimeout(() => {}, 90000)';
const node = (args, opts) => spawn(process.execPath, args, opts);
const helper = node(['-e', idle], { stdio: 'ignore' });
const detached = node(['-e', idle], { stdio: 'ignore', detached: true });
const then = mode === 'live-opener' ? idle : 'process.exit(0)';
const opener = node(['-e', `const b = require('child_process').spawn('ping', ['-n', '120', '127.0.0.1'], { stdio: 'ignore', detached: true }); process.stdout.write(b.pid + '\\n', () => { ${then} });`], { stdio: ['ignore', 'pipe', 'ignore'] });
const browser = new Promise((resolve) => opener.stdout.once('data', (d) => resolve(Number(String(d).trim()))));
const gone = mode === 'live-opener' ? null : new Promise((resolve) => opener.once('exit', resolve));
Promise.all([browser, gone]).then(([b]) => {
  const report = { cli: process.pid, helper: helper.pid, detached: detached.pid, opener: opener.pid, browser: b };
  process.stdout.write(JSON.stringify(report) + '\n', () => { if (mode === 'exit-cli') process.exit(0); });
});
setTimeout(() => {}, 90000);
"#;

    /// A temp dir with the fake CLI, removed when dropped.
    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("puppeteer_cli_tree_{}_{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("fake-cli.cmd"), "@node \"%~dp0fake-cli.js\" %*\r\n").unwrap();
            std::fs::write(dir.join("fake-cli.js"), FAKE_CLI).unwrap();
            Self(dir)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A process this test started, terminated when dropped so a failed
    /// assert leaks nothing.
    struct Started(OwnedHandle);

    impl Started {
        /// The spawned leader: its pid cannot be another process, since the
        /// `Child` still holds its handle. Returns its creation time too.
        fn leader(pid: u32) -> (Self, u64) {
            let (process, created) = open_live(pid).unwrap_or_else(|e| panic!("open {pid}: {e}"));
            (Self(process), created)
        }

        /// A process below the leader, refused unless it is not older than the
        /// leader (a reused pid). Compared with the leader's creation time, not
        /// a clock read here: both are stamped by the kernel the same way,
        /// while a precise clock read can be later than a creation time taken
        /// from the coarser tick.
        fn new(pid: u32, leader_created: u64) -> Self {
            let (process, created) = open_live(pid).unwrap_or_else(|e| panic!("open {pid}: {e}"));
            assert!(created >= leader_created, "{pid} is a process this test started");
            Self(process)
        }

        fn exits_within(&self, millis: u64) -> bool {
            Native.wait_gone(std::slice::from_ref(&self.0), Duration::from_millis(millis));
            has_exited(&self.0)
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            Native.terminate(&self.0);
        }
    }

    struct Run {
        child: Child,
        /// Taken to drop it, as the sign-ins drop theirs.
        guard: Option<TreeGuard>,
        leader: Started,
        /// `None` in `exit-cli` (it may be gone before it is opened).
        cli: Option<Started>,
        helper: Option<Started>,
        detached: Started,
        /// Only in `live-opener`.
        opener: Option<Started>,
        browser: Started,
        _fixture: Fixture,
    }

    /// Spawn the fake CLI as the sign-ins do and read its report.
    async fn start(mode: &str) -> Run {
        let fixture = Fixture::new();
        let mut cmd = Command::new(fixture.0.join("fake-cli.cmd"));
        cmd.arg(mode).stdin(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true);
        cmd.hide_console();
        let mut child = cmd.spawn().expect("node on PATH");
        let guard = TreeGuard::adopt(child.id());
        let (leader, born) = Started::leader(child.id().unwrap());
        let stdout = child.stdout.take().unwrap();
        let line = tokio::time::timeout(Duration::from_secs(20), BufReader::new(stdout).lines().next_line())
            .await
            .expect("the fake CLI reported")
            .unwrap()
            .expect("a line");
        let report: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        let pid = |key: &str| {
            report[key].as_u64().and_then(|p| u32::try_from(p).ok()).unwrap_or_else(|| panic!("{key} in {line}"))
        };
        let cli_alive = mode != "exit-cli";
        Run {
            cli: cli_alive.then(|| Started::new(pid("cli"), born)),
            helper: cli_alive.then(|| Started::new(pid("helper"), born)),
            detached: Started::new(pid("detached"), born),
            opener: (mode == "live-opener").then(|| Started::new(pid("opener"), born)),
            browser: Started::new(pid("browser"), born),
            child,
            guard: Some(guard),
            leader,
            _fixture: fixture,
        }
    }

    fn assert_cli_gone(run: &Run) {
        assert!(run.leader.exits_within(5_000), "the leader (cmd.exe) is gone");
        assert!(run.cli.as_ref().unwrap().exits_within(5_000), "node behind the shim is gone");
        assert!(run.helper.as_ref().unwrap().exits_within(5_000), "its helper is gone");
        assert!(run.detached.exits_within(5_000), "its detached helper is gone");
    }

    #[tokio::test]
    async fn cancel_stops_the_shim_node_and_helpers() {
        let mut run = start("live-opener").await;
        // The cancel arm kills the leader before the guard drops.
        run.child.kill().await.unwrap();
        drop(run.guard.take());
        assert_cli_gone(&run);
        assert!(run.opener.as_ref().unwrap().exits_within(5_000), "the opener (node) is gone");
        assert!(!run.browser.exits_within(500), "the browser survives this stop order too");
    }

    #[tokio::test]
    async fn cold_started_browser_survives_cancel() {
        let mut run = start("exit-opener").await;
        // Timeout and screen close drop the guard while the leader lives.
        drop(run.guard.take());
        assert_cli_gone(&run);
        assert!(!run.browser.exits_within(500), "the browser the CLI opened is spared");
    }

    #[tokio::test]
    async fn browser_survives_while_its_opener_is_alive() {
        let mut run = start("live-opener").await;
        drop(run.guard.take());
        assert!(run.opener.as_ref().unwrap().exits_within(5_000), "the opener is gone");
        assert!(!run.browser.exits_within(500), "the browser is neither ended nor walked into");
    }

    #[tokio::test]
    async fn sign_in_has_no_job_to_close() {
        let mut run = start("exit-opener").await;
        let leader_pid = run.child.id().unwrap();
        // With a job, this call (the stand-in for an app crash) would end it all.
        assert!(!crate::runs::process_tree::kill(leader_pid), "a sign-in registers no job");
        assert!(!run.browser.exits_within(500), "the browser survives");
        assert!(
            !run.cli.as_ref().unwrap().exits_within(0),
            "known gap: without a job the CLI also outlives a crash"
        );
        drop(run.guard.take());
    }

    #[tokio::test]
    async fn cli_that_exits_leaves_its_leftovers() {
        let mut run = start("exit-cli").await;
        let status = tokio::time::timeout(Duration::from_secs(20), run.child.wait()).await.expect("the CLI exited");
        assert!(status.unwrap().success());
        let mut guard = run.guard.take().unwrap();
        guard.exited();
        drop(guard);
        assert!(!run.browser.exits_within(500), "the browser survives");
        assert!(!run.detached.exits_within(0), "a detached leftover survives");
    }
}
