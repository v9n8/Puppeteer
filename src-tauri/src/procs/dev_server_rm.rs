//! Windows: who writes a dev server's log, from the Restart Manager
//! (`rstrtmgr.dll`), the in-process API that lists the processes holding a
//! file open. Every process of the server's tree inherits the log as its
//! output, so the `pnpm` root, its `cmd` and the `node` listener all hold it;
//! an unrelated `node` that only listens on the declared port does not.
//!
//! The Restart Manager does not tell readers from writers, so a holder counts
//! only when its image is `node` or the entry's own command (never a user
//! shell, never an editor), and when its start time equals the creation time
//! of the same pid in the process snapshot: a pid reused between the two reads
//! drops out. The matchers are pure (no `cfg`); only the API shim is
//! Windows-only. No process is started and no shell is run.
//!
//! A list asks about every log at once: one session per log (`RmGetList` names
//! the holders of all registered files together, not which file each holds),
//! all in parallel under one time budget, and one process snapshot.

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// A user shell holds the log only because it runs the command; it is never
/// the server, even when the entry's command is one.
const SHELLS: [&str; 5] = ["cmd", "powershell", "pwsh", "bash", "sh"];

/// The file name of an image path without `.exe`, lower-case.
pub(crate) fn image_stem(image: &str) -> String {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image).to_ascii_lowercase();
    name.strip_suffix(".exe").map(str::to_string).unwrap_or(name)
}

/// The image names a log holder may have: `node`, and the entry's `command`
/// unless it is a shell.
pub(crate) fn server_stems(command: &str) -> Vec<String> {
    let mut stems = vec!["node".to_string()];
    let own = image_stem(command);
    if !own.is_empty() && !stems.contains(&own) && !SHELLS.contains(&own.as_str()) {
        stems.push(own);
    }
    stems
}

/// Of `found` (`(pid, start ticks)` from the Restart Manager), the holders
/// that are the server: listed in `procs` (`(pid, created ticks, image)`) with
/// the same start time and an image named like one of `stems`. Never pid 0..=4
/// (Idle, System) or `me`. Sorted by pid.
pub(crate) fn rm_servers(
    found: &[(u32, u64)],
    procs: &[(u32, u64, String)],
    stems: &[String],
    me: u32,
) -> Vec<(u32, u64)> {
    let servers: BTreeSet<(u32, u64)> = found
        .iter()
        .filter(|(pid, _)| *pid > 4 && *pid != me)
        .filter(|(pid, start)| {
            procs.iter().any(|(p, created, image)| p == pid && created == start && stems.contains(&image_stem(image)))
        })
        .copied()
        .collect();
    servers.into_iter().collect()
}

/// The lookup from its two OS reads: `holders` (the Restart Manager answer)
/// and `procs` (the snapshot, read only when someone holds the log). `None`
/// when either cannot answer: no fallback to the port.
pub(crate) fn log_servers(
    holders: impl FnOnce() -> Option<Vec<(u32, u64)>>,
    procs: impl FnOnce() -> Option<Vec<(u32, u64, String)>>,
    command: &str,
    me: u32,
) -> Option<Vec<(u32, u64)>> {
    let found = holders()?;
    if found.is_empty() {
        return Some(Vec::new());
    }
    Some(rm_servers(&found, &procs()?, &server_stems(command), me))
}

/// [`log_servers`] of many logs: `found` holds each log's Restart Manager
/// answer, `commands` its entry's command, in the same order. The snapshot is
/// read once, and only when some log has a holder.
pub(crate) fn log_servers_many(
    found: Vec<Option<Vec<(u32, u64)>>>,
    procs: impl FnOnce() -> Option<Vec<(u32, u64, String)>>,
    commands: &[String],
    me: u32,
) -> Vec<Option<Vec<(u32, u64)>>> {
    let held = found.iter().any(|f| f.as_ref().is_some_and(|v| !v.is_empty()));
    let snapshot = if held { procs() } else { None };
    found.into_iter().zip(commands).map(|(f, command)| log_servers(|| f, || snapshot.clone(), command, me)).collect()
}

/// Stop's targets from the servers found: each pid with the stamp of its
/// creation time (the text `win_ps` compares), so Stop's own snapshot matches
/// only the same process. A creation time with no stamp drops the pid: an
/// empty stamp would match any process with that pid.
pub(crate) fn stamped(servers: &[(u32, u64)]) -> Vec<(u32, String)> {
    servers.iter().filter_map(|(pid, created)| Some((*pid, super::win_ps::stamp(*created)?))).collect()
}

/// A blocking OS read, run on its own thread by [`answers_within`].
pub(crate) type Job<T> = Box<dyn FnOnce() -> Option<T> + Send>;

/// Each job's answer, in order, all run in parallel under one budget: the
/// call returns when every job answered or `wait` has passed. A job still
/// running then reads `None` and finishes on its own (a blocking OS call cannot
/// be cancelled); a job whose thread starts after the budget never runs.
pub(crate) fn answers_within<T: Send + 'static>(jobs: Vec<Job<T>>, wait: Duration) -> Vec<Option<T>> {
    let deadline = Instant::now() + wait;
    let (tx, rx) = mpsc::channel();
    let mut out: Vec<Option<T>> = jobs.iter().map(|_| None).collect();
    for (i, job) in jobs.into_iter().enumerate() {
        let tx = tx.clone();
        let spawned = std::thread::Builder::new().name("dev-server-holders".into()).spawn(move || {
            if Instant::now() < deadline {
                let _ = tx.send((i, job()));
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(event = "dev_server_lookup_thread_failed", error = %e, "cannot tell who writes one log");
        }
    }
    drop(tx);
    let mut left = out.len();
    while left > 0 {
        // A zero wait still takes an answer that is already in.
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((i, answer)) => {
                out[i] = answer;
                left -= 1;
            }
            Err(_) => break,
        }
    }
    out
}

/// Logs whose Restart Manager lookup is still running, process-wide.
static IN_FLIGHT: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// A log's lookup in flight; dropping it (on every path, panic included)
/// frees the log for the next lookup.
pub(crate) struct Claim {
    set: &'static Mutex<BTreeSet<PathBuf>>,
    path: PathBuf,
}

/// Claims `path` in `set`; `None` while an earlier lookup of it still runs.
/// A lookup stuck in `RmGetList` keeps its session until the OS answers, so
/// a reload must not open another one for the same log: that row reads
/// `None` (cannot tell) instead.
pub(crate) fn claim(set: &'static Mutex<BTreeSet<PathBuf>>, path: &Path) -> Option<Claim> {
    let mut held = set.lock().unwrap_or_else(|e| e.into_inner());
    held.insert(path.to_path_buf()).then(|| Claim { set, path: path.to_path_buf() })
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.set.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.path);
    }
}

#[cfg(windows)]
mod run {
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    /// `CCH_RM_SESSION_KEY + 1`.
    const SESSION_KEY_CHARS: usize = 33;
    /// Holders may come and go between the size query and the read.
    const GET_LIST_TRIES: usize = 3;

    /// `FILETIME`: 100 ns ticks since 1601-01-01 UTC, split in two halves.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    /// `RM_UNIQUE_PROCESS`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmUniqueProcess {
        pid: u32,
        start: FileTime,
    }

    /// `RM_PROCESS_INFO` (layout as in windows-sys `Win32/System/RestartManager`).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmProcessInfo {
        process: RmUniqueProcess,
        app_name: [u16; 256],
        service_short_name: [u16; 64],
        app_type: i32,
        app_status: u32,
        ts_session_id: u32,
        restartable: i32,
    }

    const EMPTY: RmProcessInfo = RmProcessInfo {
        process: RmUniqueProcess { pid: 0, start: FileTime { low: 0, high: 0 } },
        app_name: [0; 256],
        service_short_name: [0; 64],
        app_type: 0,
        app_status: 0,
        ts_session_id: 0,
        restartable: 0,
    };

    // A wrong layout makes `RmGetList` write past the buffer; catch it at build time.
    const _: () = assert!(size_of::<RmProcessInfo>() == 668);
    const _: () = assert!(size_of::<RmUniqueProcess>() == 12);

    #[link(name = "rstrtmgr")]
    extern "system" {
        fn RmStartSession(session: *mut u32, flags: u32, key: *mut u16) -> u32;
        fn RmRegisterResources(
            session: u32,
            n_files: u32,
            files: *const *const u16,
            n_apps: u32,
            apps: *const RmUniqueProcess,
            n_services: u32,
            services: *const *const u16,
        ) -> u32;
        fn RmGetList(
            session: u32,
            needed: *mut u32,
            count: *mut u32,
            infos: *mut RmProcessInfo,
            reboot_reasons: *mut u32,
        ) -> u32;
        fn RmEndSession(session: u32) -> u32;
    }

    /// A session ends on every path: a user has at most 64 at once.
    struct Session(u32);

    impl Session {
        fn start() -> Option<Self> {
            let mut handle = 0u32;
            let mut key = [0u16; SESSION_KEY_CHARS];
            // SAFETY: `handle` is writable and `key` holds CCH_RM_SESSION_KEY + 1 chars.
            let rc = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
            (rc == ERROR_SUCCESS).then_some(Session(handle))
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: the handle came from `RmStartSession` and is ended once.
            unsafe { RmEndSession(self.0) };
        }
    }

    /// `(pid, start ticks)` of every process holding `path` open; `None` when
    /// the Restart Manager cannot answer.
    pub(super) fn log_holders(path: &Path) -> Option<Vec<(u32, u64)>> {
        let path = std::path::absolute(path).ok()?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let session = Session::start()?;
        let files = [wide.as_ptr()];
        // SAFETY: one NUL-terminated path that outlives the call; no apps, no services.
        let rc = unsafe { RmRegisterResources(session.0, 1, files.as_ptr(), 0, null(), 0, null()) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut infos: Vec<RmProcessInfo> = Vec::new();
        for _ in 0..GET_LIST_TRIES {
            let mut needed = 0u32;
            let mut count = u32::try_from(infos.len()).ok()?;
            let mut reasons = 0u32;
            let buf = if infos.is_empty() { null_mut() } else { infos.as_mut_ptr() };
            // SAFETY: `buf` holds `count` writable entries (or is null with 0).
            let rc = unsafe { RmGetList(session.0, &mut needed, &mut count, buf, &mut reasons) };
            match rc {
                ERROR_SUCCESS => {
                    infos.truncate(count as usize);
                    let start = |t: FileTime| (u64::from(t.high) << 32) | u64::from(t.low);
                    return Some(infos.iter().map(|i| (i.process.pid, start(i.process.start))).collect());
                }
                ERROR_MORE_DATA => infos.resize(needed as usize + 4, EMPTY),
                _ => return None,
            }
        }
        None
    }

    /// The servers (`(pid, created ticks)`) among the holders of each log,
    /// with its entry's command: every Restart Manager lookup runs in parallel
    /// within `wait` (one that did not answer in time reads `None`, cannot
    /// tell), then one snapshot serves them all.
    pub(crate) fn log_writers_many(logs: Vec<(PathBuf, String)>, wait: Duration) -> Vec<Option<Vec<(u32, u64)>>> {
        let (paths, commands): (Vec<PathBuf>, Vec<String>) = logs.into_iter().unzip();
        let jobs = paths
            .into_iter()
            .map(|p| {
                Box::new(move || {
                    let _claim = super::claim(&super::IN_FLIGHT, &p)?;
                    log_holders(&p)
                }) as super::Job<_>
            })
            .collect();
        let found = super::answers_within(jobs, wait);
        let procs = || -> Option<Vec<(u32, u64, String)>> {
            let procs = crate::procs::win_ps::procs_exact()?;
            Some(procs.into_iter().filter(|p| !p.exited).map(|p| (p.pid, p.created, p.command)).collect())
        };
        super::log_servers_many(found, procs, &commands, std::process::id())
    }

    #[cfg(test)]
    mod tests {
        use crate::procs::HideConsole;
        use std::process::{Child, Stdio};
        use std::time::{Duration, Instant};

        /// Kills the child however the test ends.
        struct Reaped(Child);

        impl Drop for Reaped {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn exited_within(child: &mut Child, wait: Duration) -> bool {
            let until = Instant::now() + wait;
            while Instant::now() < until {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        }

        // The real API: a child writing a file holds it; once reaped it does not.
        #[test]
        fn a_child_writing_a_file_is_listed_until_it_exits() {
            let dir = std::env::temp_dir().join(format!("puppeteer-rm-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("server.log");
            let out = std::fs::File::create(&file).unwrap();
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let ping = std::path::Path::new(&root).join("System32").join("PING.EXE");
            let mut child = Reaped(
                std::process::Command::new(ping)
                    .hide_console()
                    .args(["-n", "30", "127.0.0.1"])
                    .stdin(Stdio::null())
                    .stdout(out)
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            let pid = child.0.id();
            let found = super::log_holders(&file).expect("the Restart Manager answers");
            let created = crate::procs::win_ps::procs_exact().expect("the snapshot reads").into_iter().find(|p| p.pid == pid);
            let created = created.expect("ping is in the snapshot").created;
            assert!(found.contains(&(pid, created)), "the writer is listed with its exact creation ticks: {found:?}");
            let servers = super::log_writers_many(vec![(file.clone(), "ping".into())], Duration::from_secs(5));
            assert!(servers[0].as_ref().is_some_and(|s| s.contains(&(pid, created))), "ping is the server: {servers:?}");
            child.0.kill().unwrap();
            assert!(exited_within(&mut child.0, Duration::from_secs(10)), "ping ends once killed");
            let found = super::log_holders(&file).expect("the Restart Manager answers");
            assert!(!found.iter().any(|(p, _)| *p == pid), "an exited writer is not listed: {found:?}");
            drop(child);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(windows)]
pub(crate) use run::log_writers_many;

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: u64 = 10_000_000;
    const T0: u64 = 134_000_000_000_000_000;

    fn procs() -> Vec<(u32, u64, String)> {
        [
            (4, T0, "System"),
            (7400, T0 + SEC, r"C:\Program Files\nodejs\node.exe"),
            (7410, T0 + 2 * SEC, r"C:\Windows\System32\cmd.exe"),
            (7420, T0 + 3 * SEC, r"C:\Program Files\nodejs\NODE.EXE"),
            (7500, T0 + 4 * SEC, r"C:\Program Files\nodejs\node.exe"),
            (7600, T0 + 5 * SEC, r"C:\Program Files\nodejs\node.exe"),
            (8000, T0 + 6 * SEC, r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
            (8100, T0 + 7 * SEC, r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            (8200, T0 + 8 * SEC, r"C:\Program Files\Git\usr\bin\bash.exe"),
            (9000, T0 + 9 * SEC, r"C:\Program Files\Puppeteer\puppeteer.exe"),
        ]
        .into_iter()
        .map(|(p, t, i)| (p, t, i.to_string()))
        .collect()
    }

    #[test]
    fn stems_are_node_and_the_command_never_a_shell() {
        assert_eq!(server_stems("pnpm"), ["node", "pnpm"]);
        assert_eq!(server_stems(r"C:\Users\me\.bun\bin\Bun.EXE"), ["node", "bun"]);
        assert_eq!(server_stems("node"), ["node"]);
        for shell in ["cmd", "cmd.exe", "powershell", "pwsh.exe", "bash", "sh"] {
            assert_eq!(server_stems(shell), ["node"], "{shell}");
        }
    }

    // The pnpm tree holds the log: its node root and node listener count, its
    // cmd, a reading editor, a user shell, the app and System never do.
    #[test]
    fn only_node_or_the_command_with_a_matching_start_counts() {
        let found: Vec<(u32, u64)> = vec![
            (4, T0),
            (7400, T0 + SEC),
            (7410, T0 + 2 * SEC),
            (7420, T0 + 3 * SEC),
            (8000, T0 + 6 * SEC),
            (8100, T0 + 7 * SEC),
            (8200, T0 + 8 * SEC),
            (9000, T0 + 9 * SEC),
        ];
        let stems = server_stems("pnpm");
        assert_eq!(rm_servers(&found, &procs(), &stems, 9000), [(7400, T0 + SEC), (7420, T0 + 3 * SEC)]);
        let me_is_node = [(9000, T0 + 9 * SEC, "node.exe".to_string())];
        assert!(rm_servers(&[(9000, T0 + 9 * SEC)], &me_is_node, &stems, 9000).is_empty(), "never the app");
    }

    // An unrelated node listening on the declared port does not hold the log:
    // it is not the server, whatever the port says.
    #[test]
    fn a_node_that_only_holds_the_port_is_not_the_server() {
        let found = [(7400, T0 + SEC)];
        let pids = rm_servers(&found, &procs(), &server_stems("pnpm"), 9000);
        assert_eq!(pids, [(7400, T0 + SEC)]);
        assert!(!pids.iter().any(|(p, _)| *p == 7500));
        assert!(rm_servers(&[], &procs(), &server_stems("pnpm"), 9000).is_empty());
    }

    #[test]
    fn a_reused_pid_or_an_unlisted_one_drops_out() {
        let stems = server_stems("pnpm");
        assert!(rm_servers(&[(7600, T0 + 5 * SEC + 1)], &procs(), &stems, 9000).is_empty(), "start differs by one tick");
        assert!(rm_servers(&[(7700, T0)], &procs(), &stems, 9000).is_empty(), "not in the snapshot");
        assert_eq!(rm_servers(&[(7600, T0 + 5 * SEC)], &procs(), &stems, 9000), [(7600, T0 + 5 * SEC)]);
    }

    #[test]
    fn a_failed_read_is_cannot_tell_never_the_port() {
        let all = || Some(procs());
        assert_eq!(log_servers(|| None, all, "pnpm", 9000), None, "Restart Manager failed");
        assert_eq!(log_servers(|| Some(vec![(7400, T0 + SEC)]), || None, "pnpm", 9000), None, "snapshot failed");
        let unread = || -> Option<Vec<(u32, u64, String)>> { panic!("no holder, no snapshot") };
        assert_eq!(log_servers(|| Some(vec![]), unread, "pnpm", 9000), Some(vec![]));
        let found = || Some(vec![(7400, T0 + SEC), (7410, T0 + 2 * SEC)]);
        assert_eq!(log_servers(found, all, "pnpm", 9000), Some(vec![(7400, T0 + SEC)]));
    }

    // System is pid 4: a node image there with a matching start is still not
    // the server; the same at pid 5 is.
    #[test]
    fn pid_4_is_never_a_server() {
        let procs: Vec<(u32, u64, String)> = [4, 5].map(|p| (p, T0, "node.exe".to_string())).into();
        let stems = server_stems("pnpm");
        assert!(rm_servers(&[(4, T0)], &procs, &stems, 9000).is_empty());
        assert_eq!(rm_servers(&[(5, T0)], &procs, &stems, 9000), [(5, T0)]);
        assert_eq!(rm_servers(&[(4, T0), (5, T0)], &procs, &stems, 9000), [(5, T0)]);
    }

    // A list: each row reads as its single lookup would, from one snapshot.
    #[test]
    fn many_matches_single_and_reads_the_snapshot_once() {
        let found = vec![
            Some(vec![(7400, T0 + SEC), (7410, T0 + 2 * SEC), (8000, T0 + 6 * SEC)]),
            Some(vec![]),
            None,
            Some(vec![(7420, T0 + 3 * SEC), (9000, T0 + 9 * SEC)]),
        ];
        let commands: Vec<String> = ["pnpm", "pnpm", "pnpm", "bun"].map(String::from).into();
        let reads = std::cell::Cell::new(0);
        let snapshot = || {
            reads.set(reads.get() + 1);
            Some(procs())
        };
        let many = log_servers_many(found.clone(), snapshot, &commands, 9000);
        assert_eq!(reads.get(), 1, "one snapshot for the whole list");
        for (i, row) in many.iter().enumerate() {
            let single = log_servers(|| found[i].clone(), || Some(procs()), &commands[i], 9000);
            assert_eq!(*row, single, "row {i}");
        }
        assert_eq!(many, [Some(vec![(7400, T0 + SEC)]), Some(vec![]), None, Some(vec![(7420, T0 + 3 * SEC)])]);

        let failed = log_servers_many(found, || None, &commands, 9000);
        assert_eq!(failed, [None, Some(vec![]), None, None], "no snapshot: only an empty log still answers");
    }

    #[test]
    fn no_holder_reads_no_snapshot() {
        let unread = || -> Option<Vec<(u32, u64, String)>> { panic!("no holder, no snapshot") };
        let commands: Vec<String> = ["pnpm", "pnpm"].map(String::from).into();
        assert_eq!(log_servers_many(vec![Some(vec![]), None], unread, &commands, 9000), [Some(vec![]), None]);
    }

    #[test]
    fn stamped_uses_the_creation_stamp_and_drops_unstamped() {
        let before_1970 = 1;
        assert_eq!(
            stamped(&[(7400, T0 + SEC), (7410, before_1970)]),
            [(7400, "Mon Aug 18 14:13:21 2025".to_string())]
        );
        assert!(stamped(&[]).is_empty());
    }

    fn job<T: Send + 'static>(after: Duration, answer: Option<T>) -> Job<T> {
        Box::new(move || {
            std::thread::sleep(after);
            answer
        })
    }

    // A hung lookup costs the list its budget once, not once per row, and the
    // rows that answered keep their answer.
    #[test]
    fn answers_within_keeps_the_answers_in_time() {
        let started = Instant::now();
        let jobs = vec![job(Duration::ZERO, Some(1)), job(Duration::from_secs(2), Some(2)), job(Duration::ZERO, None)];
        assert_eq!(answers_within(jobs, Duration::from_millis(300)), [Some(1), None, None]);
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());

        let started = Instant::now();
        let jobs = vec![job(Duration::from_millis(20), Some(1)), job(Duration::ZERO, Some(2))];
        assert_eq!(answers_within(jobs, Duration::from_secs(5)), [Some(1), Some(2)]);
        assert!(started.elapsed() < Duration::from_secs(1), "all answered: no wait for the budget");
        assert!(answers_within::<u8>(Vec::new(), Duration::from_secs(5)).is_empty());
    }

    // A lookup still running holds its log: the next one for that log reads
    // None at once (never a second session), other logs still answer, and the
    // log is free again once the first lookup ends.
    #[test]
    fn a_log_whose_lookup_still_runs_is_skipped_until_it_ends() {
        static SET: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
        let log = Path::new("/logs/web.log");
        let (release, wait) = mpsc::channel::<()>();
        let (claimed, is_claimed) = mpsc::channel();
        let stuck = std::thread::spawn(move || {
            let _claim = claim(&SET, Path::new("/logs/web.log")).expect("first lookup claims");
            claimed.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(5));
        });
        is_claimed.recv_timeout(Duration::from_secs(5)).expect("the first lookup started");
        let lookup = |p: &'static str| -> Job<u8> { Box::new(move || claim(&SET, Path::new(p)).map(|_| 1)) };
        let rows = answers_within(vec![lookup("/logs/web.log"), lookup("/logs/api.log")], Duration::from_secs(5));
        assert_eq!(rows, [None, Some(1)], "the stuck log cannot tell; the other answers");
        release.send(()).unwrap();
        stuck.join().unwrap();
        assert!(claim(&SET, log).is_some(), "free once the first lookup ended");
        assert!(SET.lock().unwrap().is_empty(), "every claim removed on drop");
    }

    // Past the budget no lookup starts (no Restart Manager session opens).
    #[test]
    fn a_job_after_the_budget_never_runs() {
        let (tx, rx) = mpsc::channel();
        let ran: Job<()> = Box::new(move || {
            let _ = tx.send(());
            Some(())
        });
        assert_eq!(answers_within(vec![ran], Duration::ZERO), [None]);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "the job did not run");
    }
}
