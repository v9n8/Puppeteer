//! `replace_tail`: the log gets its record line, or is left byte for byte as
//! it was when any step fails.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::*;

/// A few JSON lines; the last one is shorter than the record line.
const LOG: &str = concat!(
    "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"S\"}\n",
    "{\"type\":\"user\",\"turn\":1,\"message\":\"the first prompt of the session\"}\n",
    "{\"type\":\"assistant\",\"uuid\":\"a1\",\"message\":\"the answer to the first prompt\"}\n",
    "{\"type\":\"user\",\"turn\":2,\"message\":\"the second prompt of the session\"}\n",
    "{\"type\":\"x\"}\n",
);

fn record() -> Value {
    json!({ "type": "_puppeteer_rewind", "turn": 2, "session_id": "S" })
}

fn line() -> Vec<u8> {
    format!("{}\n", record()).into_bytes()
}

/// Byte offset of the line holding `needle`.
fn offset_of(needle: &str) -> u64 {
    LOG.find(needle).map(|i| LOG[..i].rfind('\n').map_or(0, |n| n + 1)).unwrap() as u64
}

/// Offset of a line whose tail is longer than the record line.
fn long_tail() -> u64 {
    let o = offset_of("\"turn\":2");
    assert!(LOG.len() as u64 - o > line().len() as u64);
    o
}

/// Offset of a line whose tail is shorter than the record line.
fn short_tail() -> u64 {
    let o = offset_of("\"type\":\"x\"");
    assert!(((LOG.len() as u64 - o) as usize) < line().len());
    o
}

fn expected(offset: u64) -> Vec<u8> {
    let mut out = LOG.as_bytes()[..offset as usize].to_vec();
    out.extend_from_slice(&line());
    out
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-log-tail-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fail {
    Read,
    /// The first write puts this many bytes, then fails.
    WriteAfter(usize),
    /// The first truncate fails.
    Truncate,
    /// The first write puts this many bytes, then fails; the second fails at once.
    WriteThenRestore(usize),
    /// The first write puts this many bytes, another writer appends `LATE`,
    /// then the write fails.
    AppendDuring(usize),
}

/// What another writer appends while the record line is being written.
const LATE: &[u8] = b"{\"type\":\"late\"}\n";

/// An in-memory log that fails one chosen step.
struct Faulty {
    bytes: Vec<u8>,
    fail: Fail,
    writes: usize,
    truncates: usize,
}

impl Faulty {
    fn new(fail: Fail) -> Self {
        Faulty { bytes: LOG.as_bytes().to_vec(), fail, writes: 0, truncates: 0 }
    }
}

impl TailFile for Faulty {
    fn size(&mut self) -> io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }

    fn read_part(&mut self, at: u64, max: usize) -> io::Result<Vec<u8>> {
        if self.fail == Fail::Read {
            return Err(io::Error::other("read gone"));
        }
        let start = (at as usize).min(self.bytes.len());
        let end = (start + max).min(self.bytes.len());
        Ok(self.bytes[start..end].to_vec())
    }

    fn write_part(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.writes += 1;
        let (put, err) = match (self.fail, self.writes) {
            (Fail::WriteAfter(k) | Fail::WriteThenRestore(k) | Fail::AppendDuring(k), 1) => (k, Some("disk gone")),
            (Fail::WriteThenRestore(_), 2) => (0, Some("restore gone")),
            _ => (bytes.len(), None),
        };
        // Like a file: a write past the end zero-fills the gap.
        if put > 0 {
            let (at, end) = (at as usize, at as usize + put);
            if self.bytes.len() < end {
                self.bytes.resize(end, 0);
            }
            self.bytes[at..end].copy_from_slice(&bytes[..put]);
        }
        if matches!(self.fail, Fail::AppendDuring(_)) && self.writes == 1 {
            self.bytes.extend_from_slice(LATE);
        }
        err.map_or(Ok(()), |m| Err(io::Error::other(m)))
    }

    fn truncate(&mut self, len: u64) -> io::Result<()> {
        self.truncates += 1;
        if self.fail == Fail::Truncate && self.truncates == 1 {
            return Err(io::Error::other("truncate gone"));
        }
        self.bytes.resize(len as usize, 0);
        Ok(())
    }
}

#[test]
fn a_replaced_tail_ends_with_the_record_line() {
    let dir = temp_dir();
    let path = dir.join("r1.log");
    for offset in [long_tail(), short_tail(), LOG.len() as u64, 0] {
        std::fs::write(&path, LOG).unwrap();
        assert_eq!(replace_tail(&path, offset, &record()), Ok(()));
        assert_eq!(std::fs::read(&path).unwrap(), expected(offset), "offset {offset}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_write_that_fails_part_way_leaves_the_log_as_it_was() {
    let mut f = Faulty::new(Fail::WriteAfter(line().len() / 2));
    assert!(replace(&mut f, long_tail(), &line()).is_err());
    assert_eq!(f.bytes, LOG.as_bytes());
}

#[test]
fn a_write_that_fails_past_the_end_leaves_the_log_as_it_was() {
    let o = short_tail();
    let past_end = LOG.len() - o as usize + 2;
    assert!(past_end < line().len());
    let mut f = Faulty::new(Fail::WriteAfter(past_end));
    assert!(replace(&mut f, o, &line()).is_err());
    assert_eq!(f.bytes, LOG.as_bytes());
}

#[test]
fn a_cut_that_fails_leaves_the_log_as_it_was() {
    for offset in [long_tail(), short_tail(), LOG.len() as u64] {
        let mut f = Faulty::new(Fail::Truncate);
        assert!(replace(&mut f, offset, &line()).is_err());
        assert_eq!(f.bytes, LOG.as_bytes(), "offset {offset}");
    }
}

#[test]
fn a_failed_write_keeps_what_another_writer_appended_meanwhile() {
    let mut f = Faulty::new(Fail::AppendDuring(line().len() / 2));
    assert!(replace(&mut f, long_tail(), &line()).is_err());
    assert_eq!(f.bytes, [LOG.as_bytes(), LATE].concat());
}

#[test]
fn a_restore_write_that_fails_still_puts_the_size_back() {
    let o = short_tail();
    let past_end = LOG.len() - o as usize + 2;
    let mut f = Faulty::new(Fail::WriteThenRestore(past_end));
    let e = replace(&mut f, o, &line()).err().map(|e| e.to_string());
    assert_eq!(e.as_deref(), Some("disk gone"));
    assert_eq!((f.bytes.len(), f.truncates), (LOG.len(), 1));
}

#[test]
fn a_read_that_fails_writes_nothing() {
    let mut f = Faulty::new(Fail::Read);
    assert!(replace(&mut f, long_tail(), &line()).is_err());
    assert_eq!((f.writes, f.truncates), (0, 0));
    assert_eq!(f.bytes, LOG.as_bytes());
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_restore_that_fails_is_warned_and_the_write_error_returned() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    // A second dispatcher keeps tracing-core from caching a callsite first hit on another thread as off.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    let mut f = Faulty::new(Fail::WriteThenRestore(line().len() / 2));
    let e = replace(&mut f, long_tail(), &line()).err().map(|e| e.to_string());
    assert_eq!(e.as_deref(), Some("disk gone"));
    let out = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let warns: Vec<&str> = out.lines().filter(|l| l.contains("run_log_restore_failed")).collect();
    assert_eq!(warns.len(), 1, "{out}");
    assert!(warns[0].contains("restore gone"), "{out}");
    assert!(!out.contains("_puppeteer_rewind") && !out.contains("session_id"), "no record text: {out}");
}

#[test]
fn a_log_that_cannot_be_opened_is_neither_created_nor_changed() {
    let dir = temp_dir();
    let missing = dir.join("missing.log");
    assert!(replace_tail(&missing, 0, &record()).is_err());
    assert!(!missing.exists());

    assert!(replace_tail(&dir, 0, &record()).is_err());
    assert!(dir.is_dir());

    let missing_dir = dir.join("gone");
    assert!(replace_tail(&missing_dir.join("r1.log"), 0, &record()).is_err());
    assert!(!missing_dir.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
