//! A probe that times out must take its whole process group: `kill_on_drop` reaches only the
//! direct child, and the CLI it starts would live on. Shared with the Claude model list, which
//! spawns the same way. Unix only: the checks read process groups from `ps`.

use super::{run_probe, ProbeSpawn};
use crate::procs::ps;
use std::path::Path;
use std::time::{Duration, Instant};

/// A probe script that starts a grandchild `sleep 60` and waits on it. It writes its pid (= its
/// group id, the probe leads its own group) to `<cwd>/pgid` only once `sleep` runs, so the file
/// proves the grandchild existed.
pub(crate) fn sleeper(timeout: Duration) -> ProbeSpawn {
    let dir = super::super::claude_sources::tests::tmp("probe-timeout");
    let script = dir.join("sleeper.sh");
    std::fs::write(&script, "sleep 60 &\necho $$ > \"$1/pgid\"\nwait\n").unwrap();
    ProbeSpawn { node: "/bin/sh".into(), script, claude_path: None, cwd: dir, timeout }
}

/// Whether the group named in `<dir>/pgid` is gone within 5 s. If not, it is killed here so a
/// failing run leaves no `sleep 60` behind.
pub(crate) async fn group_gone(dir: &Path) -> bool {
    let raw = std::fs::read_to_string(dir.join("pgid")).expect("the script wrote its pgid: the grandchild started");
    let pgid: u32 = raw.trim().parse().unwrap();
    let left = || ps::snapshot().expect("ps runs").iter().filter(|r| r.pgid == pgid && !r.is_zombie()).count();
    let deadline = Instant::now() + Duration::from_secs(5);
    while left() > 0 {
        if Instant::now() >= deadline {
            eprintln!("group {pgid}: {} process(es) left", left());
            crate::runs::sidecar::kill_process_group(pgid);
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = std::fs::remove_dir_all(dir);
    true
}

#[tokio::test]
async fn a_timed_out_mcp_probe_takes_its_whole_group() {
    let spawn = sleeper(Duration::from_millis(200));
    assert_eq!(run_probe(&spawn, None).await.unwrap_err(), "the MCP probe gave no answer within 200 ms");
    assert!(group_gone(&spawn.cwd).await, "the probe's grandchild still runs");
}
