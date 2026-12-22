//! git commands that WRITE (commit, push, branch) for the commit dialog
//! (TU-05). Unlike the read calls of [`crate::gitx`], these run the user's
//! hooks and signing (gpg, ssh-keygen), which start processes of their own:
//! git is spawned as the leader of its own process tree (a Unix process
//! group, a Windows job) and the whole tree is killed at the deadline, so a
//! passphrase prompt with no agent cannot hang the app. Output is never a
//! reason to kill: only its last [`TAIL_BYTES`] are kept for the dialog.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{command, TIMED_OUT};

/// The end of stdout / stderr kept for the dialog (a hook can print a lot).
pub const TAIL_BYTES: usize = 16 * 1024;
/// Pathspecs per git call: Windows caps a command line near 32 K characters.
pub const PATHS_PER_CALL: usize = 100;
/// How often a running git is checked for exit and the deadline.
const POLL: Duration = Duration::from_millis(20);
/// After git exits or is killed, how long its pipes may stay open: a hook's
/// background child can hold them, and the dialog must not wait on it.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// A write git that ran to its end.
#[derive(Debug)]
pub struct WriteOutput {
    pub success: bool,
    /// The last [`TAIL_BYTES`] of stdout, trimmed.
    pub stdout: String,
    /// The last [`TAIL_BYTES`] of stderr, trimmed.
    pub stderr: String,
}

impl WriteOutput {
    /// stdout then stderr, as the dialog shows a failure.
    pub fn combined(&self) -> String {
        [self.stdout.as_str(), self.stderr.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n")
    }
}

/// `chunk` appended to `buf`, which keeps only its last `cap` bytes. Pure.
pub fn push_tail(buf: &mut Vec<u8>, chunk: &[u8], cap: usize) {
    buf.extend_from_slice(chunk);
    if buf.len() > cap {
        let cut = buf.len() - cap;
        buf.drain(..cut);
    }
}

/// Read a pipe to its end on its own thread, keeping the tail in `buf`;
/// `done` fires at EOF.
fn tail_drain<R: Read + Send + 'static>(pipe: Option<R>, buf: Arc<Mutex<Vec<u8>>>, done: mpsc::Sender<()>) {
    std::thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if let Ok(mut b) = buf.lock() {
                            push_tail(&mut b, &chunk[..n], TAIL_BYTES);
                        }
                    }
                }
            }
        }
        let _ = done.send(());
    });
}

fn text_of(buf: &Arc<Mutex<Vec<u8>>>) -> String {
    let bytes = buf.lock().map(|b| b.clone()).unwrap_or_default();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// Run git in `dir` with the read-only base env of [`command`] (no prompt,
/// stdin closed, console hidden), without the inherited variables in
/// `remove`, plus `env` (set after the removal, so a value passed here is
/// never stripped by the same name in `remove`). Killed with its whole tree
/// once `timeout` passes (`Err` = [`TIMED_OUT`]); a non-zero exit is an `Ok`
/// with `success == false`.
pub fn run_write<I, S>(
    dir: &Path,
    args: I,
    env: &[(OsString, OsString)],
    remove: &[&str],
    timeout: Duration,
) -> Result<WriteOutput, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let deadline = Instant::now() + timeout;
    let mut cmd = command(dir, None);
    cmd.args(args);
    for k in remove {
        cmd.env_remove(k);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own group, so the kill reaches hooks and gpg too (Windows: the job below).
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("git: {e}"))?;
    crate::runs::process_tree::adopt(Some(child.id()));
    let (out_buf, err_buf) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (done_tx, done_rx) = mpsc::channel();
    tail_drain(child.stdout.take(), out_buf.clone(), done_tx.clone());
    tail_drain(child.stderr.take(), err_buf.clone(), done_tx);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                kill_tree(&mut child);
                return Err(format!("git: {e}"));
            }
        }
        if Instant::now() >= deadline {
            kill_tree(&mut child);
            break None;
        }
        std::thread::sleep(POLL);
    };
    // Both pipes closed, or the grace passed: take what came.
    let grace = Instant::now() + DRAIN_GRACE;
    for _ in 0..2 {
        let left = grace.saturating_duration_since(Instant::now());
        if done_rx.recv_timeout(left).is_err() {
            break;
        }
    }
    let Some(status) = status else { return Err(TIMED_OUT.to_string()) };
    Ok(WriteOutput { success: status.success(), stdout: text_of(&out_buf), stderr: text_of(&err_buf) })
}

/// Kill git and everything it started (group / job), then reap it.
fn kill_tree(child: &mut std::process::Child) {
    crate::runs::sidecar::kill_process_group(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// Each path as a literal pathspec (`:(literal)<path>`): a name holding `*`,
/// `?` or `[` matches only itself, and one starting with `:` is no magic.
pub fn literal_pathspecs(paths: &[String]) -> Vec<String> {
    paths.iter().map(|p| format!(":(literal){p}")).collect()
}

#[cfg(test)]
#[path = "gitx_write_tests.rs"]
mod tests;
