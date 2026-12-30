//! Replace a run log's tail with one record line (rewind, re-fork), so that a
//! failure changes nothing: the callers then report "nothing was changed" and
//! keep the run as it was, which must be true of the log too.
//!
//! The line is written in place over the tail's head and the file is cut right
//! after it; the bytes the line covers and the size are read first, so a
//! failure at any step can put them back. No temp file + rename: that doubles
//! the writes on a large log and swaps the file under anyone holding it open.
//! No fsync, as for the other in-place run-log writers (`log_flusher`,
//! `turn_cut`): a crash between the write and the cut leaves the record before
//! the rest of the old tail, whose engine start records keep it from being
//! pending.

use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde_json::Value;

/// The file operations the replace needs, so tests can fail any one of them
/// part way: no real file fails a write after its open and a first write
/// succeeded, on every platform.
trait TailFile {
    fn size(&mut self) -> io::Result<u64>;
    /// Up to `max` bytes from `at` (fewer when the file ends first).
    fn read_part(&mut self, at: u64, max: usize) -> io::Result<Vec<u8>>;
    fn write_part(&mut self, at: u64, bytes: &[u8]) -> io::Result<()>;
    fn truncate(&mut self, len: u64) -> io::Result<()>;
}

impl TailFile for std::fs::File {
    fn size(&mut self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn read_part(&mut self, at: u64, max: usize) -> io::Result<Vec<u8>> {
        self.seek(SeekFrom::Start(at))?;
        let mut bytes = Vec::new();
        Read::take(&mut *self, max as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn write_part(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(at))?;
        self.write_all(bytes)
    }

    fn truncate(&mut self, len: u64) -> io::Result<()> {
        std::fs::File::set_len(self, len)
    }
}

/// Cut the log at `offset` and write `record` as its last line.
pub(super) fn replace_tail(path: &Path, offset: u64, record: &Value) -> Result<(), String> {
    let line = format!("{record}\n").into_bytes();
    // One read + write handle: a positioned write needs a non-append handle,
    // and an append-only one may not truncate on Windows.
    let mut file =
        super::rewind::open_log(path, OpenOptions::new().read(true).write(true)).map_err(|e| e.to_string())?;
    replace(&mut file, offset, &line).map_err(|e| e.to_string())
}

/// On success the file is its first `offset` bytes + `line`. On error it is as
/// it was, unless putting it back fails too (warned).
///
/// No `catch_unwind`: the line is built before the file is opened and, from the
/// first write to the last cut, only file calls run (no indexing, no `unwrap`),
/// so a panic can only come before anything changed. Keep it so.
fn replace(f: &mut impl TailFile, offset: u64, line: &[u8]) -> io::Result<()> {
    let size = f.size()?;
    let saved = f.read_part(offset, line.len())?;
    let end = offset + line.len() as u64;
    let done = f.write_part(offset, line).and_then(|()| f.truncate(end));
    if let Err(e) = done {
        if let Err(r) = restore(f, offset, &saved, size, end) {
            tracing::warn!(event = "run_log_restore_failed", error = %r);
        }
        return Err(e);
    }
    Ok(())
}

/// Put back the bytes the line covered. The size changed only when the line ran
/// past the old end; otherwise no cut, which would drop what another writer
/// appended since. The cut runs even when the bytes could not be put back, so
/// a line that ran past the old end does not stay; the first error wins.
fn restore(f: &mut impl TailFile, offset: u64, saved: &[u8], size: u64, end: u64) -> io::Result<()> {
    let put_back = f.write_part(offset, saved);
    let cut = if end > size { f.truncate(size) } else { Ok(()) };
    put_back.and(cut)
}

#[cfg(test)]
#[path = "log_tail_tests.rs"]
mod tests;
