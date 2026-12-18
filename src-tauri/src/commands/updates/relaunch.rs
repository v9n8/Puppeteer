//! Start the installed version after an update.
//!
//! macOS: `request_restart` re-runs the binary inside the bundle directly, which macOS does
//! not treat as an app launch, so the new window opens behind the app the user is in. A
//! detached `/bin/sh` helper instead waits for this process to end (the single-instance lock
//! goes with it), then asks LaunchServices (`open -n <bundle>`) to start the app, which brings
//! it to the front like a launch from the Dock. A dev / unbundled binary, or a helper that
//! cannot start, falls back to `request_restart`.
//!
//! Linux keeps `request_restart`. Windows never gets here (its installer ends the process).

use tauri::AppHandle;

#[cfg(any(target_os = "macos", test))]
use std::ffi::OsString;
#[cfg(any(target_os = "macos", test))]
use std::path::{Path, PathBuf};

/// Bounded wait: 200 ticks × 0.1 s = 20 s. The quit cleanup already ran before the handover,
/// so this process normally ends well under a second later; 20 s covers a slow
/// `RunEvent::Exit` / plugin teardown. Past it, the helper launches anyway.
#[cfg(any(target_os = "macos", test))]
const WAIT_TICKS: u32 = 200;
#[cfg(any(target_os = "macos", test))]
const OPEN: &str = "/usr/bin/open";

/// Fixed text; every value arrives as a positional parameter ($1 pid, $2 bundle, $3 ticks,
/// $4 open binary), so a bundle path can never be read as shell code. `exec` turns the helper
/// into `open`, which returns once LaunchServices started the app: nothing lingers.
#[cfg(any(target_os = "macos", test))]
const SCRIPT: &str =
    r#"i=0; while kill -0 "$1" 2>/dev/null && [ "$i" -lt "$3" ]; do sleep 0.1; i=$((i+1)); done; exec "$4" -n "$2""#;

/// The `.app` bundle holding `exe` (`<bundle>.app/Contents/MacOS/<exe>`), or `None` for a
/// binary outside a bundle (dev build). The path is taken as is, not resolved.
#[cfg(any(target_os = "macos", test))]
fn bundle_from_exe(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    if macos.file_name()? != "MacOS" {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name()? != "Contents" {
        return None;
    }
    let bundle = contents.parent()?;
    if bundle.extension()? != "app" {
        return None;
    }
    Some(bundle.to_path_buf())
}

/// Arguments for `/bin/sh`: the fixed script, `$0`, then the values as separate arguments.
#[cfg(any(target_os = "macos", test))]
fn helper_argv(pid: u32, bundle: &Path, ticks: u32, open: &str) -> Vec<OsString> {
    vec![
        "-c".into(),
        SCRIPT.into(),
        "sh".into(),
        pid.to_string().into(),
        bundle.as_os_str().to_owned(),
        ticks.to_string().into(),
        open.into(),
    ]
}

/// Starts the helper in its own process group with no stdio, so neither a group signal nor
/// a closed pipe from this exiting process reaches it. Never waited on.
#[cfg(target_os = "macos")]
fn spawn_helper(bundle: &Path) -> std::io::Result<()> {
    use crate::procs::HideConsole;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new("/bin/sh")
        .hide_console()
        .args(helper_argv(std::process::id(), bundle, WAIT_TICKS, OPEN))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// The handover step of `restart_after_update`: runs after the quit question and cleanup.
pub fn restart(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        match std::env::current_exe().ok().as_deref().and_then(bundle_from_exe) {
            None => tracing::info!(event = "update_relaunch_no_bundle"),
            Some(bundle) => match spawn_helper(&bundle) {
                // `exit`, not `restart`: the helper starts the new process. The quit is
                // confirmed, so `ExitRequested` goes through and `RunEvent::Exit` cleans up.
                Ok(()) => {
                    app.exit(0);
                    return;
                }
                Err(e) => tracing::warn!(
                    event = "update_relaunch_spawn_failed",
                    bundle = %bundle.display(),
                    error = %e
                ),
            },
        }
    }
    app.request_restart();
}

#[cfg(test)]
#[path = "relaunch_tests.rs"]
mod tests;
