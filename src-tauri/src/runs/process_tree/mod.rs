//! Kill a sidecar's whole process tree on Windows, the way a process group
//! does on Unix (`runs::sidecar::kill_process_group`).
//!
//! Windows has no process groups to signal. Instead each sidecar is put in its
//! own Job Object right after it is spawned ([`adopt`]): every process it starts
//! (the `claude` / `codex` CLI, MCP servers, tool processes) joins the same job,
//! so [`kill`] can terminate all of them, even after the sidecar itself has been
//! reaped. The job is created with "kill on job close": if Puppeteer dies, the
//! OS closes the handle and the tree goes with it — the Windows counterpart of
//! the sidecars' POSIX orphan guard.
//!
//! The jobs live in a registry keyed by the sidecar's pid, not in `RunHandles`:
//! every kill site already holds that pid (it is the Unix group id), and most of
//! them have no `RunHandles`. A handle owned there would also kill the tree when
//! the run's entry is dropped, while the contract is that whatever is still
//! alive then becomes a leftover. For the same reason, once the sidecar exits a
//! small waiter clears "kill on job close": processes it left behind survive
//! Puppeteer's exit as they do on Unix, and [`kill`] still reaches them.
//!
//! Known gap: the job is assigned just after `spawn()` returns, so a process the
//! sidecar starts in that window escapes it. A Node sidecar starts nothing until
//! it has booted and read its input, and neither std nor tokio can spawn a child
//! suspended or straight into a job.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as os;

/// What the registry needs from a job.
trait TreeJob {
    /// Terminate every process in the job. Whether the OS accepted it.
    fn terminate(&self) -> bool;
    /// No live process left in the job.
    fn is_empty(&self) -> bool;
}

/// Live jobs by the pid of the process they were made for.
struct Registry<J> {
    trees: HashMap<u32, Arc<J>>,
}

impl<J: TreeJob> Registry<J> {
    fn new() -> Self {
        Self { trees: HashMap::new() }
    }

    /// While an entry lives it holds a handle to its leader, so Windows cannot
    /// hand the pid to another process; a pid seen again is a new process.
    fn insert(&mut self, pid: u32, job: Arc<J>) {
        self.trees.insert(pid, job);
    }

    /// Terminate `pid`'s tree and forget it. False when the pid is unknown or
    /// nothing in its tree is alive any more (like `killpg` on a gone group).
    fn kill(&mut self, pid: u32) -> bool {
        self.trees.remove(&pid).is_some_and(|job| !job.is_empty() && job.terminate())
    }

    /// Forget trees with no live process, so the registry does not grow with
    /// every spawn. Closing such a job kills nothing.
    fn prune(&mut self) {
        self.trees.retain(|_, job| !job.is_empty());
    }
}

static TREES: LazyLock<Mutex<Registry<os::Tree>>> = LazyLock::new(|| Mutex::new(Registry::new()));

/// A panic elsewhere must not stop the kill at quit.
fn trees() -> MutexGuard<'static, Registry<os::Tree>> {
    TREES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Put the just-spawned process `pid` (a `Child::id()`) and everything it will
/// start in a job [`kill`] can terminate. Windows only; elsewhere the process
/// group set at spawn does this. Never fails the spawn: an error is logged and
/// the process runs without a job, as before.
pub fn adopt(pid: Option<u32>) {
    let Some(pid) = pid.filter(|_| cfg!(windows)) else { return };
    match os::Tree::open(pid) {
        Ok(tree) => {
            let tree = Arc::new(tree);
            os::watch_leader(tree.clone());
            let mut trees = trees();
            trees.prune();
            trees.insert(pid, tree);
        }
        Err(error) => tracing::warn!(event = "process_tree_adopt_failed", pid, %error),
    }
}

/// Terminate the tree [`adopt`] made for `pid`. False when there is none or
/// nothing in it is alive.
// Only non-Unix code calls it (the non-Unix arm of `kill_process_group` and
// `procs::win_ps`); Unix kills the group.
#[cfg_attr(unix, allow(dead_code))]
pub fn kill(pid: u32) -> bool {
    trees().kill(pid)
}

/// Off Windows there are no jobs; a stub keeps the code above compiling (and
/// checked) on every OS, and `cfg!` never takes the job path there.
#[cfg(not(windows))]
mod os {
    use std::sync::Arc;

    pub struct Tree;

    impl Tree {
        pub fn open(_pid: u32) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    impl super::TreeJob for Tree {
        fn terminate(&self) -> bool {
            false
        }

        fn is_empty(&self) -> bool {
            true
        }
    }

    pub fn watch_leader(_tree: Arc<Tree>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct FakeJob {
        empty: AtomicBool,
        terminated: AtomicUsize,
    }

    impl TreeJob for FakeJob {
        fn terminate(&self) -> bool {
            self.terminated.fetch_add(1, Ordering::SeqCst);
            true
        }

        fn is_empty(&self) -> bool {
            self.empty.load(Ordering::SeqCst)
        }
    }

    fn live() -> Arc<FakeJob> {
        Arc::new(FakeJob::default())
    }

    fn empty() -> Arc<FakeJob> {
        let job = FakeJob::default();
        job.empty.store(true, Ordering::SeqCst);
        Arc::new(job)
    }

    #[test]
    fn kill_of_unknown_pid_is_false() {
        let mut registry = Registry::<FakeJob>::new();
        assert!(!registry.kill(42));
    }

    #[test]
    fn kill_terminates_once_and_forgets() {
        let mut registry = Registry::new();
        let job = live();
        registry.insert(42, job.clone());

        assert!(registry.kill(42));
        assert!(!registry.kill(42), "the tree is forgotten after a kill");
        assert_eq!(job.terminated.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn kill_of_an_empty_tree_is_false_and_terminates_nothing() {
        let mut registry = Registry::new();
        let job = empty();
        registry.insert(42, job.clone());

        assert!(!registry.kill(42));
        assert_eq!(job.terminated.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn insert_replaces_the_tree_of_the_same_pid() {
        let mut registry = Registry::new();
        let old = live();
        let new = live();
        registry.insert(42, old.clone());
        registry.insert(42, new.clone());

        assert!(registry.kill(42));
        assert_eq!(old.terminated.load(Ordering::SeqCst), 0);
        assert_eq!(new.terminated.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn prune_drops_only_empty_trees() {
        let mut registry = Registry::new();
        let running = live();
        registry.insert(1, running.clone());
        registry.insert(2, empty());

        registry.prune();

        assert!(registry.trees.contains_key(&1));
        assert!(!registry.trees.contains_key(&2));
        assert_eq!(running.terminated.load(Ordering::SeqCst), 0, "pruning kills nothing");
    }

    #[cfg(not(windows))]
    #[test]
    fn adopt_is_a_no_op_off_windows() {
        let pid = std::process::id();
        adopt(Some(pid));
        adopt(None);
        assert!(!trees().trees.contains_key(&pid));
        assert!(!kill(pid));
    }

    // The flag tells a sidecar it leads a POSIX process group (its orphan guard
    // then kills the group); on Windows the Job Object does that instead.
    #[test]
    fn own_group_flag_only_on_unix() {
        let mut cmd = tokio::process::Command::new("node");
        crate::runs::sidecar::detach_sidecar_process_group(&mut cmd);
        let flagged = cmd
            .as_std()
            .get_envs()
            .any(|(key, value)| key == "PUPPETEER_OWN_PROCESS_GROUP" && value == Some("1".as_ref()));
        assert_eq!(flagged, cfg!(unix));
    }
}
