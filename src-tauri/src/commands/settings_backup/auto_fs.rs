//! The automatic backup's file work in the chosen folder: write the file atomically, remove the
//! temp files a killed run left, keep the newest N. Blocking calls: run it in `spawn_blocking`.
//! The folder is never created. Uses `std`, `tracing` and [`super::auto_plan`] only, so a scratch
//! crate can include it to check the Windows / Linux build.

use super::auto_plan::{
    backup_name, classify, is_stale_temp, os_of, temp_name, to_prune, Os, Problem, FOLDER_MISSING,
    RETRY_GAPS_MS,
};
use chrono::{DateTime, Utc};
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
#[path = "auto_fs_tests.rs"]
mod tests;

/// The file-system calls a run makes, so tests can make one of them fail.
pub trait Fs: Send + Sync {
    /// Create `path` (it must not exist; never follows an existing name), owner-only on Unix,
    /// write `data` and flush it to the disk.
    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Names of the regular files in `dir`: folders and symlinks are left out.
    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>>;
    /// Flush `dir`'s entries to the disk, so a rename in it survives a power loss.
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }
}

pub struct StdFs;

impl Fs for StdFs {
    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // Closed before the rename: Windows cannot rename a file this process still holds.
        let mut file = options.open(path)?;
        file.write_all(data)?;
        file.sync_all()
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir)?.flatten() {
            // `DirEntry::file_type` does not follow a symlink.
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                if let Some(name) = entry.file_name().to_str() {
                    names.push(name.to_string());
                }
            }
        }
        Ok(names)
    }

    // Windows cannot open a folder as a file, so there it stays a no-op.
    #[cfg(unix)]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::File::open(dir)?.sync_all()
    }
}

/// The file system with the rules of the OS whose errors it returns.
#[derive(Clone)]
pub struct Io {
    pub fs: Arc<dyn Fs>,
    pub os: Os,
    pub gaps_ms: &'static [u64],
}

impl Io {
    pub fn system() -> Self {
        Self { fs: Arc::new(StdFs), os: os_of(std::env::consts::OS), gaps_ms: &RETRY_GAPS_MS }
    }

    /// `op`, tried again after each gap while the error says another program holds the file.
    pub fn retry<T>(&self, mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        let mut gaps = self.gaps_ms.iter();
        loop {
            match op() {
                Err(e) if classify(e.kind(), e.raw_os_error(), self.os).retryable => match gaps.next() {
                    Some(ms) => std::thread::sleep(Duration::from_millis(*ms)),
                    None => return Err(e),
                },
                done => return done,
            }
        }
    }

    pub fn problem(&self, e: &io::Error, what: &str) -> Problem {
        Problem::new(classify(e.kind(), e.raw_os_error(), self.os).code, format!("{what}: {e}"))
    }

    /// Delete `path`; one already gone counts as deleted.
    pub fn remove(&self, path: &Path) -> io::Result<()> {
        self.retry(|| match self.fs.remove_file(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            done => done,
        })
    }
}

/// What a successful write left to report.
#[derive(Debug)]
pub struct Stored {
    pub size: u64,
    /// The first file rotation could not delete; the next run tries again.
    pub prune: Option<Problem>,
    /// The first stale temp file that could not be removed (logged only).
    pub sweep: Option<Problem>,
}

/// `dir` exists and is a folder. Never creates it: a missing USB drive or share must not turn
/// into a new local folder.
pub fn check_dir(io: &Io, dir: &Path) -> Result<(), Problem> {
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(Problem::new(FOLDER_MISSING, dir.display().to_string())),
        Err(e) => Err(io.problem(&e, &dir.display().to_string())),
    }
}

/// One run's file work: check the folder, remove stale temps, write `data` under its name for
/// `now`, then delete the oldest automatic backups beyond `keep`.
pub fn store(io: &Io, dir: &Path, now: DateTime<Utc>, rand8: &str, data: &[u8], keep: usize) -> Result<Stored, Problem> {
    check_dir(io, dir)?;
    let sweep = sweep_stale(io, dir, now);
    let name = backup_name(now);
    let size = write_atomic(io, dir, &name, &temp_name(now, rand8), data)?;
    Ok(Stored { size, prune: prune(io, dir, keep, &name), sweep })
}

/// Write `data` to `dir/temp`, then rename it to `dir/name`. On any error the temp file is
/// removed, so no partial backup is left. The folder is synced after the rename: `prune` deletes
/// older backups next, and a new name lost to a power loss would leave fewer than `keep`.
pub fn write_atomic(io: &Io, dir: &Path, name: &str, temp: &str, data: &[u8]) -> Result<u64, Problem> {
    let temp_path = dir.join(temp);
    let written = match io.fs.write_new(&temp_path, data) {
        // Someone else's file of that name: not ours to remove.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(io.problem(&e, temp)),
        written => written,
    };
    match written.and_then(|()| io.retry(|| io.fs.rename(&temp_path, &dir.join(name)))) {
        Ok(()) => {
            // The file is in place already; a folder that cannot be synced does not fail the run.
            if let Err(e) = io.fs.sync_dir(dir) {
                let code = classify(e.kind(), e.raw_os_error(), io.os).code;
                tracing::warn!(event = "auto_backup_dir_sync_failed", code);
            }
            Ok(data.len() as u64)
        }
        Err(e) => {
            // A temp file this fails to remove is swept by a later run once it is an hour old.
            if let Err(left) = io.remove(&temp_path) {
                let code = classify(left.kind(), left.raw_os_error(), io.os).code;
                tracing::warn!(event = "auto_backup_temp_left", code);
            }
            Err(io.problem(&e, name))
        }
    }
}

/// Remove the temp files of runs that died over an hour ago; other dot-files are never touched.
pub fn sweep_stale(io: &Io, dir: &Path, now: DateTime<Utc>) -> Option<Problem> {
    let names = io.fs.file_names(dir).ok()?;
    let mut first = None;
    for name in names.iter().filter(|n| is_stale_temp(n, now)) {
        if let Err(e) = io.remove(&dir.join(name)) {
            first.get_or_insert_with(|| io.problem(&e, name));
        }
    }
    first
}

/// Delete the oldest automatic backups in `dir` beyond `keep`. `written` (this run's file)
/// always stays and counts as one of `keep`, even when a clock set back gave it the oldest name.
/// A file that cannot be deleted does not stop the others; the first one is reported.
pub fn prune(io: &Io, dir: &Path, keep: usize, written: &str) -> Option<Problem> {
    let mut names = match io.fs.file_names(dir) {
        Ok(names) => names,
        Err(e) => return Some(io.problem(&e, &dir.display().to_string())),
    };
    let room = match names.iter().position(|n| n == written) {
        Some(i) => {
            names.remove(i);
            keep.saturating_sub(1)
        }
        None => keep,
    };
    let mut first = None;
    for name in to_prune(&names, room) {
        if let Err(e) = io.remove(&dir.join(&name)) {
            first.get_or_insert_with(|| io.problem(&e, &name));
        }
    }
    first
}
