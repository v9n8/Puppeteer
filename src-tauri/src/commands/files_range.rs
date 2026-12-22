//! Large text files in the viewer: a text file past the 2 MiB preview cap (up
//! to 1 GiB) is indexed once — the byte offset where each line starts — and
//! the viewer then reads only the lines it shows, searches in the backend, and
//! re-indexes (or appends to the index) when the file changes under Tail.
//!
//! Same path confinement as `read_project_file` (`resolve_readable`). Every
//! call opens the file, reads, and drops the handle: nothing stays open between
//! Tail ticks, so a writer on Windows can still rename or delete its log.
//! Change detection uses size + mtime + a few bytes before the old end — no
//! inode (Windows has none). Local only: not in the remote allow list.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};
use serde::Serialize;
use tauri::State;

use super::encoding::{bom_len_for, choosable, detect, is_binary, BINARY};
use super::resolve_readable;
use super::worktrees::WorkTrees;

/// Larger files show the "too large" screen.
pub(crate) const LARGE_MAX_BYTES: u64 = 1 << 30;
/// A longer line is cut (shown with "…").
const MAX_LINE_BYTES: u64 = 1 << 20;
/// File bytes one read / search batch may take.
const MAX_READ_BYTES: u64 = 8 << 20;
const MAX_LINES_PER_READ: usize = 10_000;
pub(crate) const MAX_MATCHES: usize = 1_000;
/// Cache bound: files, and line offsets over all of them (8 B each → 256 MiB).
const CACHE_FILES: usize = 8;
const CACHE_OFFSETS: usize = 32 << 20;
/// Even, so a UTF-16 unit never straddles two chunks.
const SCAN_CHUNK: usize = 1 << 20;
/// Bytes kept before the indexed end: a grown file whose bytes there changed was replaced.
const TAIL_SAMPLE: usize = 64;
/// Bytes detection looks at — the same sample `read_project_file` detects on.
const HEAD_BYTES: u64 = 2 << 20;
const TOO_LARGE: &str = "File is larger than 1 GiB";
const CHANGED: &str = "File changed while reading; retrying";

/// What a newline is made of in the file's encoding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Unit {
    /// Any ASCII-compatible encoding (UTF-8, Shift_JIS, windows-1252, …): byte `0A`.
    Byte,
    /// `0A 00`, at even offsets only.
    Utf16Le,
    /// `00 0A`, at even offsets only.
    Utf16Be,
}

impl Unit {
    fn of(enc: &'static Encoding) -> Unit {
        if enc == UTF_16LE {
            Unit::Utf16Le
        } else if enc == UTF_16BE {
            Unit::Utf16Be
        } else {
            Unit::Byte
        }
    }

    fn width(self) -> usize {
        if self == Unit::Byte { 1 } else { 2 }
    }

    /// `unit` (one code unit's bytes) is the ASCII char `c`.
    fn is(self, unit: &[u8], c: u8) -> bool {
        match self {
            Unit::Byte => unit[0] == c,
            Unit::Utf16Le => unit[0] == c && unit[1] == 0,
            Unit::Utf16Be => unit[0] == 0 && unit[1] == c,
        }
    }
}

// ── Pure helpers (no IO, no cfg: tested on every OS) ─────────────────────────

/// Offsets right after each newline unit in `chunk`, which starts at file
/// offset `base` (aligned to the unit). A trailing odd byte of UTF-16 is not a unit.
fn newline_ends(chunk: &[u8], base: u64, unit: Unit) -> impl Iterator<Item = u64> + '_ {
    let w = unit.width();
    chunk
        .chunks_exact(w)
        .enumerate()
        .filter(move |(_, u)| unit.is(u, b'\n'))
        .map(move |(i, _)| base + ((i + 1) * w) as u64)
}

/// A line's bytes without its newline unit and a CR unit right before it
/// (CRLF). A CR without LF stays: a CR-only file is one long line.
fn line_body(bytes: &[u8], unit: Unit) -> &[u8] {
    let w = unit.width();
    let ends = |b: &[u8], c: u8| b.len() >= w && unit.is(&b[b.len() - w..], c);
    if !ends(bytes, b'\n') {
        return bytes;
    }
    let body = &bytes[..bytes.len() - w];
    if ends(body, b'\r') { &body[..body.len() - w] } else { body }
}

/// Cut a line to MAX_LINE_BYTES: an even length for UTF-16 (not between the
/// two halves of a surrogate pair), a char boundary for UTF-8. (slice, cut)
fn cut_line(bytes: &[u8], unit: Unit, utf8: bool) -> (&[u8], bool) {
    if bytes.len() as u64 <= MAX_LINE_BYTES {
        return (bytes, false);
    }
    let mut n = MAX_LINE_BYTES as usize;
    match unit {
        Unit::Byte if utf8 => {
            while n > 0 && bytes[n] & 0xC0 == 0x80 {
                n -= 1;
            }
        }
        Unit::Byte => {}
        Unit::Utf16Le | Unit::Utf16Be => {
            n &= !1;
            let last = if unit == Unit::Utf16Le { bytes[n - 1] } else { bytes[n - 2] };
            if (0xD8..=0xDB).contains(&last) {
                n -= 2;
            }
        }
    }
    (&bytes[..n], true)
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Same,
    /// Only appended to: scan the new bytes.
    Grown,
    /// Cut shorter, rewritten, or replaced: index again from the start.
    Rebuild,
}

/// `old` / `new` = (size, mtime). `sample_same`: the bytes before the old end
/// are unchanged (only asked when the file grew).
fn change_of(old: (u64, SystemTime), new: (u64, SystemTime), sample_same: bool) -> Change {
    if new == old {
        Change::Same
    } else if new.0 > old.0 && sample_same {
        Change::Grown
    } else {
        Change::Rebuild
    }
}

/// Cache key: the canonical path (`\\?\C:\…` on Windows), lower-cased where
/// paths are case-insensitive, so two spellings of one file share an index.
fn cache_key(canonical: &Path, case_insensitive: bool) -> String {
    let s = canonical.to_string_lossy();
    if case_insensitive { s.to_lowercase() } else { s.into_owned() }
}

/// Windows ERROR_SHARING_VIOLATION (32) / ERROR_LOCK_VIOLATION (33): another
/// program opened the file exclusively. Tail shows it and retries.
fn read_error(e: &std::io::Error, windows: bool) -> String {
    match e.raw_os_error() {
        Some(32 | 33) if windows => "File is in use by another program".to_string(),
        _ => e.to_string(),
    }
}

/// Lower-case char by char (one char out per char in), so a column in the
/// folded text is the same column in the original.
fn fold(s: &str) -> String {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// 0-based char columns of `needle` in `line` (non-overlapping).
fn columns(line: &str, needle: &str, case_sensitive: bool) -> Vec<usize> {
    let (hay, pat) = if case_sensitive { (line.to_string(), needle.to_string()) } else { (fold(line), fold(needle)) };
    let mut out = Vec::new();
    if pat.is_empty() {
        return out;
    }
    let pat_chars = pat.chars().count();
    let (mut col, mut at) = (0, 0);
    while let Some(i) = hay[at..].find(&pat) {
        col += hay[at..at + i].chars().count();
        out.push(col);
        col += pat_chars;
        at += i + pat.len();
    }
    out
}

/// LRU (front = newest): keep ≤ CACHE_FILES entries and ≤ CACHE_OFFSETS
/// offsets in total; the newest stays even when it alone is over.
fn evict<T>(cache: &mut VecDeque<T>, offsets: impl Fn(&T) -> usize) {
    while cache.len() > 1 && (cache.len() > CACHE_FILES || cache.iter().map(&offsets).sum::<usize>() > CACHE_OFFSETS) {
        cache.pop_back();
    }
}

// ── Index ────────────────────────────────────────────────────────────────────

/// One file's line index. No `File` inside: every call opens and drops its own.
#[derive(Clone)]
struct Index {
    key: String,
    /// The picker's choice the index was built for (`None` = detected).
    forced: Option<&'static Encoding>,
    encoding: &'static Encoding,
    detected: &'static Encoding,
    bom_len: u64,
    size: u64,
    mtime: SystemTime,
    /// `starts[0]` = after the BOM, then the offset after every newline. The
    /// last one equals `size` when the file ends with a newline.
    starts: Vec<u64>,
    /// ≤ TAIL_SAMPLE bytes right before `size`.
    sample: Vec<u8>,
    /// New on every full build, kept on append: the viewer drops its lines when it changes.
    built: u64,
}

impl Index {
    /// Lines = newlines, + 1 when the file does not end with one (an empty file is one empty line).
    fn line_count(&self) -> usize {
        let n = self.starts.len();
        if n > 1 && self.starts[n - 1] == self.size { n - 1 } else { n }
    }

    fn line_end(&self, i: usize) -> u64 {
        self.starts.get(i + 1).copied().unwrap_or(self.size)
    }
}

static BUILDS: AtomicU64 = AtomicU64::new(1);

#[derive(Default, Clone)]
pub struct LargeTextCache {
    entries: Arc<Mutex<VecDeque<Arc<Index>>>>,
    /// One lock per file (cache key): a call that overlaps another's build or
    /// append waits for it and reuses its index instead of building again.
    files: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

fn read_at(file: &mut File, from: u64, len: u64, buf: &mut Vec<u8>) -> Result<(), String> {
    buf.clear();
    file.seek(SeekFrom::Start(from)).map_err(|e| read_error(&e, cfg!(windows)))?;
    file.take(len).read_to_end(buf).map_err(|e| read_error(&e, cfg!(windows)))?;
    // Shorter than the size seen at the start: cut while reading.
    if (buf.len() as u64) < len { Err(CHANGED.to_string()) } else { Ok(()) }
}

/// Append the newline ends in [from, idx.size) — `from` aligned to the unit.
fn scan(file: &mut File, idx: &mut Index, from: u64) -> Result<(), String> {
    let unit = Unit::of(idx.encoding);
    let mut buf = Vec::with_capacity(SCAN_CHUNK);
    let mut at = from;
    while at < idx.size {
        let len = (idx.size - at).min(SCAN_CHUNK as u64);
        read_at(file, at, len, &mut buf)?;
        idx.starts.extend(newline_ends(&buf, at, unit));
        at += len;
    }
    let keep = idx.size.min(TAIL_SAMPLE as u64);
    read_at(file, idx.size - keep, keep, &mut idx.sample)
}

fn build(file: &mut File, key: String, forced: Option<&'static Encoding>, size: u64, mtime: SystemTime) -> Result<Index, String> {
    let mut head = Vec::new();
    read_at(file, 0, size.min(HEAD_BYTES), &mut head)?;
    let det = detect(&head, size <= HEAD_BYTES);
    let encoding = forced.unwrap_or(det.encoding);
    if Unit::of(encoding) == Unit::Byte && is_binary(&head) {
        return Err(BINARY.to_string());
    }
    let bom_len = forced.map_or(det.bom_len, |e| bom_len_for(e, &head)) as u64;
    let mut idx = Index {
        key, forced, encoding, detected: det.encoding, bom_len, size, mtime, starts: vec![bom_len], sample: Vec::new(),
        built: BUILDS.fetch_add(1, Ordering::Relaxed),
    };
    scan(file, &mut idx, bom_len)?;
    Ok(idx)
}

/// The grown file still holds the indexed bytes: scan only what was added,
/// from the last whole unit (a UTF-16 file may have ended mid-unit).
fn append(file: &mut File, mut idx: Index, size: u64, mtime: SystemTime) -> Result<Index, String> {
    let w = Unit::of(idx.encoding).width() as u64;
    let from = idx.bom_len + (idx.size - idx.bom_len) / w * w;
    idx.size = size;
    idx.mtime = mtime;
    scan(file, &mut idx, from)?;
    Ok(idx)
}

fn sample_same(file: &mut File, idx: &Index) -> Result<bool, String> {
    let mut buf = Vec::new();
    let len = idx.sample.len() as u64;
    read_at(file, idx.size - len, len, &mut buf)?;
    Ok(buf == idx.sample)
}

fn lock(cache: &LargeTextCache) -> std::sync::MutexGuard<'_, VecDeque<Arc<Index>>> {
    cache.entries.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Resolve, then the up-to-date index of the file and the handle it was read
/// through (the caller reads lines with it, then drops it).
fn index(cache: &LargeTextCache, project_path: &str, file_path: &str, label: Option<&str>) -> Result<(Arc<Index>, File), String> {
    let root = Path::new(project_path)
        .canonicalize()
        .map_err(|e| format!("invalid project path: {e}"))?;
    let path = resolve_readable(&root, file_path, &WorkTrees::new(&root))?;
    if path.is_dir() {
        return Err(format!("{file_path} is a directory, not a file"));
    }
    let forced = choosable(label)?;
    let key = cache_key(&path, cfg!(windows));
    let file_lock = {
        let mut files = cache.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.entry(key.clone()).or_default().clone()
    };
    let res = {
        let _one_at_a_time = file_lock.lock().unwrap_or_else(PoisonError::into_inner);
        // Opened and stat'ed under the lock: a waiter sees the size the previous call indexed.
        refresh(cache, &path, key.clone(), forced)
    };
    // Our handle is dropped under the map lock, so no other call can clone or drop
    // one meanwhile: a count of 1 (the map's own) means no call still uses it.
    let mut files = cache.files.lock().unwrap_or_else(PoisonError::into_inner);
    drop(file_lock);
    if files.get(&key).is_some_and(|l| Arc::strong_count(l) == 1) {
        files.remove(&key);
    }
    res
}

/// The up-to-date index of `path` (caller holds its file lock) and the open handle.
fn refresh(cache: &LargeTextCache, path: &Path, key: String, forced: Option<&'static Encoding>) -> Result<(Arc<Index>, File), String> {
    let mut file = File::open(path).map_err(|e| read_error(&e, cfg!(windows)))?;
    let meta = file.metadata().map_err(|e| read_error(&e, cfg!(windows)))?;
    let (size, mtime) = (meta.len(), meta.modified().map_err(|e| e.to_string())?);
    if size > LARGE_MAX_BYTES {
        return Err(TOO_LARGE.to_string());
    }
    let hit = {
        let mut c = lock(cache);
        let at = c.iter().position(|i| i.key == key && i.forced == forced);
        at.and_then(|at| c.remove(at))
    };
    let next = match hit {
        None => Arc::new(build(&mut file, key, forced, size, mtime)?),
        Some(old) => {
            let same = size > old.size && sample_same(&mut file, &old)?;
            match change_of((old.size, old.mtime), (size, mtime), same) {
                Change::Same => old,
                // Taken out of the cache above, so the offsets are moved, not copied,
                // unless another call is still reading with this index.
                Change::Grown => Arc::new(append(&mut file, Arc::unwrap_or_clone(old), size, mtime)?),
                Change::Rebuild => Arc::new(build(&mut file, key, forced, size, mtime)?),
            }
        }
    };
    let mut c = lock(cache);
    c.retain(|i| !(i.key == next.key && i.forced == forced));
    c.push_front(next.clone());
    evict(&mut c, |i| i.starts.len());
    Ok((next, file))
}

// ── Reading lines ────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct LineText {
    pub text: String,
    /// Longer than MAX_LINE_BYTES: `text` is its start.
    pub cut: bool,
}

/// Lines [from, to) — fewer when they would take more than MAX_READ_BYTES of
/// the file, but at least one when `from < to`.
fn read_lines(file: &mut File, idx: &Index, from: usize, to: usize) -> Result<Vec<LineText>, String> {
    let unit = Unit::of(idx.encoding);
    let w = unit.width() as u64;
    // A line longer than this is read only up to its cut (+ one unit, to tell it was cut).
    let whole_max = MAX_LINE_BYTES + 2 * w;
    let cost = |i: usize| {
        let span = idx.line_end(i) - idx.starts[i];
        if span > whole_max { MAX_LINE_BYTES + w } else { span }
    };
    let (mut end, mut total) = (from, 0);
    while end < to && (end == from || total + cost(end) <= MAX_READ_BYTES) {
        total += cost(end);
        end += 1;
    }
    let utf8 = idx.encoding == UTF_8;
    let text = |raw: &[u8], whole: bool| {
        let body = if whole { line_body(raw, unit) } else { raw };
        let (bytes, cut) = cut_line(body, unit, utf8);
        LineText { text: idx.encoding.decode_without_bom_handling(bytes).0.into_owned(), cut }
    };
    let mut buf = Vec::new();
    let mut out = Vec::with_capacity(end - from);
    if from == end {
        return Ok(out);
    }
    let (lo, hi) = (idx.starts[from], idx.line_end(end - 1));
    if hi - lo <= MAX_READ_BYTES {
        // One read for the whole range: the usual case.
        read_at(file, lo, hi - lo, &mut buf)?;
        for i in from..end {
            let (a, b) = ((idx.starts[i] - lo) as usize, (idx.line_end(i) - lo) as usize);
            out.push(text(&buf[a..b], true));
        }
    } else {
        for i in from..end {
            let span = idx.line_end(i) - idx.starts[i];
            read_at(file, idx.starts[i], cost(i), &mut buf)?;
            out.push(text(&buf, span <= whole_max));
        }
    }
    Ok(out)
}

#[derive(Debug, Serialize)]
pub struct IndexInfo {
    pub line_count: usize,
    pub size: u64,
    pub mtime_ms: u64,
    /// WHATWG name of the encoding the lines are decoded with.
    pub encoding: &'static str,
    /// What detection picked (the picker's "Auto").
    pub detected: &'static str,
    pub bom: bool,
    /// Index id: a new one means the file was indexed from the start again (replaced, cut).
    pub built: u64,
}

#[derive(Debug, Serialize)]
pub struct LineRange {
    pub lines: Vec<LineText>,
    pub line_count: usize,
    pub size: u64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Match {
    /// 0-based line.
    pub line: usize,
    /// 0-based column in chars (Unicode scalar values) of the shown line.
    pub column: usize,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub matches: Vec<Match>,
    /// More than MAX_MATCHES: only the first ones are in `matches`.
    pub capped: bool,
}

fn info_of(cache: &LargeTextCache, project_path: &str, file_path: &str, label: Option<&str>) -> Result<IndexInfo, String> {
    let (idx, _file) = index(cache, project_path, file_path, label)?;
    let mtime_ms = idx.mtime.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    Ok(IndexInfo {
        line_count: idx.line_count(),
        size: idx.size,
        mtime_ms,
        encoding: idx.encoding.name(),
        detected: idx.detected.name(),
        bom: idx.bom_len > 0,
        built: idx.built,
    })
}

fn range_of(cache: &LargeTextCache, project_path: &str, file_path: &str, label: Option<&str>, from: usize, count: usize) -> Result<LineRange, String> {
    let (idx, mut file) = index(cache, project_path, file_path, label)?;
    let line_count = idx.line_count();
    let to = from.saturating_add(count.min(MAX_LINES_PER_READ)).min(line_count);
    let lines = if from < to { read_lines(&mut file, &idx, from, to)? } else { Vec::new() };
    Ok(LineRange { lines, line_count, size: idx.size })
}

/// Plain substring search over the lines as shown (CR dropped, long lines cut).
fn search_in(cache: &LargeTextCache, project_path: &str, file_path: &str, label: Option<&str>, needle: &str, case_sensitive: bool) -> Result<SearchResult, String> {
    let mut matches = Vec::new();
    if needle.is_empty() {
        return Ok(SearchResult { matches, capped: false });
    }
    let (idx, mut file) = index(cache, project_path, file_path, label)?;
    let count = idx.line_count();
    let mut line = 0;
    while line < count {
        let batch = read_lines(&mut file, &idx, line, count)?;
        for (i, l) in batch.iter().enumerate() {
            for column in columns(&l.text, needle, case_sensitive) {
                if matches.len() == MAX_MATCHES {
                    return Ok(SearchResult { matches, capped: true });
                }
                matches.push(Match { line: line + i, column });
            }
        }
        line += batch.len();
    }
    Ok(SearchResult { matches, capped: false })
}

/// Index a large text file (or bring its index up to date) and describe it.
/// `encoding`: the picker's choice (WHATWG label); `None` detects it.
#[tauri::command]
pub async fn file_index_lines(
    project_path: String,
    file_path: String,
    encoding: Option<String>,
    cache: State<'_, LargeTextCache>,
) -> Result<IndexInfo, String> {
    let cache = cache.inner().clone();
    tokio::task::spawn_blocking(move || info_of(&cache, &project_path, &file_path, encoding.as_deref()))
        .await
        .map_err(|e| format!("join error: {e}"))?
}

/// Lines [from, from + count) of a large text file; may return fewer (read
/// budget), the caller asks again for the rest.
#[tauri::command]
pub async fn file_read_lines(
    project_path: String,
    file_path: String,
    encoding: Option<String>,
    from: usize,
    count: usize,
    cache: State<'_, LargeTextCache>,
) -> Result<LineRange, String> {
    let cache = cache.inner().clone();
    tokio::task::spawn_blocking(move || range_of(&cache, &project_path, &file_path, encoding.as_deref(), from, count))
        .await
        .map_err(|e| format!("join error: {e}"))?
}

/// Find `needle` (plain text, no regex) in a large text file: at most
/// MAX_MATCHES `{line, column}`, `capped` when there were more.
#[tauri::command]
pub async fn file_search(
    project_path: String,
    file_path: String,
    encoding: Option<String>,
    needle: String,
    case_sensitive: bool,
    cache: State<'_, LargeTextCache>,
) -> Result<SearchResult, String> {
    let cache = cache.inner().clone();
    tokio::task::spawn_blocking(move || {
        search_in(&cache, &project_path, &file_path, encoding.as_deref(), &needle, case_sensitive)
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

#[cfg(test)]
#[path = "files_range_tests.rs"]
mod tests;
