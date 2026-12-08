//! Writes a live run's log to its file, one chunk of new bytes at a time
//! (`log_buf::flush` hands it what was not written yet). Moved out of
//! `runs/sidecar.rs`.

use std::path::{Path, PathBuf};

/// Appends each chunk to the run's log file. A fresh log (not a resume)
/// replaces whatever file was there atomically (temp + rename) on the first
/// flush; a failed append is cut back and redone on the next one.
pub struct LogFlusher {
    path: PathBuf,
    /// Bytes of the file before this run's log (the log of a resumed run).
    base: u64,
    /// Bytes this run put in the file. Counts file bytes only, so the buffer
    /// dropping lines it could not write never moves the cut-back point.
    written: u64,
    /// The file must be replaced first (fresh log).
    fresh: bool,
    /// An append may have left a partial write behind.
    torn: bool,
}

impl LogFlusher {
    pub fn new(path: PathBuf, merge_existing: bool) -> Self {
        let mut base = if merge_existing { std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) } else { 0 };
        // A log that ends mid-line (its writer was killed) would glue the
        // resumed turn's first line onto the fragment: end that line first
        // (review-3 L2).
        if base > 0 && !ends_with_newline(&path) && Self::append_newline(&path).is_ok() {
            base += 1;
        }
        LogFlusher { path, base, written: 0, fresh: !merge_existing, torn: false }
    }

    fn append_newline(path: &Path) -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().append(true).open(path)?;
        std::io::Write::write_all(&mut f, b"\n")
    }

    /// Write `chunk`, the log bytes after the last successful flush. Whether
    /// they are all in the file now; on false the caller sends them again.
    pub fn flush(&mut self, chunk: &str) -> bool {
        let chunk = chunk.as_bytes();
        if self.fresh {
            let ok = self.replace(chunk).is_ok();
            if ok {
                (self.fresh, self.written) = (false, chunk.len() as u64);
            }
            return ok;
        }
        // Nothing new: the file is not touched.
        if chunk.is_empty() && !self.torn {
            return true;
        }
        if self.torn {
            let cut = std::fs::OpenOptions::new()
                .write(true)
                .open(&self.path)
                .and_then(|f| f.set_len(self.base + self.written));
            if cut.is_err() {
                return false;
            }
            self.torn = false;
        }
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, chunk));
        match appended {
            Ok(()) => self.written += chunk.len() as u64,
            Err(_) => self.torn = true,
        }
        !self.torn
    }

    fn replace(&self, bytes: &[u8]) -> std::io::Result<()> {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = self.path.with_file_name(format!(".{name}.flush-tmp"));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

/// Whether the file's last byte is a newline (false when unreadable).
fn ends_with_newline(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut last = [0u8; 1];
    std::fs::File::open(path)
        .and_then(|mut f| {
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)
        })
        .is_ok_and(|()| last[0] == b'\n')
}

#[cfg(test)]
mod tests {
    use super::{ends_with_newline, LogFlusher};

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-log-flush-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn stamp(p: &std::path::Path) -> (u64, std::time::SystemTime) {
        let m = std::fs::metadata(p).unwrap();
        (m.len(), m.modified().unwrap())
    }

    #[test]
    fn fresh_log_replaces_then_only_appends_when_grown() {
        let p = tmp("r1.log");
        std::fs::write(&p, "stale from an earlier run\n").unwrap();
        let mut f = LogFlusher::new(p.clone(), false);
        assert!(f.flush("line 1\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "line 1\n");
        // Nothing new: the file is not touched (mtime/size stay).
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().append(true).open(&p).unwrap().set_modified(old).unwrap();
        let before = stamp(&p);
        assert!(f.flush(""));
        assert!(f.flush(""));
        assert_eq!(stamp(&p), before);
        // New bytes are appended (same inode, never shorter).
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&p).unwrap());
        assert!(f.flush("line 2\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "line 1\nline 2\n");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&p).unwrap()), ino);
        assert!(!p.with_file_name(".r1.log.flush-tmp").exists());
    }

    #[test]
    fn resumed_log_appends_after_the_existing_one() {
        let p = tmp("r2.log");
        std::fs::write(&p, "turn 1\n").unwrap();
        let mut f = LogFlusher::new(p.clone(), true);
        assert!(f.flush(""));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n");
        assert!(f.flush("--- resumed ---\nturn 2\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n--- resumed ---\nturn 2\n");
        // A torn append is cut back to what was flushed, then redone.
        f.torn = true;
        std::fs::write(&p, "turn 1\n--- resumed ---\nturn 2\ngarbage").unwrap();
        assert!(f.flush("turn 3\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n--- resumed ---\nturn 2\nturn 3\n");
    }

    /// Review-3 L2: resuming onto a log that ends mid-line starts on a new
    /// line instead of gluing the first new line onto the fragment.
    #[test]
    fn resumed_log_cut_mid_line_starts_on_a_new_line() {
        let p = tmp("r3.log");
        std::fs::write(&p, "turn 1\n{\"type\":\"assi").unwrap();
        let mut f = LogFlusher::new(p.clone(), true);
        assert!(f.flush("--- resumed ---\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n{\"type\":\"assi\n--- resumed ---\n");
        // The cut-back of a torn append keeps that newline.
        f.torn = true;
        assert!(f.flush("turn 2\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "turn 1\n{\"type\":\"assi\n--- resumed ---\nturn 2\n");
        // A complete log or an empty / missing one gets nothing added.
        let q = tmp("r4.log");
        std::fs::write(&q, "turn 1\n").unwrap();
        LogFlusher::new(q.clone(), true);
        assert_eq!(std::fs::read_to_string(&q).unwrap(), "turn 1\n");
        let e = tmp("r5.log");
        std::fs::write(&e, "").unwrap();
        LogFlusher::new(e.clone(), true);
        assert_eq!(std::fs::read_to_string(&e).unwrap(), "");
        assert!(!ends_with_newline(&tmp("missing.log")));
    }

    /// A write that fails reports it, so the caller keeps the bytes and sends
    /// them again; nothing is counted as written.
    #[test]
    fn a_failed_write_says_so_and_is_redone() {
        let p = tmp("r6.log");
        let mut f = LogFlusher::new(p.clone(), false);
        assert!(f.flush("one\n"));
        let gone = p.with_file_name("gone");
        std::fs::create_dir_all(gone.join("r6.log")).unwrap();
        let mut blocked = LogFlusher::new(gone.join("r6.log"), true);
        assert!(!blocked.flush("two\n"));
        assert!(!blocked.flush("two\n"));
        assert_eq!(blocked.written, 0);
        assert!(f.flush("two\n"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "one\ntwo\n");
    }
}
