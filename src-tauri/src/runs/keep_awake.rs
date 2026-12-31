//! Keeps the computer from idle-sleeping while a session runs (CO-16), while
//! Remote Control runs with its own switch on (DV-34), or around the next slot
//! of a schedule with its own switch on (`slots`).
//!
//! In conductor run `af5876ed` the machine idle-slept twice mid-run: a worker
//! stood still for 533 s and 898 s and a `git merge` took 14 minutes, about 38
//! minutes lost in all. While at least one run is live, the app holds idle
//! sleep off; it lets go once none is. Only idle sleep is held off: closing the
//! lid still sleeps the machine. The same hold serves Remote Control: idle
//! sleep drops the relay socket and the phone loses the Host.
//!
//! - macOS: `/usr/bin/caffeinate -i -w <app pid>`, with an empty environment:
//!   it ends on its own if the app dies, and it is handed none of the app's
//!   variables.
//! - Linux: `systemd-inhibit --what=idle:sleep … cat`, with only `PATH`. `cat`
//!   reads a pipe the app keeps open, so when the app dies the pipe closes,
//!   `cat` ends and the lock with it (`sleep infinity` would hold it forever).
//! - Windows: `SetThreadExecutionState` on a thread of its own (`win.rs`), as
//!   the state belongs to the thread that set it.
//!
//! System tools and one Kernel32 call: no new crate.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

mod hold;
mod slots;

use hold::{Backend, Keeper};
use crate::procs::HideConsole;

#[cfg(windows)]
mod win;

/// Switch of the keep-awake hold for runs.
pub const FEATURE: &str = "app.keep_awake";

/// Switch of the keep-awake hold before schedule runs (off by default).
pub const SCHEDULES_FEATURE: &str = "app.keep_awake_schedules";

/// How often the live run count, the Remote Control hold and the schedule
/// slots are looked at.
const TICK: Duration = Duration::from_secs(15);

/// Whether the hold should be on now. `remote_hold` (Remote Control's own
/// switch, its agent running) and `schedule_soon` (its own switch, a slot
/// near, `slots::soon`) do not depend on `feature_on`.
pub fn should_hold(feature_on: bool, live_runs: usize, remote_hold: bool, schedule_soon: bool) -> bool {
    (feature_on && live_runs > 0) || remote_hold || schedule_soon
}

/// How an OS holds idle sleep off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Caffeinate,
    SystemdInhibit,
    ThreadState,
}

/// Picked from the OS name rather than `#[cfg]`, so every arm is built and
/// tested on every OS. `None`: no known way, nothing is held.
fn kind(os: &str) -> Option<Kind> {
    match os {
        "macos" => Some(Kind::Caffeinate),
        "linux" => Some(Kind::SystemdInhibit),
        "windows" => Some(Kind::ThreadState),
        _ => None,
    }
}

/// A hold process to start.
#[derive(Debug, PartialEq, Eq)]
struct HoldSpec {
    program: PathBuf,
    args: Vec<String>,
    /// The only variable passed (the environment is cleared).
    path_env: Option<OsString>,
    /// stdin is a pipe the app keeps open (else null).
    stdin_pipe: bool,
}

fn caffeinate(pid: u32) -> HoldSpec {
    HoldSpec {
        program: PathBuf::from("/usr/bin/caffeinate"),
        args: vec!["-i".into(), "-w".into(), pid.to_string()],
        path_env: None,
        stdin_pipe: false,
    }
}

fn systemd_inhibit(program: PathBuf, path_env: OsString) -> HoldSpec {
    let args = ["--what=idle:sleep", "--who=Puppeteer", "--why=Puppeteer is running a session, Remote Control or an upcoming schedule", "--mode=block", "cat"];
    HoldSpec {
        program,
        args: args.map(String::from).to_vec(),
        // `systemd-inhibit` finds `cat` through it (NixOS has no /bin/cat).
        path_env: Some(path_env),
        stdin_pipe: true,
    }
}

fn spec(kind: Kind, pid: u32, path_var: Option<&OsStr>) -> Result<HoldSpec, String> {
    match kind {
        Kind::Caffeinate => Ok(caffeinate(pid)),
        Kind::SystemdInhibit => {
            // Looked up at every take, so installing it later works without a restart.
            // No PATH: an empty entry would mean the current folder, so do not look.
            let Some(path) = path_var.filter(|p| !p.is_empty()) else {
                return Err("systemd-inhibit not found on PATH".into());
            };
            match super::codex_bin::find_on_path("systemd-inhibit", path) {
                Some(program) => Ok(systemd_inhibit(program, path.to_os_string())),
                None => Err("systemd-inhibit not found on PATH".into()),
            }
        }
        Kind::ThreadState => Err("the thread execution state is not a process".into()),
    }
}

fn command(spec: &HoldSpec) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(&spec.program);
    cmd.hide_console();
    cmd.args(&spec.args).env_clear();
    if let Some(path) = &spec.path_env {
        cmd.env("PATH", path);
    }
    cmd.stdin(if spec.stdin_pipe { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    cmd
}

/// A hold that is a child process (`caffeinate`, `systemd-inhibit`). Its stdin
/// pipe lives in the `Child` and closes when the child is dropped.
struct ChildBackend(Kind);

impl Backend for ChildBackend {
    type Hold = tokio::process::Child;

    fn take(&self) -> Result<tokio::process::Child, String> {
        let spec = spec(self.0, std::process::id(), std::env::var_os("PATH").as_deref())?;
        command(&spec).spawn().map_err(|e| e.to_string())
    }

    fn holds(&self, child: &mut tokio::process::Child) -> bool {
        matches!(child.try_wait(), Ok(None))
    }

    fn release(&self, mut child: tokio::process::Child) -> impl Future<Output = ()> + Send {
        async move {
            let _ = child.kill().await;
        }
    }
}

/// Off Windows there is no thread execution state; a stub keeps `start`
/// compiling (and checked) on every OS, and `kind` never picks it there.
#[cfg(not(windows))]
mod win {
    use std::future::Future;

    pub struct ThreadBackend;

    impl super::Backend for ThreadBackend {
        type Hold = ();

        fn take(&self) -> Result<(), String> {
            Err("no thread execution state off Windows".into())
        }

        fn holds(&self, _hold: &mut ()) -> bool {
            false
        }

        fn release(&self, _hold: ()) -> impl Future<Output = ()> + Send {
            async {}
        }
    }
}

/// Start the check (app setup). Does nothing on an OS with no known way.
pub fn start(app: tauri::AppHandle, db: crate::db::Db) {
    match kind(std::env::consts::OS) {
        Some(Kind::ThreadState) => run(app, db, win::ThreadBackend),
        Some(k) => run(app, db, ChildBackend(k)),
        None => {}
    }
}

fn run<B: Backend + Send + Sync + 'static>(app: tauri::AppHandle, db: crate::db::Db, backend: B) {
    tauri::async_runtime::spawn(async move {
        let mut keeper = Keeper::new(backend);
        loop {
            let live = live_runs(&app).await;
            let remote = remote_hold(&app, &db).await;
            let schedule = slots::soon(&db, chrono::Utc::now()).await;
            let want = should_hold(crate::features::is_on(&db, FEATURE).await, live, remote, schedule);
            if let Some(w) = keeper.tick(want).await {
                tracing::warn!(event = w.event, error = %w.reason);
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn remote_hold(app: &tauri::AppHandle, db: &crate::db::Db) -> bool {
    use tauri::Manager;
    match app.try_state::<crate::remote::RemoteState>() {
        Some(state) => state.keeps_awake(db).await,
        None => false,
    }
}

async fn live_runs(app: &tauri::AppHandle) -> usize {
    use tauri::Manager;
    match app.try_state::<crate::runs::RunRegistry>() {
        Some(registry) => registry.lock().await.len(),
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_is_on_only_while_a_run_is_live_and_the_switch_is_on() {
        assert!(should_hold(true, 1, false, false));
        assert!(should_hold(true, 3, false, false));
        assert!(should_hold(true, 2, false, false));
        assert!(!should_hold(true, 0, false, false));
        assert!(!should_hold(false, 2, false, false));
        assert!(!should_hold(false, 3, false, false));
    }

    #[test]
    fn remote_control_holds_with_or_without_runs_and_the_run_switch() {
        assert!(should_hold(true, 0, true, false));
        assert!(should_hold(false, 0, true, false));
        assert!(should_hold(false, 2, true, false));
    }

    #[test]
    fn a_near_schedule_holds_with_or_without_runs_and_the_run_switch() {
        assert!(should_hold(false, 0, false, true));
        assert!(should_hold(true, 0, false, true));
        assert!(should_hold(false, 2, false, true));
    }

    #[test]
    fn the_switch_is_registered_and_on_by_default() {
        let (module, prop) = crate::features::entry(FEATURE).unwrap();
        assert_eq!(module.id, "app");
        assert!(prop.unwrap().default);
    }

    #[test]
    fn the_schedule_switch_is_registered_off_and_in_backup() {
        let (module, prop) = crate::features::entry(SCHEDULES_FEATURE).unwrap();
        let prop = prop.unwrap();
        assert_eq!(module.id, "app");
        assert!(!prop.default && prop.opt_in);
        assert_eq!(prop.depends_on, [crate::schedules::FEATURE]);
        let setting = prop.key(module);
        assert_eq!(setting, "feature.app.keep_awake_schedules");
        assert!(crate::commands::settings::is_portable_setting(&setting));
    }

    #[test]
    fn each_os_gets_its_own_way_to_hold_sleep_off() {
        assert_eq!(kind("macos"), Some(Kind::Caffeinate));
        assert_eq!(kind("linux"), Some(Kind::SystemdInhibit));
        assert_eq!(kind("windows"), Some(Kind::ThreadState));
        assert_eq!(kind("freebsd"), None);
    }

    #[test]
    fn the_mac_command_is_the_same_as_before() {
        let spec = caffeinate(42);
        let want = HoldSpec {
            program: "/usr/bin/caffeinate".into(),
            args: vec!["-i".into(), "-w".into(), "42".into()],
            path_env: None,
            stdin_pipe: false,
        };
        assert_eq!(spec, want);
        let cmd = command(&spec);
        let cmd = cmd.as_std();
        assert_eq!(cmd.get_program(), "/usr/bin/caffeinate");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["-i", "-w", "42"]);
        assert_eq!(cmd.get_envs().count(), 0);
    }

    #[test]
    fn the_linux_command_inhibits_idle_and_sleep_around_cat_with_only_path() {
        let spec = systemd_inhibit("/usr/bin/systemd-inhibit".into(), "/usr/bin:/bin".into());
        let args = ["--what=idle:sleep", "--who=Puppeteer", "--why=Puppeteer is running a session, Remote Control or an upcoming schedule", "--mode=block", "cat"];
        assert_eq!(spec.program, PathBuf::from("/usr/bin/systemd-inhibit"));
        assert_eq!(spec.args, args);
        assert_eq!(spec.path_env, Some("/usr/bin:/bin".into()));
        assert!(spec.stdin_pipe);
        let cmd = command(&spec);
        let envs: Vec<_> = cmd.as_std().get_envs().collect();
        assert_eq!(envs, [(OsStr::new("PATH"), Some(OsStr::new("/usr/bin:/bin")))]);
    }

    #[test]
    fn a_missing_systemd_inhibit_is_an_error_not_a_crash() {
        // No PATH or an empty one is never looked up, so whatever sits in the
        // current folder cannot be taken for the tool.
        let nowhere = std::env::temp_dir().join(format!("puppeteer_keep_awake_{}_none", std::process::id()));
        for path in [None, Some(OsStr::new("")), Some(nowhere.as_os_str())] {
            let err = spec(Kind::SystemdInhibit, 1, path).unwrap_err();
            assert!(err.contains("systemd-inhibit"), "{err}");
        }
        assert!(spec(Kind::ThreadState, 1, None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn systemd_inhibit_is_found_on_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("puppeteer_keep_awake_{}_path", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("systemd-inhibit");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([dir.join("missing"), dir.clone()]).unwrap();
        let got = spec(Kind::SystemdInhibit, 1, Some(&path));
        let _ = std::fs::remove_dir_all(&dir);
        let got = got.unwrap();
        assert_eq!(got.program, tool);
        assert_eq!(got.path_env, Some(path));
    }
}
