//! Keeps the Mac from idle-sleeping while a session runs (CO-16).
//!
//! In conductor run `af5876ed` the machine idle-slept twice mid-run: a worker
//! stood still for 533 s and 898 s and a `git merge` took 14 minutes, about 38
//! minutes lost in all. While at least one run is live, the app holds
//! `/usr/bin/caffeinate -i`; it lets go once none is. Only idle sleep is held
//! off: closing the lid still sleeps the Mac.
//!
//! `caffeinate` is a system tool, so no new crate and no FFI. It is started
//! with `-w <app pid>` and an empty environment: it ends on its own if the app
//! dies, and it is handed none of the app's variables.

use std::time::Duration;

/// Switch of the keep-awake hold.
pub const FEATURE: &str = "app.keep_awake";

/// How often the live run count is looked at.
const TICK: Duration = Duration::from_secs(15);

/// Whether the hold should be on now.
pub fn should_hold(feature_on: bool, live_runs: usize) -> bool {
    feature_on && live_runs > 0
}

/// Start the check (app setup). Does nothing off macOS for now: the Windows /
/// Linux phase brings its own way to hold sleep off.
pub fn start(app: tauri::AppHandle, db: crate::db::Db) {
    if !cfg!(target_os = "macos") {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut hold: Option<tokio::process::Child> = None;
        loop {
            let live = live_runs(&app).await;
            let want = should_hold(crate::features::is_on(&db, FEATURE).await, live);
            // A hold whose process died (killed by hand) is taken up again below.
            if hold.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
                hold = None;
            }
            if want && hold.is_none() {
                hold = caffeinate();
            } else if !want {
                if let Some(mut child) = hold.take() {
                    let _ = child.kill().await;
                }
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

async fn live_runs(app: &tauri::AppHandle) -> usize {
    use tauri::Manager;
    match app.try_state::<crate::runs::RunRegistry>() {
        Some(registry) => registry.lock().await.len(),
        None => 0,
    }
}

fn caffeinate() -> Option<tokio::process::Child> {
    tokio::process::Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| tracing::warn!(event = "keep_awake_spawn_failed", error = %e))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_is_on_only_while_a_run_is_live_and_the_switch_is_on() {
        assert!(should_hold(true, 1));
        assert!(should_hold(true, 3));
        assert!(!should_hold(true, 0));
        assert!(!should_hold(false, 2));
    }

    #[test]
    fn the_switch_is_registered_and_on_by_default() {
        let (module, prop) = crate::features::entry(FEATURE).unwrap();
        assert_eq!(module.id, "app");
        assert!(prop.unwrap().default);
    }
}
