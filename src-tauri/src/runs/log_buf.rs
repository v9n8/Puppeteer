//! A live run's log buffer: what writers push and the drain has not written to
//! the log file yet. Every writer only appends (`push_str`); the drain flushes
//! the buffer to the file and drops what landed there, so a long session keeps
//! only about one flush tick of its log in memory. History is read from the
//! file plus the lines not written yet (`unwritten`).

use tokio::sync::Mutex;

use super::log_flusher::LogFlusher;

/// Most bytes one run keeps while its log file cannot be written. Normally the
/// buffer holds one tick of output (KBs); this only bites on a failing disk.
pub const CAP: usize = 16 * 1024 * 1024;

pub struct LogBuf {
    /// Log bytes before `pending`: written to the file (or dropped by the cap)
    /// and gone from memory. `base + i` is the log offset of `pending[i]`.
    base: usize,
    /// Not in the file yet.
    pending: String,
    cap: usize,
    /// This session already got its turn-cut mark (`turn_cut::push_live`).
    /// A flag, because the mark may be flushed out of `pending` by then.
    pub turn_cut: bool,
    /// Bumped when a flush copies `pending` out and again when it ends (written or not):
    /// odd while a write may be landing in the file. A history replay reads the file
    /// between two equal even values (`remote::replay_live`).
    flush_epoch: u64,
}

impl Default for LogBuf {
    fn default() -> Self {
        Self::new()
    }
}

impl LogBuf {
    pub fn new() -> Self {
        Self::with_cap(CAP)
    }

    pub(crate) fn with_cap(cap: usize) -> Self {
        LogBuf { base: 0, pending: String::new(), cap, turn_cut: false, flush_epoch: 0 }
    }

    pub fn push_str(&mut self, s: &str) {
        self.pending.push_str(s);
        if self.pending.len() > self.cap {
            self.drop_oldest();
        }
    }

    /// The part of the log not written yet. While nothing was flushed (no
    /// drain runs) that is the whole log. Only tests read it: a history
    /// replay takes `unwritten`.
    #[cfg(test)]
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// Where `pending` starts in the log, and a copy of it up to its last
    /// newline (`all`: the whole of it, the last line unfinished or not).
    fn unflushed(&self, all: bool) -> (usize, String) {
        let end = if all { self.pending.len() } else { self.pending.rfind('\n').map_or(0, |i| i + 1) };
        (self.base, self.pending[..end].to_owned())
    }

    pub(crate) fn flush_epoch(&self) -> u64 {
        self.flush_epoch
    }

    /// The flush epoch and the complete lines not in the file yet. An unfinished
    /// last line stays out: it is not a whole record yet.
    pub(crate) fn unwritten(&self) -> (u64, String) {
        (self.flush_epoch, self.unflushed(false).1)
    }

    /// The log up to offset `end` is in the file: drop it. Bytes the cap
    /// dropped meanwhile already moved `base`, so only the rest goes.
    fn flushed(&mut self, end: usize) {
        if end > self.base {
            let n = (end - self.base).min(self.pending.len());
            self.pending.drain(..n);
            self.base += n;
        }
    }

    /// Over the cap (the file keeps failing): drop the oldest whole lines down
    /// to half the cap, so a failing disk costs one drop per half cap, not one
    /// per line. Cuts only after a newline (always a char boundary); with no
    /// newline in the kept half, keeps just the unfinished last line.
    fn drop_oldest(&mut self) {
        let bytes = self.pending.as_bytes();
        let must = bytes.len().saturating_sub(self.cap / 2).max(1);
        let cut = match bytes[must - 1..].iter().position(|&b| b == b'\n') {
            Some(i) => must + i,
            None => bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1),
        };
        if cut == 0 {
            return;
        }
        self.pending.drain(..cut);
        self.base += cut;
        tracing::warn!(event = "run_log_dropped", bytes = cut);
        if self.pending.is_empty() || self.pending.ends_with('\n') {
            self.pending.push_str(&dropped_notice(cut));
        }
    }
}

fn dropped_notice(bytes: usize) -> String {
    format!("[log:warn] ⚠ {bytes} bytes of this session's log were dropped: the log file could not be written.\n")
}

/// What one flush wrote (or tried to): log offset `start` and the bytes from
/// there. `LiveRecords` reads its records from it.
pub struct Chunk {
    pub start: usize,
    pub text: String,
}

/// Write what the file is missing: copy it out under a short lock, write it
/// with no lock held (writers never wait on the disk), then drop exactly the
/// bytes that landed. A failed write drops nothing; the next flush retries.
/// `all`: the final flush, unfinished last line included. Call it through
/// `LiveRecords::flush`, which emits the chunk's records.
pub async fn flush(log_buf: &Mutex<LogBuf>, file: &mut LogFlusher, all: bool) -> Chunk {
    flush_with(log_buf, all, |text| file.flush(text)).await
}

pub(super) async fn flush_with(log_buf: &Mutex<LogBuf>, all: bool, write: impl FnOnce(&str) -> bool) -> Chunk {
    let (start, text) = {
        let mut b = log_buf.lock().await;
        b.flush_epoch += 1;
        b.unflushed(all)
    };
    let written = write(&text);
    let mut b = log_buf.lock().await;
    if written {
        b.flushed(start + text.len());
    }
    b.flush_epoch += 1;
    Chunk { start, text }
}

#[cfg(test)]
#[path = "log_buf_replay_tests.rs"]
mod replay_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Line `i` of the generated log: about 1 KB, distinct per `i`.
    fn gen_line(i: usize) -> String {
        format!("{{\"type\":\"assistant\",\"i\":{i},\"pad\":\"{}\"}}\n", "x".repeat(1000 + i % 7))
    }

    const FIFTY_MB: usize = 50 * 1024 * 1024;

    fn tmp_log() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("puppeteer-log-buf-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        (dir.join("r.log"), dir)
    }

    #[test]
    fn a_flush_takes_whole_lines_and_drops_only_what_was_written() {
        let mut b = LogBuf::new();
        b.push_str("one\ntwo\nthr");
        let (start, text) = b.unflushed(false);
        assert_eq!((start, text.as_str()), (0, "one\ntwo\n"));
        b.push_str("ee\n");
        b.flushed(start + text.len());
        assert_eq!((b.base, b.pending()), (8, "three\n"));
        // The final flush takes an unfinished line too.
        b.push_str("fo");
        assert_eq!(b.unflushed(true), (8, "three\nfo".to_owned()));
        // Offsets already dropped are not dropped twice.
        b.flushed(4);
        assert_eq!((b.base, b.pending()), (8, "three\nfo"));
    }

    #[test]
    fn over_the_cap_the_oldest_whole_lines_go_with_a_notice() {
        let mut b = LogBuf::with_cap(100);
        for i in 0..4 {
            b.push_str(&format!("line {i} {}\n", "y".repeat(20)));
        }
        // 4 × 28 = 112 > 100: down to ≤ 50 bytes of log, then the notice.
        assert_eq!(b.base, 84);
        assert_eq!(b.pending(), format!("line 3 {}\n{}", "y".repeat(20), dropped_notice(84)));
        // One line bigger than the cap: everything complete goes, nothing torn.
        let mut big = LogBuf::with_cap(100);
        big.push_str("a\n");
        big.push_str(&format!("{}\n", "z".repeat(200)));
        assert_eq!((big.base, big.pending()), (203, dropped_notice(203).as_str()));
        // An unfinished line in the kept half is kept, without a notice glued to it.
        let mut torn = LogBuf::with_cap(100);
        torn.push_str(&format!("{}\n", "a".repeat(60)));
        torn.push_str(&"b".repeat(60));
        assert_eq!((torn.base, torn.pending()), (61, "b".repeat(60).as_str()));
    }

    /// 50 MB through a run with a working file: the buffer never holds
    /// more than a batch, nothing is dropped, and the file is the whole log.
    #[tokio::test]
    async fn fifty_mb_with_flushes_stays_small_and_file_is_whole() {
        let (path, dir) = tmp_log();
        let cap = 1024 * 1024;
        let buf = Mutex::new(LogBuf::with_cap(cap));
        let mut file = LogFlusher::new(path.clone(), false);
        let (mut total, mut lines, mut high) = (0, 0, 0);
        while total < FIFTY_MB {
            for _ in 0..64 {
                let l = gen_line(lines);
                total += l.len();
                lines += 1;
                buf.lock().await.push_str(&l);
            }
            high = high.max(buf.lock().await.pending().len());
            flush(&buf, &mut file, false).await;
        }
        flush(&buf, &mut file, true).await;
        assert!(high <= 64 * 1100, "high-water mark {high}");
        let b = buf.lock().await;
        assert_eq!((b.base, b.pending()), (total, ""));
        drop(b);
        assert_eq!(std::fs::metadata(&path).unwrap().len() as usize, total);
        let mut reader = std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        for i in 0..lines {
            assert_eq!(format!("{}\n", reader.next().unwrap().unwrap()), gen_line(i));
        }
        assert!(reader.next().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same 50 MB with a file that never takes a write: the buffer stays under its
    /// cap, the oldest lines go, and the log says so.
    #[tokio::test]
    async fn a_failing_file_keeps_the_buffer_under_the_cap() {
        let cap = 64 * 1024;
        let buf = Mutex::new(LogBuf::with_cap(cap));
        let (mut total, mut lines) = (0, 0);
        while total < FIFTY_MB {
            for _ in 0..16 {
                let l = gen_line(lines);
                total += l.len();
                lines += 1;
                buf.lock().await.push_str(&l);
                assert!(buf.lock().await.pending().len() <= cap);
            }
            let chunk = flush_with(&buf, false, |_| false).await;
            assert!(chunk.text.len() <= cap);
        }
        let b = buf.lock().await;
        assert!(b.base + b.pending().len() >= total, "only dropped lines are gone");
        assert!(b.base > total - cap);
        assert!(b.pending().ends_with(&gen_line(lines - 1)));
        assert!(b.pending().contains("bytes of this session's log were dropped"));
    }

    /// No guard is held while the file is written.
    #[tokio::test]
    async fn the_lock_is_free_while_the_file_is_written() {
        let buf = Mutex::new(LogBuf::new());
        buf.lock().await.push_str("one\n");
        let chunk = flush_with(&buf, false, |text| {
            assert_eq!(text, "one\n");
            let mut b = buf.try_lock().expect("the buffer is free during the write");
            b.push_str("two\n");
            true
        })
        .await;
        assert_eq!((chunk.start, chunk.text.as_str()), (0, "one\n"));
        let b = buf.lock().await;
        assert_eq!((b.base, b.pending()), (4, "two\n"));
    }

    /// The drain writes the file only through `flush` (via
    /// `LiveRecords::flush`), never under the buffer's guard.
    #[test]
    fn the_drain_flushes_only_through_the_helper() {
        let drain = concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs"), include_str!("sidecar/drain_warm.rs"));
        assert!(!drain.contains("log_file.flush("));
        assert!(!drain.contains("log_buf::flush("));
        // The 4th is the tail's flush of the `no_result` line, after `settle`.
        assert_eq!(drain.matches("live.flush(&app, &run_id, &log_buf, &mut log_file, ").count(), 4);
    }
}
