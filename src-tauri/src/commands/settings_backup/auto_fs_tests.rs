use super::super::auto_plan::{temp_name, DISK_FULL, FILE_IN_USE, NO_PERMISSION, OTHER};
use super::super::tests::dir;
use super::*;
use chrono::TimeDelta;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-22T10:00:00Z").unwrap().with_timezone(&Utc)
}

/// The real file system, with one call made to fail.
#[derive(Default)]
struct Faulty {
    /// Create the file, then fail the write with this raw OS error.
    write_fails: Option<i32>,
    /// Every rename fails with this raw OS error.
    rename_fails: Option<i32>,
    renames: AtomicUsize,
    /// The next delete of this name fails with EACCES.
    remove_fails_once: Mutex<Option<String>>,
    /// Every folder sync fails with this raw OS error.
    sync_dir_fails: Option<i32>,
    synced: Mutex<Vec<PathBuf>>,
}

impl Fs for Faulty {
    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        match self.write_fails {
            Some(raw) => {
                StdFs.write_new(path, &data[..1])?;
                Err(io::Error::from_raw_os_error(raw))
            }
            None => StdFs.write_new(path, data),
        }
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.renames.fetch_add(1, Ordering::SeqCst);
        match self.rename_fails {
            Some(raw) => Err(io::Error::from_raw_os_error(raw)),
            None => StdFs.rename(from, to),
        }
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let mut once = self.remove_fails_once.lock().unwrap();
        if once.as_deref().is_some_and(|n| path.ends_with(n)) {
            *once = None;
            return Err(io::Error::from_raw_os_error(13));
        }
        StdFs.remove_file(path)
    }
    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        StdFs.file_names(dir)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.synced.lock().unwrap().push(dir.to_path_buf());
        match self.sync_dir_fails {
            Some(raw) => Err(io::Error::from_raw_os_error(raw)),
            None => StdFs.sync_dir(dir),
        }
    }
}

fn io_with(fs: Faulty, os: Os) -> Io {
    Io { fs: Arc::new(fs), os, gaps_ms: &[1, 1, 1, 1] }
}

fn mac() -> Io {
    io_with(Faulty::default(), Os::Mac)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn auto(day: u32) -> String {
    format!("puppeteer-auto-202612{day:02}-000000Z.puppeteer-backup")
}

fn seed(dir: &Path, files: &[String]) {
    for f in files {
        fs::write(dir.join(f), "{}").unwrap();
    }
}

#[test]
fn a_backup_is_written_owner_only_without_a_temp() {
    let d = dir();
    let stored = store(&mac(), &d.0, now(), "0a1b2c3d", b"{\"a\":1}", 10).unwrap();
    assert_eq!(stored.size, 7);
    assert_eq!(stored.prune, None);
    let name = backup_name(now());
    assert_eq!(names(&d.0), vec![name.clone()]);
    assert_eq!(fs::read(d.0.join(&name)).unwrap(), b"{\"a\":1}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(d.0.join(&name)).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_failed_write_leaves_no_temp_and_rotates_nothing() {
    // ENOSPC after the temp file exists.
    let d = dir();
    let old = vec![auto(1), auto(2)];
    seed(&d.0, &old);
    let io = io_with(Faulty { write_fails: Some(28), ..Default::default() }, Os::Mac);
    let err = store(&io, &d.0, now(), "0a1b2c3d", b"data", 1).unwrap_err();
    assert_eq!(err.code, DISK_FULL);
    assert_eq!(names(&d.0), old, "no temp, no new file, old backups kept");
}

#[test]
fn a_held_file_is_retried_then_reported_and_the_temp_removed() {
    // ERROR_SHARING_VIOLATION on every rename (a sync client holds the target).
    let d = dir();
    seed(&d.0, &[auto(1)]);
    let faulty = Faulty { rename_fails: Some(32), ..Default::default() };
    let io = io_with(faulty, Os::Windows);
    let err = store(&io, &d.0, now(), "0a1b2c3d", b"data", 1).unwrap_err();
    assert_eq!(err.code, FILE_IN_USE);
    assert!(err.detail.starts_with(&backup_name(now())), "{}", err.detail);
    assert_eq!(names(&d.0), vec![auto(1)]);
}

#[test]
fn a_rename_is_tried_five_times_on_windows_only() {
    // A lasting ERROR_ACCESS_DENIED is retried too, then reported as a permission problem.
    for (os, raw, tries, code) in [(Os::Windows, 32, 5, FILE_IN_USE), (Os::Windows, 5, 5, NO_PERMISSION), (Os::Mac, 32, 1, OTHER)] {
        let d = dir();
        let faulty = Arc::new(Faulty { rename_fails: Some(raw), ..Default::default() });
        let io = Io { fs: faulty.clone(), os, gaps_ms: &[1, 1, 1, 1] };
        assert_eq!(write_atomic(&io, &d.0, "b", "t", b"x").unwrap_err().code, code, "{os:?} {raw}");
        assert_eq!(faulty.renames.load(Ordering::SeqCst), tries, "{os:?} {raw}");
        assert!(names(&d.0).is_empty());
    }
}

#[test]
fn the_folder_is_synced_once_after_the_rename_only() {
    let d = dir();
    let faulty = Arc::new(Faulty::default());
    let io = Io { fs: faulty.clone(), os: Os::Mac, gaps_ms: &[1] };
    assert_eq!(write_atomic(&io, &d.0, "b", "t", b"xy").unwrap(), 2);
    assert_eq!(*faulty.synced.lock().unwrap(), vec![d.0.clone()]);

    // The rename fails: nothing new to make durable.
    let faulty = Arc::new(Faulty { rename_fails: Some(13), ..Default::default() });
    let io = Io { fs: faulty.clone(), os: Os::Mac, gaps_ms: &[1] };
    assert!(write_atomic(&io, &d.0, "c", "t2", b"x").is_err());
    assert!(faulty.synced.lock().unwrap().is_empty());
}

#[test]
fn a_folder_sync_error_is_logged_and_the_backup_kept() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::WARN).with_second_dispatcher().start();
    let d = dir();
    let io = io_with(Faulty { sync_dir_fails: Some(5), ..Default::default() }, Os::Mac);
    assert_eq!(write_atomic(&io, &d.0, "b", "t", b"xyz").unwrap(), 3);
    assert_eq!(names(&d.0), vec!["b".to_string()]);
    assert!(lines.text().contains("auto_backup_dir_sync_failed"), "{}", lines.text());
}

#[test]
fn rotation_keeps_the_newest_and_touches_nothing_else() {
    let d = dir();
    let others = [
        "puppeteer-settings-2026-12-01.puppeteer-backup",
        "notes.txt",
        "puppeteer-auto-20200101-000000Z (1).puppeteer-backup",
    ];
    seed(&d.0, &others.map(String::from));
    fs::create_dir(d.0.join("puppeteer-auto-20200101-000000Z.puppeteer-backup")).unwrap();
    let mut written = Vec::new();
    for i in 0..5 {
        let at = now() + TimeDelta::hours(i);
        assert_eq!(store(&mac(), &d.0, at, "0a1b2c3d", b"{}", 3).unwrap().prune, None);
        written.push(backup_name(at));
    }
    let mut want: Vec<String> = written[2..].to_vec();
    want.extend(others.map(String::from));
    want.push("puppeteer-auto-20200101-000000Z.puppeteer-backup".into());
    want.sort();
    assert_eq!(names(&d.0), want);
    assert!(d.0.join("puppeteer-auto-20200101-000000Z.puppeteer-backup").is_dir());
}

#[test]
fn a_file_that_cannot_be_deleted_does_not_stop_rotation() {
    let d = dir();
    let files: Vec<String> = (1..=5).map(auto).collect();
    seed(&d.0, &files);
    let faulty = Faulty { remove_fails_once: Mutex::new(Some(auto(1))), ..Default::default() };
    let io = io_with(faulty, Os::Mac);
    let err = prune(&io, &d.0, 2, "").expect("reported");
    assert_eq!(err.code, NO_PERMISSION);
    assert!(err.detail.starts_with(&auto(1)), "{}", err.detail);
    assert_eq!(names(&d.0), vec![auto(1), auto(4), auto(5)]);
    assert_eq!(prune(&io, &d.0, 2, ""), None, "the next run removes it");
    assert_eq!(names(&d.0), vec![auto(4), auto(5)]);
}

#[test]
fn the_file_just_written_stays_when_the_clock_went_back() {
    // The newest backups are from 20–22 Dec; the clock now says 1 Dec, so this run's name sorts first.
    let d = dir();
    seed(&d.0, &[auto(20), auto(21), auto(22)]);
    let back = DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z").unwrap().with_timezone(&Utc);
    assert_eq!(store(&mac(), &d.0, back, "0a1b2c3d", b"{}", 2).unwrap().prune, None);
    assert_eq!(names(&d.0), vec![backup_name(back), auto(22)]);
    // keep 1: only this run's file.
    let later = back + TimeDelta::hours(1);
    store(&mac(), &d.0, later, "0a1b2c3d", b"{}", 1).unwrap();
    assert_eq!(names(&d.0), vec![backup_name(later)]);
}

#[test]
fn stale_temps_go_other_dot_files_stay() {
    let d = dir();
    let stale = temp_name(now() - TimeDelta::hours(2), "deadbeef");
    let fresh = temp_name(now() - TimeDelta::minutes(10), "cafebabe");
    seed(&d.0, &[stale.clone(), fresh.clone(), ".DS_Store".into(), ".dropbox".into()]);
    store(&mac(), &d.0, now(), "0a1b2c3d", b"{}", 10).unwrap();
    let left = names(&d.0);
    assert!(!left.contains(&stale));
    for kept in [fresh, ".DS_Store".into(), ".dropbox".into(), backup_name(now())] {
        assert!(left.contains(&kept), "{kept}");
    }
}

#[test]
fn a_missing_folder_is_reported_and_never_created() {
    let d = dir();
    let gone: PathBuf = d.0.join("Backups");
    let err = store(&mac(), &gone, now(), "0a1b2c3d", b"{}", 10).unwrap_err();
    assert_eq!(err.code, FOLDER_MISSING);
    assert!(!gone.exists());
    // A file where the folder should be.
    fs::write(&gone, "x").unwrap();
    assert_eq!(check_dir(&mac(), &gone).unwrap_err().code, FOLDER_MISSING);
}

#[test]
fn a_folder_with_spaces_and_accents_works() {
    let d = dir();
    let folder = d.0.join("Tài liệu").join("Backup 1");
    fs::create_dir_all(&folder).unwrap();
    store(&mac(), &folder, now(), "0a1b2c3d", b"{}", 10).unwrap();
    assert_eq!(names(&folder), vec![backup_name(now())]);
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_no_permission_and_leaves_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o500)).unwrap();
    let result = store(&Io::system(), &d.0, now(), "0a1b2c3d", b"{}", 10);
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o700)).unwrap();
    // Root writes anyway: nothing to check then.
    if let Err(err) = result {
        assert_eq!(err.code, NO_PERMISSION);
        assert!(names(&d.0).is_empty());
    }
}
