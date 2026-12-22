use super::*;
use std::path::PathBuf;
use std::time::Duration;

/// A fresh project dir under the system temp dir (an allowed root on every OS).
struct Project(PathBuf);

impl Project {
    fn new() -> Project {
        let dir = std::env::temp_dir().join(format!("puppeteer-range-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Project(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).unwrap();
    }

    fn root(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn info(&self, cache: &LargeTextCache, name: &str, enc: Option<&str>) -> Result<IndexInfo, String> {
        info_of(cache, self.root(), name, enc)
    }

    fn lines(&self, cache: &LargeTextCache, name: &str, enc: Option<&str>, from: usize, count: usize) -> Vec<LineText> {
        range_of(cache, self.root(), name, enc, from, count).unwrap().lines
    }

    fn texts(&self, cache: &LargeTextCache, name: &str, enc: Option<&str>) -> Vec<String> {
        self.lines(cache, name, enc, 0, MAX_LINES_PER_READ).into_iter().map(|l| l.text).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn utf16(text: &str, le: bool, bom: bool) -> Vec<u8> {
    let head: &[u8] = match (bom, le) {
        (false, _) => &[],
        (true, true) => &[0xFF, 0xFE],
        (true, false) => &[0xFE, 0xFF],
    };
    let units = text.encode_utf16().flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() });
    head.iter().copied().chain(units).collect()
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

#[test]
fn line_count_is_the_newline_count_plus_an_unterminated_last_line() {
    let p = Project::new();
    let cache = LargeTextCache::default();
    for (bytes, count) in [("", 1), ("a", 1), ("a\n", 1), ("a\nb", 2), ("a\nb\n", 2), ("\n\n", 2)] {
        p.write("f.txt", bytes.as_bytes());
        let cache_free = LargeTextCache::default();
        assert_eq!(p.info(&cache_free, "f.txt", None).unwrap().line_count, count, "{bytes:?}");
    }
    p.write("g.txt", b"one\ntwo\n");
    assert_eq!(p.texts(&cache, "g.txt", None), ["one", "two"]);
}

#[test]
fn crlf_lines_have_no_cr() {
    // > 1 scan chunk, so chunk joins are crossed (a 50 MB file is too slow for a debug test).
    let mut text = String::new();
    while text.len() < 3 * SCAN_CHUNK {
        text.push_str("2026-12-22 12:00:00 INFO some log line here\r\n");
    }
    text.push_str("日本 ERROR at the end\r\n");
    let p = Project::new();
    p.write("app.log", text.as_bytes());
    let cache = LargeTextCache::default();
    let info = p.info(&cache, "app.log", None).unwrap();
    assert_eq!(info.line_count, text.matches('\n').count());
    let mut all = Vec::new();
    while all.len() < info.line_count {
        all.extend(p.lines(&cache, "app.log", None, all.len(), MAX_LINES_PER_READ));
    }
    assert!(all.iter().all(|l| !l.text.contains('\r') && !l.cut));
    let found = search_in(&cache, p.root(), "app.log", None, "ERROR", true).unwrap();
    assert_eq!(found.matches, [Match { line: info.line_count - 1, column: 3 }]);
}

#[test]
fn lone_cr_is_one_line() {
    assert_eq!(line_body(b"a\rb\r", Unit::Byte), b"a\rb\r");
    assert_eq!(line_body(b"a\r\n", Unit::Byte), b"a");
    assert_eq!(line_body(b"a\n", Unit::Byte), b"a");
    let p = Project::new();
    p.write("mac.txt", b"a\rb\rc\r");
    let cache = LargeTextCache::default();
    assert_eq!(p.info(&cache, "mac.txt", None).unwrap().line_count, 1);
}

#[test]
fn utf16le_bom_crlf_lines() {
    // U+010A is LE `0A 01` and U+0D0A is LE `0A 0D`: a byte scan would split there.
    let text = "first \u{10A} line\r\nsecond \u{D0A}\r\n日本語\r\n";
    let bytes = utf16(text, true, true);
    let p = Project::new();
    p.write("u.txt", &bytes);
    let cache = LargeTextCache::default();
    let info = p.info(&cache, "u.txt", None).unwrap();
    assert_eq!((info.encoding, info.bom, info.line_count), ("UTF-16LE", true, 3));
    assert_eq!(p.texts(&cache, "u.txt", None), ["first \u{10A} line", "second \u{D0A}", "日本語"]);
    let (idx, _) = index(&cache, p.root(), "u.txt", None).unwrap();
    assert!(idx.starts.iter().all(|s| s % 2 == 0), "{:?}", idx.starts);
}

#[test]
fn utf16be_lines() {
    // U+0A41 is BE `0A 41`.
    let text = "a\u{A41}b\nsecond\n";
    let p = Project::new();
    p.write("be.txt", &utf16(text, false, true));
    let cache = LargeTextCache::default();
    assert_eq!(p.info(&cache, "be.txt", None).unwrap().encoding, "UTF-16BE");
    assert_eq!(p.texts(&cache, "be.txt", None), ["a\u{A41}b", "second"]);
}

#[test]
fn a_chosen_utf16_without_bom_and_a_chosen_shift_jis_decode() {
    let p = Project::new();
    p.write("nobom.txt", &utf16("x\ny\n", true, false));
    let cache = LargeTextCache::default();
    assert_eq!(p.texts(&cache, "nobom.txt", Some("UTF-16LE")), ["x", "y"]);
    let csv = "名前,住所,電話番号\n山田太郎,東京都千代田区丸の内一丁目,03-1234-5678\n佐藤花子,大阪府大阪市北区梅田二丁目,06-9876-5432\n";
    let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode(csv);
    p.write("s.csv", &sjis);
    let info = p.info(&cache, "s.csv", Some("utf-8")).unwrap();
    assert_eq!((info.encoding, info.detected), ("UTF-8", "Shift_JIS"));
    assert!(p.texts(&cache, "s.csv", Some("utf-8"))[0].contains('\u{FFFD}'));
    assert_eq!(p.texts(&cache, "s.csv", Some("Shift_JIS")), csv.lines().collect::<Vec<_>>());
    assert!(p.info(&cache, "s.csv", Some("utf-7")).unwrap_err().contains("Unsupported encoding"));
}

#[test]
fn newline_on_a_chunk_boundary() {
    let unit = Unit::Utf16Le;
    let mut chunk = vec![b'a'; SCAN_CHUNK];
    chunk[SCAN_CHUNK - 2] = b'\n';
    chunk[SCAN_CHUNK - 1] = 0;
    assert_eq!(newline_ends(&chunk, 2, unit).collect::<Vec<_>>(), [2 + SCAN_CHUNK as u64]);
    // Through the file: BOM + units so a newline unit sits right at the end of the first chunk.
    // Unit k sits at file offset 2 + 2k; the first chunk is [2, 2 + SCAN_CHUNK).
    let mut text = "a".repeat((SCAN_CHUNK - 2) / 2);
    text.push('\n');
    text.push_str("next\n");
    let p = Project::new();
    p.write("b.txt", &utf16(&text, true, true));
    let cache = LargeTextCache::default();
    let info = p.info(&cache, "b.txt", None).unwrap();
    assert_eq!(info.line_count, 2);
    assert_eq!(p.lines(&cache, "b.txt", None, 1, 1)[0].text, "next");
}

#[test]
fn a_line_past_1_mib_is_cut() {
    let line = vec![b'x'; (MAX_LINE_BYTES as usize) * 5];
    let (cut, was_cut) = cut_line(&line, Unit::Byte, true);
    assert!(was_cut && cut.len() as u64 <= MAX_LINE_BYTES);
    let p = Project::new();
    p.write("long.txt", &[&line[..], b"\nshort\n"].concat());
    let cache = LargeTextCache::default();
    let lines = p.lines(&cache, "long.txt", None, 0, 2);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].cut && lines[0].text.len() as u64 <= MAX_LINE_BYTES);
    assert_eq!(lines[1], LineText { text: "short".into(), cut: false });
}

#[test]
fn utf8_cut_lands_on_a_char_boundary() {
    let line = "日".repeat(MAX_LINE_BYTES as usize); // 3 B each
    let (cut, was_cut) = cut_line(line.as_bytes(), Unit::Byte, true);
    assert!(was_cut);
    assert!(std::str::from_utf8(cut).is_ok());
    assert!(MAX_LINE_BYTES as usize - cut.len() < 3);
}

#[test]
fn utf16_cut_stays_even() {
    let mut line = vec![b'a'; MAX_LINE_BYTES as usize + 11];
    line[0] = 0;
    for unit in [Unit::Utf16Le, Unit::Utf16Be] {
        let (cut, was_cut) = cut_line(&line, unit, false);
        assert!(was_cut && cut.len() % 2 == 0 && cut.len() as u64 <= MAX_LINE_BYTES, "{unit:?}");
    }
    // A surrogate pair across the cut is dropped whole.
    let pair = "\u{1F600}".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let mut text = vec![b'a'; MAX_LINE_BYTES as usize - 2];
    text.extend(&pair);
    text.extend([b'a'; 8]);
    let (cut, _) = cut_line(&text, Unit::Utf16Le, false);
    assert_eq!(cut.len() as u64, MAX_LINE_BYTES - 2);
}

#[test]
fn one_read_stays_under_8_mib() {
    let line = [vec![b'y'; MAX_LINE_BYTES as usize - 1], vec![b'\n']].concat();
    let p = Project::new();
    p.write("ten.txt", &line.repeat(10));
    let cache = LargeTextCache::default();
    let got = p.lines(&cache, "ten.txt", None, 0, 10);
    assert!((1..=8).contains(&got.len()), "{} lines in one read", got.len());
    // The rest comes on the next call.
    assert_eq!(p.lines(&cache, "ten.txt", None, got.len(), 10).len(), 10 - got.len());
}

#[test]
fn index_refuses_past_1_gib() {
    let p = Project::new();
    let f = File::create(p.0.join("huge.log")).unwrap();
    f.set_len(LARGE_MAX_BYTES + 1).unwrap();
    drop(f);
    let cache = LargeTextCache::default();
    assert_eq!(p.info(&cache, "huge.log", None).unwrap_err(), TOO_LARGE);
}

#[test]
fn same_size_new_mtime_rebuilds() {
    let t0 = UNIX_EPOCH + Duration::from_secs(100);
    let t1 = t0 + Duration::from_secs(1);
    assert_eq!(change_of((10, t0), (10, t0), false), Change::Same);
    assert_eq!(change_of((10, t0), (10, t1), true), Change::Rebuild);
    assert_eq!(change_of((10, t0), (5, t1), true), Change::Rebuild);
    assert_eq!(change_of((10, t0), (20, t1), true), Change::Grown);
    assert_eq!(change_of((10, t0), (20, t1), false), Change::Rebuild);
}

#[test]
fn a_grown_file_appends_and_its_last_line_may_grow() {
    let p = Project::new();
    p.write("app.log", b"one\ntw");
    let cache = LargeTextCache::default();
    assert_eq!(p.texts(&cache, "app.log", None), ["one", "tw"]);
    let before = p.info(&cache, "app.log", None).unwrap().built;
    let mut f = std::fs::OpenOptions::new().append(true).open(p.0.join("app.log")).unwrap();
    std::io::Write::write_all(&mut f, b"o\r\nthree\n").unwrap();
    drop(f);
    assert_eq!(p.texts(&cache, "app.log", None), ["one", "two", "three"]);
    let after = p.info(&cache, "app.log", None).unwrap();
    assert_eq!((after.line_count, after.built), (3, before));
}

#[test]
fn a_replaced_larger_file_is_reindexed() {
    let p = Project::new();
    p.write("app.log", b"aaa\nbbb\n");
    let cache = LargeTextCache::default();
    assert_eq!(p.texts(&cache, "app.log", None), ["aaa", "bbb"]);
    let before = p.info(&cache, "app.log", None).unwrap().built;
    p.write("app.log", b"X\nYYYYYY\nZZZ\nW\n");
    assert_eq!(p.texts(&cache, "app.log", None), ["X", "YYYYYY", "ZZZ", "W"]);
    assert_ne!(p.info(&cache, "app.log", None).unwrap().built, before);
}

#[test]
fn a_truncated_file_has_no_ghost_lines() {
    let p = Project::new();
    p.write("app.log", b"1\n2\n3\n4\n");
    let cache = LargeTextCache::default();
    assert_eq!(p.info(&cache, "app.log", None).unwrap().line_count, 4);
    p.write("app.log", b"9\n");
    assert_eq!(p.texts(&cache, "app.log", None), ["9"]);
    assert!(p.lines(&cache, "app.log", None, 3, 5).is_empty());
}

#[test]
fn rotation_reindexes_the_new_file() {
    let p = Project::new();
    p.write("app.log", b"old 1\nold 2\nold 3\n");
    let cache = LargeTextCache::default();
    assert_eq!(p.info(&cache, "app.log", None).unwrap().line_count, 3);
    // No handle is kept between calls, so the rename works on every OS.
    std::fs::rename(p.0.join("app.log"), p.0.join("app.log.1")).unwrap();
    p.write("app.log", b"new\n");
    assert_eq!(p.texts(&cache, "app.log", None), ["new"]);
}

#[test]
fn range_commands_refuse_a_directory() {
    let p = Project::new();
    std::fs::create_dir(p.0.join("sub")).unwrap();
    let cache = LargeTextCache::default();
    let err = p.info(&cache, "sub", None).unwrap_err();
    assert_eq!(err, "sub is a directory, not a file");
    assert_eq!(range_of(&cache, p.root(), "sub", None, 0, 1).unwrap_err(), err);
    assert_eq!(search_in(&cache, p.root(), "sub", None, "x", true).unwrap_err(), err);
}

#[cfg(unix)]
#[test]
fn range_commands_refuse_a_symlink_out() {
    let p = Project::new();
    std::os::unix::fs::symlink("/etc/hosts", p.0.join("hosts.log")).unwrap();
    let cache = LargeTextCache::default();
    for err in [
        p.info(&cache, "hosts.log", None).unwrap_err(),
        range_of(&cache, p.root(), "hosts.log", None, 0, 1).unwrap_err(),
        search_in(&cache, p.root(), "hosts.log", None, "local", true).unwrap_err(),
    ] {
        assert!(err.contains("outside the project"), "{err}");
    }
}

#[test]
fn search_column_is_in_chars() {
    assert_eq!(columns("日本 ERROR", "ERROR", true), [3]);
    assert_eq!(columns("a\u{1F600}bab", "b", true), [2, 4]);
}

#[test]
fn search_honours_match_case() {
    assert_eq!(columns("Error ERROR error", "error", true), [12]);
    assert_eq!(columns("Error ERROR error", "error", false), [0, 6, 12]);
    assert_eq!(columns("ÉCOLE école", "école", false), [0, 6]);
}

#[test]
fn search_caps_at_1000() {
    let p = Project::new();
    p.write("many.log", "ERROR\n".repeat(MAX_MATCHES + 5).as_bytes());
    p.write("few.log", "ERROR\n".repeat(MAX_MATCHES).as_bytes());
    let cache = LargeTextCache::default();
    let many = search_in(&cache, p.root(), "many.log", None, "ERROR", true).unwrap();
    assert_eq!((many.matches.len(), many.capped), (MAX_MATCHES, true));
    let few = search_in(&cache, p.root(), "few.log", None, "ERROR", true).unwrap();
    assert_eq!((few.matches.len(), few.capped), (MAX_MATCHES, false));
    assert!(search_in(&cache, p.root(), "few.log", None, "", true).unwrap().matches.is_empty());
}

#[test]
fn cache_key_folds_case_on_windows_only() {
    let a = Path::new(r"\\?\C:\Logs\App.log");
    let b = Path::new(r"\\?\c:\logs\app.log");
    assert_eq!(cache_key(a, true), cache_key(b, true));
    assert_ne!(cache_key(a, false), cache_key(b, false));
}

#[test]
fn sharing_violation_reads_as_in_use() {
    for code in [32, 33] {
        let e = std::io::Error::from_raw_os_error(code);
        assert_eq!(read_error(&e, true), "File is in use by another program");
        assert_ne!(read_error(&e, false), "File is in use by another program");
    }
}

#[test]
fn cache_keeps_8_files_and_the_newest() {
    let mut c: VecDeque<usize> = (0..12).map(|_| 1).collect();
    evict(&mut c, |n| *n);
    assert_eq!(c.len(), CACHE_FILES);
    let mut big: VecDeque<usize> = VecDeque::from([CACHE_OFFSETS, 5, 5]);
    evict(&mut big, |n| *n);
    assert_eq!(big, [CACHE_OFFSETS]);
}

#[test]
fn an_unchanged_file_reuses_its_index() {
    let p = Project::new();
    p.write("a.log", b"x\n");
    let cache = LargeTextCache::default();
    let (first, _) = index(&cache, p.root(), "a.log", None).unwrap();
    let (again, _) = index(&cache, p.root(), "a.log", None).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    // Another encoding is another index.
    let (other, _) = index(&cache, p.root(), "a.log", Some("windows-1252")).unwrap();
    assert!(!Arc::ptr_eq(&first, &other));
    assert_eq!(lock(&cache).len(), 2);
}

/// Two calls at once on a file not indexed yet: the second waits for the first
/// build and reuses it (one `built` id), instead of building again.
#[test]
fn overlapping_calls_build_the_index_once() {
    let mut text = String::new();
    while text.len() < 4 * SCAN_CHUNK {
        text.push_str("2026-12-23 12:00:00 INFO a line long enough to scan\n");
    }
    let p = Project::new();
    p.write("busy.log", text.as_bytes());
    let cache = LargeTextCache::default();
    let start = std::sync::Barrier::new(2);
    let built: Vec<u64> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..2)
            .map(|_| {
                s.spawn(|| {
                    start.wait();
                    p.info(&cache, "busy.log", None).unwrap().built
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert_eq!(built[0], built[1], "one build shared by both calls");
    assert_eq!(lock(&cache).len(), 1);
    assert!(cache.files.lock().unwrap().is_empty(), "per-file locks are dropped after use");
}

#[test]
fn range_commands_stay_local() {
    let remote = [include_str!("../remote/command.rs"), include_str!("../remote/handler.rs")].concat();
    for name in ["file_index_lines", "file_read_lines", "file_search"] {
        assert!(!remote.contains(name), "{name} must stay local-only");
    }
}

#[test]
fn range_commands_are_registered() {
    let handlers = include_str!("../handlers.rs");
    for name in ["file_index_lines", "file_read_lines", "file_search"] {
        assert!(handlers.contains(&format!("range::{name}")), "{name} not registered");
    }
    assert!(include_str!("../lib.rs").contains("LargeTextCache::default()"));
}
