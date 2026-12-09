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

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeSet;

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

/// Of `found` (`(pid, start ticks)` from the Restart Manager), the pids that
/// are the server: listed in `procs` (`(pid, created ticks, image)`) with the
/// same start time and an image named like one of `stems`. Never pid 0..=4
/// (Idle, System) or `me`. Sorted.
pub(crate) fn rm_servers(found: &[(u32, u64)], procs: &[(u32, u64, String)], stems: &[String], me: u32) -> Vec<u32> {
    let pids: BTreeSet<u32> = found
        .iter()
        .filter(|(pid, _)| *pid > 4 && *pid != me)
        .filter(|(pid, start)| {
            procs.iter().any(|(p, created, image)| p == pid && created == start && stems.contains(&image_stem(image)))
        })
        .map(|(pid, _)| *pid)
        .collect();
    pids.into_iter().collect()
}

/// The lookup from its two OS reads: `holders` (the Restart Manager answer)
/// and `procs` (the snapshot, read only when someone holds the log). `None`
/// when either cannot answer: no fallback to the port.
pub(crate) fn log_servers(
    holders: impl FnOnce() -> Option<Vec<(u32, u64)>>,
    procs: impl FnOnce() -> Option<Vec<(u32, u64, String)>>,
    command: &str,
    me: u32,
) -> Option<Vec<u32>> {
    let found = holders()?;
    if found.is_empty() {
        return Some(Vec::new());
    }
    Some(rm_servers(&found, &procs()?, &server_stems(command), me))
}

#[cfg(windows)]
mod run {
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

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

    /// The server's pids among the holders of `log`; `None` when this system
    /// cannot tell.
    pub(crate) fn log_writers(log: &Path, command: &str) -> Option<Vec<u32>> {
        let procs = || -> Option<Vec<(u32, u64, String)>> {
            let procs = crate::procs::win_ps::procs_exact()?;
            Some(procs.into_iter().filter(|p| !p.exited).map(|p| (p.pid, p.created, p.command)).collect())
        };
        super::log_servers(|| log_holders(log), procs, command, std::process::id())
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
            assert!(found.iter().any(|(p, _)| *p == pid), "the writer is listed: {found:?}");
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
pub(crate) use run::log_writers;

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
        assert_eq!(rm_servers(&found, &procs(), &stems, 9000), [7400, 7420]);
        let me_is_node = [(9000, T0 + 9 * SEC, "node.exe".to_string())];
        assert!(rm_servers(&[(9000, T0 + 9 * SEC)], &me_is_node, &stems, 9000).is_empty(), "never the app");
    }

    // An unrelated node listening on the declared port does not hold the log:
    // it is not the server, whatever the port says.
    #[test]
    fn a_node_that_only_holds_the_port_is_not_the_server() {
        let found = [(7400, T0 + SEC)];
        let pids = rm_servers(&found, &procs(), &server_stems("pnpm"), 9000);
        assert_eq!(pids, [7400]);
        assert!(!pids.contains(&7500));
        assert!(rm_servers(&[], &procs(), &server_stems("pnpm"), 9000).is_empty());
    }

    #[test]
    fn a_reused_pid_or_an_unlisted_one_drops_out() {
        let stems = server_stems("pnpm");
        assert!(rm_servers(&[(7600, T0 + 5 * SEC + 1)], &procs(), &stems, 9000).is_empty(), "start differs by one tick");
        assert!(rm_servers(&[(7700, T0)], &procs(), &stems, 9000).is_empty(), "not in the snapshot");
        assert_eq!(rm_servers(&[(7600, T0 + 5 * SEC)], &procs(), &stems, 9000), [7600]);
    }

    #[test]
    fn a_failed_read_is_cannot_tell_never_the_port() {
        let all = || Some(procs());
        assert_eq!(log_servers(|| None, all, "pnpm", 9000), None, "Restart Manager failed");
        assert_eq!(log_servers(|| Some(vec![(7400, T0 + SEC)]), || None, "pnpm", 9000), None, "snapshot failed");
        let unread = || -> Option<Vec<(u32, u64, String)>> { panic!("no holder, no snapshot") };
        assert_eq!(log_servers(|| Some(vec![]), unread, "pnpm", 9000), Some(vec![]));
        assert_eq!(log_servers(|| Some(vec![(7400, T0 + SEC), (7410, T0 + 2 * SEC)]), all, "pnpm", 9000), Some(vec![7400]));
    }
}
