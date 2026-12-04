//! Tool children the app spawned, per run, so the run's end takes them down
//! (`BrokerRunGuard::drop` calls [`kill_all`]). Each pid leads its own tree:
//! a process group on Unix, an AU-04 Job Object on Windows, both killed by
//! `kill_process_group`.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

static CHILDREN: LazyLock<Mutex<HashMap<String, HashSet<u32>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A panic elsewhere must not stop the kill at run end.
fn children() -> MutexGuard<'static, HashMap<String, HashSet<u32>>> {
    CHILDREN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn add(run_id: &str, pid: u32) {
    children().entry(run_id.to_string()).or_default().insert(pid);
}

/// The child was reaped: forget it, so a reused pid is never killed later.
pub fn remove(run_id: &str, pid: u32) {
    let mut map = children();
    if let Some(set) = map.get_mut(run_id) {
        set.remove(&pid);
        if set.is_empty() {
            map.remove(run_id);
        }
    }
}

/// Kill every tree spawned for `run_id`. Sync, so a `Drop` can call it.
/// Returns how many trees were signalled.
pub fn kill_all(run_id: &str) -> usize {
    let pids = children().remove(run_id).unwrap_or_default();
    pids.into_iter().filter(|&pid| kill_tree(pid)).count()
}

pub fn kill_tree(pid: u32) -> bool {
    crate::runs::sidecar::kill_process_group(pid)
}

#[cfg(test)]
pub fn pids_of(run_id: &str) -> Vec<u32> {
    children().get(run_id).map(|s| s.iter().copied().collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_remove_and_kill_all_forget_the_run() {
        let run = format!("r-{}", uuid::Uuid::new_v4());
        // Pids no process group has (killpg fails): nothing is signalled.
        add(&run, 999_999_001);
        add(&run, 999_999_002);
        remove(&run, 999_999_002);
        assert_eq!(pids_of(&run), vec![999_999_001]);
        assert_eq!(kill_all(&run), 0);
        assert!(pids_of(&run).is_empty());
        assert_eq!(kill_all(&run), 0);
    }

    // A real tree: a shell leading its own group with a background sleeper.
    #[cfg(unix)]
    #[test]
    fn kill_all_takes_the_whole_group_down() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & sleep 30"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let run = format!("r-{}", uuid::Uuid::new_v4());
        add(&run, pid);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(kill_all(&run), 1);
        let _ = child.wait();
        // The background sleeper went with the group.
        let mut gone = false;
        for _ in 0..50 {
            // SAFETY: signal 0 only checks that the group exists.
            if unsafe { libc::killpg(pid as libc::pid_t, 0) } != 0 {
                gone = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gone, "process group {pid} still alive");
    }
}
