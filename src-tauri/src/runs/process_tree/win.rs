//! The Windows half of `process_tree`: one Job Object per sidecar, through the
//! few Kernel32 calls it needs, declared here instead of pulling in a Windows
//! crate (as `runs/broker/pipe.rs` and `commands/autostart.rs` do).
//!
//! Struct layouts follow `windows-sys` 0.61 (`Win32/System/JobObjects`); the
//! size checks below fail the build if they drift on 64-bit Windows.

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null;
use std::sync::Arc;

const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
const JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION: i32 = 1;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
/// Needed by `AssignProcessToJobObject`.
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_TERMINATE: u32 = 0x0001;
/// Needed to wait for the process to exit.
const SYNCHRONIZE: u32 = 0x0010_0000;
const INFINITE: u32 = u32::MAX;
const WAIT_OBJECT_0: u32 = 0;
/// Exit code of every process `TerminateJobObject` ends.
const KILLED_EXIT_CODE: u32 = 1;

/// `JOBOBJECT_BASIC_LIMIT_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct BasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

/// `IO_COUNTERS`.
#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

/// `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct ExtendedLimitInformation {
    basic_limit_information: BasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

/// `JOBOBJECT_BASIC_ACCOUNTING_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct BasicAccountingInformation {
    total_user_time: i64,
    total_kernel_time: i64,
    this_period_total_user_time: i64,
    this_period_total_kernel_time: i64,
    total_page_fault_count: u32,
    total_processes: u32,
    active_processes: u32,
    total_terminated_processes: u32,
}

// A wrong length makes Set/QueryInformationJobObject fail at run time; catch a
// layout slip at build time instead (sizes as in windows-sys on x64).
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<ExtendedLimitInformation>() == 144);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<BasicAccountingInformation>() == 48);

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
    fn QueryInformationJobObject(
        job: *mut c_void,
        class: i32,
        info: *mut c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
    fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
}

/// A sidecar's job and a handle to the sidecar itself (the leader).
pub struct Tree {
    job: OwnedHandle,
    /// Lets the waiter see the leader exit, and keeps its pid from being reused
    /// while the registry knows it.
    leader: OwnedHandle,
}

impl Tree {
    /// A new job that kills its processes when closed, with `pid` in it.
    pub fn open(pid: u32) -> io::Result<Self> {
        // Null attributes: the handle is not inheritable, so no process in the
        // tree keeps the job open behind Puppeteer's back.
        // SAFETY: both arguments may be null.
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new handle that nothing else owns.
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        set_kill_on_close(&job, true)?;

        // SAFETY: plain call; a null result is checked below.
        let raw = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE | SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new handle that nothing else owns.
        let leader = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: both handles are valid and carry the access the call needs.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), leader.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { job, leader })
    }

    /// Block until the leader exits. False if the wait itself failed.
    fn wait_leader(&self) -> bool {
        // SAFETY: `leader` is valid and was opened with SYNCHRONIZE.
        unsafe { WaitForSingleObject(self.leader.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 }
    }

    fn active_processes(&self) -> io::Result<u32> {
        let mut info = BasicAccountingInformation::default();
        // SAFETY: `info` is a writable JOBOBJECT_BASIC_ACCOUNTING_INFORMATION of the given length.
        let ok = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION,
                (&mut info as *mut BasicAccountingInformation).cast(),
                size_of::<BasicAccountingInformation>() as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.active_processes)
    }

    #[cfg(test)]
    fn kills_on_close(&self) -> io::Result<bool> {
        let mut info = ExtendedLimitInformation::default();
        // SAFETY: `info` is a writable JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given length.
        let ok = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&mut info as *mut ExtendedLimitInformation).cast(),
                size_of::<ExtendedLimitInformation>() as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.basic_limit_information.limit_flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE != 0)
    }
}

impl super::TreeJob for Tree {
    fn terminate(&self) -> bool {
        // SAFETY: `job` is a valid job handle (created with all access).
        unsafe { TerminateJobObject(self.job.as_raw_handle(), KILLED_EXIT_CODE) != 0 }
    }

    /// A failed query counts as not empty: the entry stays (pruning a live tree
    /// that still kills on close would kill it) and a kill still terminates.
    fn is_empty(&self) -> bool {
        self.active_processes().is_ok_and(|n| n == 0)
    }
}

fn set_kill_on_close(job: &OwnedHandle, on: bool) -> io::Result<()> {
    let mut info = ExtendedLimitInformation::default();
    if on {
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    }
    // SAFETY: `info` is a JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given length.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
            (&info as *const ExtendedLimitInformation).cast(),
            size_of::<ExtendedLimitInformation>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Once the leader exits, stop killing the tree on close: what it left behind
/// is a leftover that outlives Puppeteer, as on Unix. If no waiter can be
/// started the tree keeps dying with Puppeteer, the safe side.
pub fn watch_leader(tree: Arc<Tree>) {
    let spawned = std::thread::Builder::new()
        .name("process-tree-leader".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            if !tree.wait_leader() {
                tracing::warn!(event = "process_tree_wait_failed", error = %io::Error::last_os_error());
                return;
            }
            if let Err(error) = set_kill_on_close(&tree.job, false) {
                tracing::warn!(event = "process_tree_release_failed", %error);
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(event = "process_tree_watch_failed", %error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::TreeJob;
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::{Child, Command};

    const WAIT_TIMEOUT: u32 = 258;

    /// A `node` leader that, once it reads a line, starts a `node` sleeper,
    /// prints the sleeper's pid, then idles (or exits when `then_exit`). Waiting
    /// for input first means the sleeper starts after the job is assigned.
    /// `detached`: Node puts any other child in its own kill-on-close job, so
    /// the sleeper would die with the leader and the tests would observe Node's
    /// job, not this one. Detached, it still joins this job (Node asks no
    /// breakaway).
    fn spawn_leader(then_exit: bool) -> Child {
        let after = if then_exit { "process.exit(0)" } else { "" };
        let script = format!(
            "process.stdin.once('data', () => {{ \
               const c = require('child_process').spawn(process.execPath, ['-e', 'setInterval(() => {{}}, 1000)'], {{ stdio: 'ignore', detached: true }}); \
               process.stdout.write(c.pid + '\\n', () => {{ {after} }}); \
             }}); setInterval(() => {{}}, 1000)"
        );
        let mut cmd = Command::new("node");
        cmd.arg("-e")
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true);
        crate::runs::sidecar::detach_sidecar_process_group(&mut cmd);
        cmd.spawn().expect("node on PATH")
    }

    /// Ask the leader to start its sleeper; the sleeper's pid.
    async fn start_sleeper(child: &mut Child) -> u32 {
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"go\n").await.unwrap();
        stdin.flush().await.unwrap();
        let stdout = child.stdout.take().unwrap();
        let line = tokio::time::timeout(Duration::from_secs(20), BufReader::new(stdout).lines().next_line())
            .await
            .expect("leader printed the sleeper's pid")
            .unwrap()
            .unwrap();
        line.trim().parse().unwrap()
    }

    fn open_waitable(pid: u32) -> OwnedHandle {
        // SAFETY: plain call; a null result is checked below.
        let raw = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        assert!(!raw.is_null(), "open {pid}: {}", io::Error::last_os_error());
        // SAFETY: `raw` is a new handle that nothing else owns.
        unsafe { OwnedHandle::from_raw_handle(raw) }
    }

    /// Wait up to `millis` for the process to exit; true if it did.
    fn exits_within(process: &OwnedHandle, millis: u32) -> bool {
        // SAFETY: `process` was opened with SYNCHRONIZE.
        match unsafe { WaitForSingleObject(process.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => true,
            WAIT_TIMEOUT => false,
            other => panic!("wait failed ({other}): {}", io::Error::last_os_error()),
        }
    }

    #[tokio::test]
    async fn stop_kills_sidecar_and_its_child() {
        let mut child = spawn_leader(false);
        let pid = child.id().unwrap();
        crate::runs::process_tree::adopt(Some(pid));
        let leader = open_waitable(pid);
        let sleeper = open_waitable(start_sleeper(&mut child).await);

        assert!(crate::runs::sidecar::kill_process_group(pid));

        assert!(exits_within(&leader, 5_000), "the sidecar is gone");
        assert!(exits_within(&sleeper, 5_000), "its child is gone");
        assert!(!crate::runs::sidecar::kill_process_group(pid), "nothing left to kill");
    }

    // Puppeteer dying closes its job handles; dropping the only handle stands in.
    #[tokio::test]
    async fn closing_the_job_kills_the_tree() {
        let mut child = spawn_leader(false);
        let pid = child.id().unwrap();
        let tree = Tree::open(pid).unwrap();
        let leader = open_waitable(pid);
        let sleeper = open_waitable(start_sleeper(&mut child).await);
        assert!(tree.active_processes().unwrap() >= 2, "leader and sleeper are in the job");

        drop(tree);

        assert!(exits_within(&leader, 5_000), "the sidecar is gone");
        assert!(exits_within(&sleeper, 5_000), "its child is gone");
    }

    #[tokio::test]
    async fn leftover_survives_once_leader_exited() {
        let mut child = spawn_leader(true);
        let pid = child.id().unwrap();
        let tree = Arc::new(Tree::open(pid).unwrap());
        watch_leader(tree.clone());
        let sleeper_pid = start_sleeper(&mut child).await;
        let sleeper = open_waitable(sleeper_pid);

        let deadline = Instant::now() + Duration::from_secs(5);
        while tree.kills_on_close().unwrap() {
            assert!(Instant::now() < deadline, "the waiter never released the tree");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!tree.is_empty(), "the sleeper is still in the job");
        drop(tree);

        let survived = !exits_within(&sleeper, 500);
        // Test cleanup only.
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &sleeper_pid.to_string()])
            .output();
        assert!(survived, "a leftover outlives the job once its leader exited");
    }
}
