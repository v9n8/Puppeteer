//! The Windows half of `win_ps`: the process list, process times and
//! termination through the few Kernel32 calls they need, declared here as in
//! `runs/process_tree/win.rs` instead of pulling in a Windows crate.
//!
//! Struct layouts follow `windows-sys` 0.61 (`Win32/System/Diagnostics/ToolHelp`,
//! `Win32/System/ProcessStatus`); the size checks below fail the build if they
//! drift.

use super::{utf16_until_nul, RawProc, StopOs};
use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, HandleOrInvalid, OwnedHandle};
use std::time::{Duration, Instant};

const TH32CS_SNAPPROCESS: u32 = 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
/// `K32GetProcessMemoryInfo` asks for it besides query access.
const PROCESS_VM_READ: u32 = 0x0010;
const PROCESS_TERMINATE: u32 = 0x0001;
/// Needed to wait for the process to exit.
const SYNCHRONIZE: u32 = 0x0010_0000;
const PROCESS_NAME_WIN32: u32 = 0;
const STILL_ACTIVE: u32 = 259;
const ERROR_NO_MORE_FILES: i32 = 18;
/// What `OpenProcess` reports for a pid with no process behind it.
const ERROR_INVALID_PARAMETER: i32 = 87;
/// Exit code of every process terminated here, as in `runs::process_tree`.
const KILLED_EXIT_CODE: u32 = 1;
/// A longer image path falls back to the process list's file name.
const IMAGE_PATH_CHARS: usize = 1024;

/// `PROCESSENTRY32W`.
#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

impl ProcessEntry32W {
    fn new() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; 260],
        }
    }
}

/// `PROCESS_MEMORY_COUNTERS`.
#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

/// `FILETIME`: 100 ns ticks since 1601-01-01 UTC, split in two halves.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn ticks(self) -> u64 {
        (u64::from(self.high) << 32) | u64::from(self.low)
    }
}

// A wrong `dw_size` / `cb` makes the calls fail at run time; catch a layout
// slip at build time instead (sizes as in windows-sys).
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<ProcessEntry32W>() == 568);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<ProcessMemoryCounters>() == 72);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(size_of::<ProcessEntry32W>() == 556);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(size_of::<ProcessMemoryCounters>() == 40);
const _: () = assert!(size_of::<FileTime>() == 8);

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
    fn GetProcessTimes(
        process: *mut c_void,
        creation: *mut FileTime,
        exit: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
    fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
    fn GetSystemTimePreciseAsFileTime(time: *mut FileTime);
}

fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call; a null result is checked below.
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a new handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// Creation time and kernel + user time, in ticks.
fn times(process: &OwnedHandle) -> Option<(u64, u64)> {
    let mut created = FileTime::default();
    let mut exited = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    // SAFETY: four writable FILETIMEs; the handle has (limited) query access.
    let ok = unsafe { GetProcessTimes(process.as_raw_handle(), &mut created, &mut exited, &mut kernel, &mut user) };
    (ok != 0).then(|| (created.ticks(), kernel.ticks() + user.ticks()))
}

/// Open `pid` to terminate and wait for it, with its creation time. While the
/// handle lives the pid cannot be reused (`cli_tree` pins a sign-in CLI so).
pub(super) fn open_live(pid: u32) -> io::Result<(OwnedHandle, u64)> {
    let process = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE)?;
    let (created, _) = times(&process).ok_or_else(io::Error::last_os_error)?;
    Ok((process, created))
}

/// A failed query reads as still running.
pub(super) fn has_exited(process: &OwnedHandle) -> bool {
    let mut code = 0u32;
    // SAFETY: `code` is writable; the handle has (limited) query access.
    let ok = unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) };
    ok != 0 && code != STILL_ACTIVE
}

fn image_path(process: &OwnedHandle) -> Option<String> {
    let mut buf = [0u16; IMAGE_PATH_CHARS];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` chars; the call writes at most that many and
    // sets `len` to the length written.
    let ok = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
}

fn working_set(process: &OwnedHandle) -> Option<u64> {
    let cb = size_of::<ProcessMemoryCounters>() as u32;
    let mut counters = ProcessMemoryCounters { cb, ..ProcessMemoryCounters::default() };
    // SAFETY: `counters` is a writable PROCESS_MEMORY_COUNTERS of `cb` bytes.
    let ok = unsafe { K32GetProcessMemoryInfo(process.as_raw_handle(), &mut counters, cb) };
    (ok != 0).then_some(counters.working_set_size as u64)
}

/// One list entry plus what its process tells when opened. Pid 0 / 4,
/// protected processes and other users' processes may refuse: they get no
/// creation time, so `sanitize` drops them.
fn read_proc(entry: &ProcessEntry32W) -> RawProc {
    let pid = entry.th32_process_id;
    let mut proc = RawProc {
        pid,
        ppid: entry.th32_parent_process_id,
        exe_name: utf16_until_nul(&entry.sz_exe_file),
        ..RawProc::default()
    };
    let Ok(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return proc };
    let Some((created, cpu)) = times(&process) else { return proc };
    proc.created = Some(created);
    proc.cpu_ticks = cpu;
    proc.exited = has_exited(&process);
    proc.image = image_path(&process);
    // Older Windows versions want VM read access for the memory counters.
    proc.rss_bytes = working_set(&process)
        .or_else(|| working_set(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ).ok()?))
        .unwrap_or(0);
    proc
}

pub struct Native;

impl StopOs for Native {
    type Pin = OwnedHandle;

    fn now(&self) -> u64 {
        let mut now = FileTime::default();
        // Precise, not the per-tick clock: a process created earlier in the
        // current tick must not read as created after the snapshot.
        // SAFETY: `now` is a writable FILETIME.
        unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
        now.ticks()
    }

    fn procs(&self) -> Option<Vec<RawProc>> {
        // SAFETY: plain call; INVALID_HANDLE_VALUE (not null) on failure,
        // checked by `HandleOrInvalid`.
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        // SAFETY: `raw` is a new handle, or the sentinel, that nothing else owns.
        let list = OwnedHandle::try_from(unsafe { HandleOrInvalid::from_raw_handle(raw) }).ok()?;
        let mut entry = ProcessEntry32W::new();
        // SAFETY: `entry` is a writable PROCESSENTRY32W with `dw_size` set.
        if unsafe { Process32FirstW(list.as_raw_handle(), &mut entry) } == 0 {
            return None;
        }
        let mut out = Vec::new();
        loop {
            out.push(read_proc(&entry));
            // SAFETY: as above.
            if unsafe { Process32NextW(list.as_raw_handle(), &mut entry) } == 0 {
                // A list cut short would make the tracker drop live processes.
                let at_end = io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_FILES);
                return at_end.then_some(out);
            }
        }
    }

    fn pin(&self, pid: u32, created: u64) -> Option<OwnedHandle> {
        let process = match open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE) {
            Ok(process) => process,
            Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER) => return None,
            Err(error) => {
                tracing::warn!(event = "procs_terminate_open_failed", pid, %error);
                return None;
            }
        };
        // Same creation time on this handle: the process that passed the
        // identity check, and its pid stays taken while the handle is open.
        times(&process).filter(|(c, _)| *c == created).map(|_| process)
    }

    fn kill_job(&self, root: u32) -> bool {
        crate::runs::process_tree::kill(root)
    }

    fn terminate(&self, pin: &OwnedHandle) {
        // SAFETY: opened with PROCESS_TERMINATE. A failure means it already exited.
        unsafe { TerminateProcess(pin.as_raw_handle(), KILLED_EXIT_CODE) };
    }

    fn wait_gone(&self, pins: &[OwnedHandle], wait: Duration) {
        let deadline = Instant::now() + wait;
        for pin in pins {
            let left = deadline.saturating_duration_since(Instant::now());
            // u32::MAX would mean "forever".
            let millis = u32::try_from(left.as_millis()).unwrap_or(u32::MAX - 1).min(u32::MAX - 1);
            // SAFETY: opened with SYNCHRONIZE.
            unsafe { WaitForSingleObject(pin.as_raw_handle(), millis) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::ps;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::{Child, Command};

    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;
    /// Both give up on their own, so nothing outlives a failed run for long.
    const SLEEPER: &str = "setTimeout(() => {}, 90000)";

    /// A `node` leader killed when dropped. Once it reads a line it starts
    /// `child_script` and prints the first line that child prints (a pid).
    fn spawn_leader(child_script: &str) -> Child {
        let script = format!(
            "process.stdin.once('data', () => {{ \
               const c = require('child_process').spawn(process.execPath, ['-e', {child_script:?}], {{ stdio: ['ignore', 'pipe', 'ignore'] }}); \
               c.stdout.once('data', (d) => process.stdout.write(d)); \
             }}); setTimeout(() => {{}}, 90000)"
        );
        let mut cmd = Command::new("node");
        cmd.arg("-e")
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true);
        cmd.spawn().expect("node on PATH")
    }

    /// Prints its own pid, then sleeps.
    fn self_printing_sleeper() -> String {
        format!("process.stdout.write(process.pid + '\\n'); {SLEEPER}")
    }

    /// Starts a sleeper, prints the sleeper's pid, then exits: the sleeper's
    /// parent link is gone afterwards. `detached`: Node puts any other child in
    /// its own kill-on-close job, so the sleeper would die with this process
    /// and the stop test would observe Node's job, not Puppeteer's. Detached,
    /// it still joins Puppeteer's job (Node asks no breakaway).
    fn middle() -> String {
        format!(
            "const s = require('child_process').spawn(process.execPath, ['-e', {SLEEPER:?}], {{ stdio: 'ignore', detached: true }}); \
             process.stdout.write(s.pid + '\\n', () => process.exit(0))"
        )
    }

    async fn go(leader: &mut Child) -> u32 {
        let mut stdin = leader.stdin.take().unwrap();
        stdin.write_all(b"go\n").await.unwrap();
        stdin.flush().await.unwrap();
        let stdout = leader.stdout.take().unwrap();
        let line = tokio::time::timeout(Duration::from_secs(20), BufReader::new(stdout).lines().next_line())
            .await
            .expect("the leader printed a pid")
            .unwrap()
            .expect("a line");
        line.trim().parse().unwrap()
    }

    /// A process this test started, terminated when dropped (a failed assert
    /// must not leak it). Refused unless it is younger than `parent`, so a
    /// pid reused by an older unrelated process is never held.
    struct Started(OwnedHandle);

    impl Started {
        fn new(pid: u32, parent: &OwnedHandle) -> Self {
            let process = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE)
                .unwrap_or_else(|e| panic!("open {pid}: {e}"));
            let (born, _) = times(&process).unwrap();
            let (parent_born, _) = times(parent).unwrap();
            assert!(born >= parent_born, "{pid} is the process this test started");
            Self(process)
        }

        fn exits_within(&self, millis: u32) -> bool {
            // SAFETY: opened with SYNCHRONIZE.
            match unsafe { WaitForSingleObject(self.0.as_raw_handle(), millis) } {
                WAIT_OBJECT_0 => true,
                WAIT_TIMEOUT => false,
                other => panic!("wait failed ({other}): {}", io::Error::last_os_error()),
            }
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            Native.terminate(&self.0);
        }
    }

    fn opened(child: &Child) -> OwnedHandle {
        open(child.id().unwrap(), PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE).unwrap()
    }

    #[test]
    fn live_snapshot_has_self() {
        let me = std::process::id();
        let first = super::super::snapshot().expect("the process list is readable");
        let row = first.iter().find(|r| r.pid == me).expect("own row").clone();
        assert!(ps::start_to_rfc3339(&row.start).is_some(), "{:?}", row.start);
        assert_eq!(row.pgid, me);
        assert!(row.command.to_ascii_lowercase().ends_with(".exe"), "{:?}", row.command);
        assert!(row.rss_kb > 0, "working set read");
        assert!(!row.is_zombie());
        let second = super::super::snapshot().unwrap();
        assert_eq!(second.iter().find(|r| r.pid == me).map(|r| r.start.clone()), Some(row.start));
    }

    #[tokio::test]
    async fn snapshot_links_a_child() {
        let mut leader = spawn_leader(&self_printing_sleeper());
        let pid = leader.id().unwrap();
        let leader_handle = opened(&leader);
        let sleeper_pid = go(&mut leader).await;
        let _sleeper = Started::new(sleeper_pid, &leader_handle);

        let rows = super::super::snapshot().unwrap();

        let row = rows.iter().find(|r| r.pid == sleeper_pid).expect("the sleeper is listed");
        assert_eq!(row.ppid, pid, "its parent link survives sanitizing");
    }

    #[tokio::test]
    async fn group_stop_uses_the_job_when_adopted() {
        let mut leader = spawn_leader(&middle());
        let pid = leader.id().unwrap();
        let leader_handle = opened(&leader);
        crate::runs::process_tree::adopt(Some(pid));
        // Started after the adopt, so in the job; its parent exits at once.
        let sleeper_pid = go(&mut leader).await;
        let sleeper = Started::new(sleeper_pid, &leader_handle);
        // Once that parent is gone the tree walk cannot reach the sleeper:
        // only the job can.
        let deadline = Instant::now() + Duration::from_secs(10);
        let start = loop {
            let rows = super::super::snapshot().unwrap();
            let orphaned = rows.iter().any(|r| r.pid == sleeper_pid && r.ppid == 0);
            if let Some(row) = rows.iter().find(|r| r.pid == pid).filter(|_| orphaned) {
                break row.start.clone();
            }
            assert!(Instant::now() < deadline, "the sleeper's parent never exited");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };

        let n = super::super::terminate_blocking(&[(pid, start)], &[pid], false, Duration::from_secs(2));

        assert_eq!(n, 1);
        let leader_process = Started(leader_handle);
        assert!(leader_process.exits_within(5_000), "the leader is gone");
        assert!(sleeper.exits_within(5_000), "the job reached a process with no parent link");
        assert!(!crate::runs::process_tree::kill(pid), "the job was used and forgotten");
    }
}
