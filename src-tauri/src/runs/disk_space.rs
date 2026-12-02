//! Warns when the disk a running session works on is nearly full (CO-17).
//!
//! In conductor run `af5876ed` a worker's build filled the disk (one worktree
//! build took 7–8.7 GB): its commands failed with ENOSPC, it died mid-turn,
//! and the conductor's own nudge was lost with it. Nothing told the user the
//! disk was running out. While a run is live, the app now looks at the free
//! space of the disk holding each live run's project every minute; under
//! [`LOW_BYTES`] it shows an OS notification and a warning line in those
//! runs. It never stops or refuses a run.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use sqlx::Row;
use tauri::{Emitter, Manager};

/// Switch of the warning.
pub const FEATURE: &str = "app.disk_space_warning";

/// Free space under which a disk counts as nearly full.
pub const LOW_BYTES: u64 = 10 * 1024 * 1024 * 1024;

const TICK: Duration = Duration::from_secs(60);

/// A disk still low is warned about again after this long.
const REPEAT: Duration = Duration::from_secs(30 * 60);

/// Whether to warn about a disk now: it is low, and it was not warned about
/// within [`REPEAT`]. A disk that recovered forgets its last warning (the
/// caller drops it), so a new drop warns at once.
pub fn due(avail: u64, last: Option<Instant>, now: Instant) -> bool {
    avail < LOW_BYTES && last.is_none_or(|at| now.duration_since(at) >= REPEAT)
}

/// The warning line, with the space left in GB (as `df -h` counts them).
pub fn message(avail: u64, path: &str) -> String {
    format!(
        "⚠ Low disk space: {:.1} GB left on the disk that holds {path}. Commands, builds and this session's \
         log fail once it is full (ENOSPC); free some space.",
        avail as f64 / 1024f64.powi(3)
    )
}

/// The disk holding `path` (its device id) and the bytes left on it for an
/// unprivileged process. `None` when it cannot be read.
#[cfg(unix)]
pub fn available(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path).ok()?.dev();
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a NUL-terminated path and `stat` a writable statvfs.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)] // the field types differ between platforms
    let avail = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
    Some((dev, avail))
}

#[cfg(not(unix))]
pub fn available(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// Start the check (app setup).
pub fn start(app: tauri::AppHandle, db: crate::db::Db) {
    tauri::async_runtime::spawn(async move {
        let mut warned: HashMap<u64, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(TICK).await;
            if crate::features::is_on(&db, FEATURE).await {
                tick(&app, &db, &mut warned).await;
            }
        }
    });
}

async fn tick(app: &tauri::AppHandle, db: &crate::db::Db, warned: &mut HashMap<u64, Instant>) {
    let Some(registry) = app.try_state::<crate::runs::RunRegistry>() else { return };
    let live: Vec<String> = registry.lock().await.keys().cloned().collect();
    // Disk → (bytes left, project path, live runs on it).
    let mut disks: HashMap<u64, (u64, String, Vec<String>)> = HashMap::new();
    for run_id in live {
        let path = sqlx::query("SELECT p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?")
            .bind(&run_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
            .map(|row| row.get::<String, _>("path"));
        let Some(path) = path else { continue };
        let Some((dev, avail)) = available(Path::new(&path)) else { continue };
        disks.entry(dev).or_insert_with(|| (avail, path, Vec::new())).2.push(run_id);
    }
    let now = Instant::now();
    warned.retain(|dev, _| disks.get(dev).is_some_and(|(avail, _, _)| *avail < LOW_BYTES));
    for (dev, (avail, path, runs)) in disks {
        if !due(avail, warned.get(&dev).copied(), now) {
            continue;
        }
        warned.insert(dev, now);
        let line = message(avail, &path);
        tracing::warn!(event = "disk_space_low", path = %path, available = avail);
        for run_id in &runs {
            warn_run(app, registry.inner(), run_id, &line).await;
        }
        use tauri_plugin_notification::NotificationExt;
        let _ = app
            .notification()
            .builder()
            .title("Disk almost full")
            .body(format!(
                "{:.1} GB left on the disk that holds {path}. Running sessions fail once it is full.",
                avail as f64 / 1024f64.powi(3)
            ))
            .show();
    }
}

/// The warning in a live run's log, and on its open screens now.
async fn warn_run(app: &tauri::AppHandle, registry: &crate::runs::RunRegistry, run_id: &str, line: &str) {
    let Some(log_buf) = registry.lock().await.get(run_id).map(|h| h.log_buf.clone()) else { return };
    log_buf.lock().await.push_str(&format!("[log:warn] {line}\n"));
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::Output {
            run_id: run_id.to_string(),
            line: line.to_string(),
            is_stderr: false,
        });
    }
    let _ = app.emit(
        &format!("run:output:{run_id}"),
        serde_json::json!({ "run_id": run_id, "line": line, "is_stderr": false, "level": "warn" }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_disk_is_warned_at_once_then_every_half_hour() {
        let now = Instant::now();
        assert!(due(LOW_BYTES - 1, None, now));
        assert!(!due(LOW_BYTES, None, now), "10 GB left is not low");
        assert!(!due(1, Some(now), now + Duration::from_secs(29 * 60)));
        assert!(due(1, Some(now), now + REPEAT));
    }

    #[test]
    fn the_line_says_how_much_is_left_and_where() {
        let m = message(3 * 1024 * 1024 * 1024 + 300 * 1024 * 1024, "/Users/me/proj");
        assert!(m.starts_with("⚠ Low disk space: 3.3 GB left on the disk that holds /Users/me/proj."));
        assert!(m.contains("ENOSPC"));
    }

    #[cfg(unix)]
    #[test]
    fn the_free_space_of_a_real_disk_is_read() {
        let dir = std::env::temp_dir();
        let (dev, avail) = available(&dir).unwrap();
        assert_eq!(dev, {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(&dir).unwrap().dev() as u64
        });
        assert!(avail > 0);
        assert!(available(Path::new("/no/such/dir/here")).is_none());
    }

    #[test]
    fn the_switch_is_registered_and_on_by_default() {
        let (module, prop) = crate::features::entry(FEATURE).unwrap();
        assert_eq!(module.id, "app");
        assert!(prop.unwrap().default);
    }
}
