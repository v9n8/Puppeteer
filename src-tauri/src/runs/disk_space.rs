//! Warns when the disk a running session works on is nearly full (CO-17).
//!
//! In conductor run `af5876ed` a worker's build filled the disk (one worktree
//! build took 7–8.7 GB): its commands failed with ENOSPC, it died mid-turn,
//! and the conductor's own nudge was lost with it. Nothing told the user the
//! disk was running out. While a run is live, the app now looks at the free
//! space of the disks each live run writes on (its worktree or folder, and the
//! app's data folder) every minute; under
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

/// Title and body of the OS notification, in the app's language (`en` | `vi`).
pub fn notice_text(lang: &str, avail: u64, path: &str) -> (String, String) {
    let gb = avail as f64 / 1024f64.powi(3);
    if lang == "vi" {
        ("Ổ đĩa sắp đầy".into(), format!("Còn {gb:.1} GB trên ổ đĩa chứa {path}. Các Session đang chạy sẽ lỗi khi ổ đầy."))
    } else {
        ("Disk almost full".into(), format!("{gb:.1} GB left on the disk that holds {path}. Running sessions fail once it is full."))
    }
}

/// The disk holding `path` (its device id on unix, its volume serial on
/// Windows) and the bytes left on it for an unprivileged process. `None` when
/// it cannot be read.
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

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::available;

#[cfg(not(any(unix, windows)))]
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

/// The disks to warn about now, out of those measured this tick (device id →
/// bytes left), noting each in `warned`. Only a disk measured with room again
/// forgets its warning: one not measured this tick (no live run on it for a
/// moment, as workers come and go) keeps it, or it would be warned about again
/// almost every minute.
pub fn plan(disks: &HashMap<u64, u64>, warned: &mut HashMap<u64, Instant>, now: Instant) -> Vec<u64> {
    warned.retain(|dev, _| disks.get(dev).is_none_or(|avail| *avail < LOW_BYTES));
    let mut out: Vec<u64> = disks.iter().filter(|(dev, avail)| due(**avail, warned.get(*dev).copied(), now)).map(|(dev, _)| *dev).collect();
    out.sort_unstable();
    for dev in &out {
        warned.insert(*dev, now);
    }
    out
}

/// Each of the `live` runs with the folder it writes in: a worker's worktree
/// (under the app's data folder, maybe on another disk than the project), the
/// folder an external session runs in, or else the project.
async fn run_paths(db: &crate::db::Db, live: &[String]) -> Vec<(String, String)> {
    if live.is_empty() {
        return Vec::new();
    }
    let sql = format!(
        "SELECT r.id, COALESCE(NULLIF(r.worktree_path, ''), NULLIF(r.session_cwd, ''), p.path) AS path
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id IN ({})",
        vec!["?"; live.len()].join(", ")
    );
    let mut query = sqlx::query(&sql);
    for run_id in live {
        query = query.bind(run_id);
    }
    match query.fetch_all(db).await {
        Ok(rows) => rows.iter().map(|row| (row.get("id"), row.get("path"))).collect(),
        Err(e) => {
            tracing::warn!(event = "disk_space_paths_failed", error = %e);
            Vec::new()
        }
    }
}

async fn tick(app: &tauri::AppHandle, db: &crate::db::Db, warned: &mut HashMap<u64, Instant>) {
    let Some(registry) = app.try_state::<crate::runs::RunRegistry>() else { return };
    let live: Vec<String> = registry.lock().await.keys().cloned().collect();
    // Disk → (bytes left, a path on it, live runs on it).
    let mut disks: HashMap<u64, (u64, String, Vec<String>)> = HashMap::new();
    for (run_id, path) in run_paths(db, &live).await {
        let Some((dev, avail)) = available(Path::new(&path)) else { continue };
        disks.entry(dev).or_insert_with(|| (avail, path, Vec::new())).2.push(run_id);
    }
    // The app's own data (the DB, the worker worktrees) is written by every run,
    // and may sit on a disk no run's folder is on.
    if !live.is_empty() {
        if let Some((dev, avail, dir)) = crate::data_root::root_dir().ok().and_then(|d| available(&d).map(|(dev, a)| (dev, a, d))) {
            disks.entry(dev).or_insert_with(|| (avail, dir.to_string_lossy().into_owned(), Vec::new()));
        }
    }
    let left: HashMap<u64, u64> = disks.iter().map(|(dev, (avail, _, _))| (*dev, *avail)).collect();
    let lang = crate::runs::language_prompt::app_language(db).await;
    for dev in plan(&left, warned, Instant::now()) {
        let Some((avail, path, runs)) = disks.remove(&dev) else { continue };
        let line = message(avail, &path);
        tracing::warn!(event = "disk_space_low", path = %path, available = avail);
        for run_id in &runs {
            warn_run(app, registry.inner(), run_id, &line).await;
        }
        use tauri_plugin_notification::NotificationExt;
        let (title, body) = notice_text(lang, avail, &path);
        if let Err(error) = app.notification().builder().title(title).body(body).show() {
            tracing::warn!(event = "disk_space_notify_failed", path = %path, %error);
        }
    }
}

/// The warning in a live run's log, and on its open screens now.
async fn warn_run(app: &tauri::AppHandle, registry: &crate::runs::RunRegistry, run_id: &str, line: &str) {
    let Some(log_buf) = registry.lock().await.get(run_id).map(|h| h.log_buf.clone()) else { return };
    log_buf.lock().await.push_str(&format!("[log:warn] {line}\n"));
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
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

    /// M6: a low disk that had no live run for a tick (workers coming and
    /// going) is not warned about again before REPEAT.
    #[test]
    fn a_disk_not_measured_for_a_tick_keeps_its_warning() {
        let now = Instant::now();
        let mut warned = HashMap::new();
        let low = HashMap::from([(7, 1)]);
        assert_eq!(plan(&low, &mut warned, now), [7]);
        assert!(plan(&HashMap::new(), &mut warned, now + TICK).is_empty());
        assert!(plan(&low, &mut warned, now + 2 * TICK).is_empty());
        assert_eq!(plan(&low, &mut warned, now + REPEAT), [7]);
    }

    /// M6: only a disk measured with room again forgets its warning, so a new
    /// drop warns at once.
    #[test]
    fn a_disk_with_room_again_is_warned_at_once_when_low_again() {
        let now = Instant::now();
        let mut warned = HashMap::new();
        assert_eq!(plan(&HashMap::from([(7, 1), (8, LOW_BYTES)]), &mut warned, now), [7]);
        assert!(plan(&HashMap::from([(7, LOW_BYTES)]), &mut warned, now + TICK).is_empty());
        assert_eq!(plan(&HashMap::from([(7, 1)]), &mut warned, now + 2 * TICK), [7]);
    }

    /// M5: a run is measured where it writes: its worker worktree, else the
    /// folder its session runs in, else its project.
    #[tokio::test]
    async fn a_run_is_measured_where_it_writes() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/proj', '2026-01-01')")
            .execute(&db)
            .await
            .unwrap();
        for (id, worktree, cwd) in [
            ("r-wt", Some("/data/worktrees/r-wt"), Some("/proj/sub")),
            ("r-cwd", Some(""), Some("/proj/sub")),
            ("r-proj", None, Some("")),
            ("r-idle", None, None),
        ] {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at, worktree_path, session_cwd) VALUES (?, 'p', 'session', 'running', 'c', ?, ?)")
                .bind(id)
                .bind(worktree)
                .bind(cwd)
                .execute(&db)
                .await
                .unwrap();
        }
        let live = ["r-wt", "r-cwd", "r-proj", "r-gone"].map(String::from);
        let mut got = run_paths(&db, &live).await;
        got.sort();
        let want = [("r-cwd", "/proj/sub"), ("r-proj", "/proj"), ("r-wt", "/data/worktrees/r-wt")];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }

    #[test]
    fn the_line_says_how_much_is_left_and_where() {
        let m = message(3 * 1024 * 1024 * 1024 + 300 * 1024 * 1024, "/Users/me/proj");
        assert!(m.starts_with("⚠ Low disk space: 3.3 GB left on the disk that holds /Users/me/proj."));
        assert!(m.contains("ENOSPC"));
    }

    #[test]
    fn the_notice_follows_the_app_language() {
        let avail = 3 * 1024 * 1024 * 1024 + 300 * 1024 * 1024;
        let (title, body) = notice_text("en", avail, "/Users/me/proj");
        assert_eq!(title, "Disk almost full");
        assert_eq!(body, "3.3 GB left on the disk that holds /Users/me/proj. Running sessions fail once it is full.");
        let (title, body) = notice_text("vi", avail, "/Users/me/proj");
        assert_eq!(title, "Ổ đĩa sắp đầy");
        assert!(body.starts_with("Còn 3.3 GB trên ổ đĩa chứa /Users/me/proj."), "{body}");
    }

    /// A refused OS notification is logged, not dropped with `let _ =`.
    #[test]
    fn a_refused_notice_is_logged() {
        let src = include_str!("disk_space.rs");
        let dropped = src.split(concat!("let _", " =")).skip(1).any(|rest| rest.split(';').next().unwrap_or("").contains(".show()"));
        assert!(!dropped, "an OS notification error is dropped");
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
