//! `(node_execpath, shell_PATH)` recovered from the user's login shell.
//!
//! GUI-launched apps (and some IDE-spawned dev servers) inherit a minimal PATH
//! that lacks Homebrew/nvm/fnm/volta, so `node`/`claude`/`codex` can't be found.
//! We probe the login shell. Crucially, `node` is often a *lazy shell function*
//! (nvm/fnm) rather than a binary on PATH, so we resolve it by actually running
//! `node` and asking for `process.execPath` — that works no matter how the
//! version manager exposes it.
//!
//! The shell is `$SHELL`, else `/bin/zsh` on macOS and `/bin/bash` on Linux;
//! Windows is not probed.
//!
//! The probe is bounded by [`PROBE_TIMEOUT`]. On 2026-11-30 a stale
//! `~/.pyenv/shims/.pyenv-shim` lock made `pyenv rehash` (run from `.zshrc`)
//! wait 60 s, and every resume waited with it.

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{mpsc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use crate::procs::HideConsole;

/// `(node_execpath, shell_PATH)`; `(None, None)` when the probe failed.
pub type ShellEnv = (Option<String>, Option<String>);

/// A healthy login shell answers in about a second; past this its rc files
/// are stuck, and callers use the fallbacks of `resolve_node_bin`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// A failed probe is tried again once this long has passed.
const RETRY_AFTER: Duration = Duration::from_secs(60);

// -l (login) + -i (interactive) so profile AND rc files (nvm/fnm shims) are
// sourced. Markers bracket the values so rc-file noise is ignored.
const SCRIPT: &str = "printf '__PUPPETEER_NODE__:'; \
     node -e 'process.stdout.write(process.execPath)' 2>/dev/null; \
     printf '\\n__PUPPETEER_PATH__:%s\\n' \"$PATH\"";

static CACHE: Cache = Cache::new();

/// The login shell's environment. The first call runs the probe (callers that
/// come meanwhile wait for that same run); a success is kept for the app's
/// lifetime.
pub fn probe_shell_env() -> ShellEnv {
    CACHE.get(probe, RETRY_AFTER)
}

enum State {
    Unprobed,
    FirstProbe,
    Ready(ShellEnv),
    Failed(Instant),
    Retrying,
}

/// A failure is not kept for good (the user may fix their shell), but a retry
/// runs on its own thread while callers go on with `(None, None)`: callers
/// waiting on it in turn would put a timeout on every resume and spawn while
/// the shell stays broken. Only the first probe is waited for, since without it
/// an nvm-only `node` is not found at all.
struct Cache {
    state: Mutex<State>,
    done: Condvar,
}

impl Cache {
    const fn new() -> Self {
        Self { state: Mutex::new(State::Unprobed), done: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&'static self, probe: fn() -> Option<ShellEnv>, retry_after: Duration) -> ShellEnv {
        let mut state = self.lock();
        loop {
            match &*state {
                State::Ready(env) => return env.clone(),
                State::FirstProbe => {}
                State::Retrying => return ShellEnv::default(),
                State::Failed(at) if at.elapsed() < retry_after => return ShellEnv::default(),
                State::Unprobed | State::Failed(_) => break,
            }
            state = self.done.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        let first = matches!(*state, State::Unprobed);
        *state = if first { State::FirstProbe } else { State::Retrying };
        drop(state);
        if first {
            return self.settle(probe());
        }
        std::thread::spawn(move || self.settle(probe()));
        ShellEnv::default()
    }

    fn settle(&self, found: Option<ShellEnv>) -> ShellEnv {
        let mut state = self.lock();
        *state = match &found {
            Some(env) => State::Ready(env.clone()),
            None => State::Failed(Instant::now()),
        };
        self.done.notify_all();
        found.unwrap_or_default()
    }
}

fn probe() -> Option<ShellEnv> {
    let os = super::bin_locations::current_os();
    // Windows: no login shell to ask. Settled as found, so no retry or warning
    // follows; `resolve_node_bin` falls back to PATH and the install folders.
    let Some(shell) = super::bin_locations::login_shell(os, std::env::var("SHELL").ok().as_deref()) else {
        return Some(ShellEnv::default());
    };
    let started = Instant::now();
    match run_shell(&shell, &["-lic", SCRIPT], PROBE_TIMEOUT) {
        Ok(out) => Some(parse(&out)),
        Err(RunError::TimedOut) => {
            tracing::warn!(
                event = "shell_env_slow",
                ms = started.elapsed().as_millis() as u64,
                timeout_ms = PROBE_TIMEOUT.as_millis() as u64
            );
            None
        }
        Err(RunError::Io(e)) => {
            tracing::warn!(event = "shell_env_failed", error = %e);
            None
        }
        Err(RunError::Failed(status)) => {
            tracing::warn!(event = "shell_env_failed", %status);
            None
        }
    }
}

fn parse(out: &str) -> ShellEnv {
    let extract = |marker: &str| -> Option<String> {
        let idx = out.find(marker)? + marker.len();
        let line = out[idx..].lines().next().unwrap_or("").trim();
        (!line.is_empty()).then(|| line.to_string())
    };
    (extract("__PUPPETEER_NODE__:"), extract("__PUPPETEER_PATH__:"))
}

#[derive(Debug)]
enum RunError {
    Io(std::io::Error),
    Failed(ExitStatus),
    TimedOut,
}

/// Run `shell args`, returning its stdout once it exits with success; killed
/// once `timeout` has passed. Only the shell is killed: what its rc files
/// started runs on (a new process group would let us kill those too, but an
/// interactive shell in a background group stops itself for the terminal when
/// the app runs from one, as under `tauri dev`).
fn run_shell(shell: &str, args: &[&str], timeout: Duration) -> Result<String, RunError> {
    let mut child = Command::new(shell).hide_console()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(RunError::Io)?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    // Read on another thread: a shell writing more than the pipe holds would
    // otherwise block before it exits, and we would wait for nothing.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => return Err(kill(&mut child)),
            Err(e) => {
                kill(&mut child);
                return Err(RunError::Io(e));
            }
        }
    };
    // Something the shell started in the background may still hold stdout.
    let out = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| RunError::TimedOut)?;
    if !status.success() {
        return Err(RunError::Failed(status));
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn kill(child: &mut Child) -> RunError {
    let _ = child.kill();
    let _ = child.wait();
    RunError::TimedOut
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn cache() -> &'static Cache {
        Box::leak(Box::new(Cache::new()))
    }

    #[cfg(unix)]
    #[test]
    fn a_hung_shell_is_killed_at_the_timeout() {
        let pid_file = std::env::temp_dir().join(format!("puppeteer-shell-env-{}", std::process::id()));
        let script = format!("echo $$ > '{}'; sleep 5", pid_file.display());
        let started = Instant::now();
        let result = run_shell("/bin/sh", &["-c", &script], Duration::from_millis(300));
        assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());

        let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        let _ = std::fs::remove_file(&pid_file);
        // Killed and reaped: no such process any more.
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "shell {pid} still runs");
    }

    #[cfg(unix)]
    #[test]
    fn a_quick_shell_gives_node_and_path() {
        let out = run_shell(
            "/bin/sh",
            &["-c", "echo rc noise; printf '__PUPPETEER_NODE__:/x/node\\n__PUPPETEER_PATH__:/a:/b\\n'"],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(parse(&out), (Some("/x/node".into()), Some("/a:/b".into())));
        // No node in the login shell: PATH still helps.
        assert_eq!(parse("__PUPPETEER_NODE__:\n__PUPPETEER_PATH__:/a\n"), (None, Some("/a".into())));
        assert!(matches!(run_shell("/bin/sh", &["-c", "exit 3"], Duration::from_secs(5)), Err(RunError::Failed(_))));
    }

    #[test]
    fn callers_share_the_first_probe_and_do_not_wait_again_after_it_fails() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn slow_failure() -> Option<ShellEnv> {
            CALLS.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            None
        }
        let cache = cache();
        let callers: Vec<_> =
            (0..3).map(|_| std::thread::spawn(move || cache.get(slow_failure, Duration::from_secs(60)))).collect();
        for c in callers {
            assert_eq!(c.join().unwrap(), ShellEnv::default());
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);

        let started = Instant::now();
        assert_eq!(cache.get(slow_failure, Duration::from_secs(60)), ShellEnv::default());
        assert!(started.elapsed() < Duration::from_millis(50), "{:?}", started.elapsed());
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_probe_is_retried_in_the_background_and_a_success_is_kept() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn fails_once() -> Option<ShellEnv> {
            match CALLS.fetch_add(1, Ordering::SeqCst) {
                0 => None,
                _ => Some((Some("/n/node".into()), None)),
            }
        }
        let cache = cache();
        assert_eq!(cache.get(fails_once, Duration::ZERO), ShellEnv::default());
        // Starts the retry, without waiting for it.
        assert_eq!(cache.get(fails_once, Duration::ZERO), ShellEnv::default());
        let started = Instant::now();
        let env = loop {
            let env = cache.get(fails_once, Duration::ZERO);
            if env.0.is_some() || started.elapsed() > Duration::from_secs(2) {
                break env;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(env, (Some("/n/node".into()), None));
        assert_eq!(cache.get(fails_once, Duration::ZERO), env);
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }
}
