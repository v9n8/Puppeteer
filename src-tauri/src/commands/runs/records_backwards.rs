//! Reading a run log's newest records, walking back from a byte offset. Both
//! engines' run logs are newline-delimited records, so this serves either.

use std::fs;
use std::path::Path;

/// Walk backwards from `before`, collecting whole records.
///
/// Returns `(records oldest-first, byte offset the first record starts at)`.
///
/// `max_bytes` is a soft cap, not a window size: a single record can legitimately
/// exceed it (a user turn carrying a pasted image is raw base64 and routinely
/// runs to megabytes), so the walk always yields at least one complete record
/// before the cap can stop it. Reading a fixed number of trailing bytes would
/// have sliced such a record in half.
pub(super) fn read_records_backwards(
    path: &Path,
    before: u64,
    max_records: usize,
    max_bytes: u64,
) -> std::io::Result<(Vec<String>, u64)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let end = before.min(len);
    if end == 0 || max_records == 0 {
        return Ok((Vec::new(), 0));
    }

    const CHUNK: u64 = 64 * 1024;
    let mut region_start = end;
    // Chunks newest-first, joined once after the walk. Prepending each chunk to
    // one growing buffer and recounting its newlines every round made a
    // multi-megabyte record (a pasted image) cost quadratic time and copying.
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut newlines = 0usize;
    // 1 when the region's last byte (fixed for the whole walk) isn't a '\n':
    // that unterminated tail is a whole record too.
    let mut trailing = 0usize;

    loop {
        let next_start = region_start.saturating_sub(CHUNK);
        let read_len = (region_start - next_start) as usize;
        if read_len == 0 {
            break;
        }
        let mut chunk = vec![0u8; read_len];
        f.seek(SeekFrom::Start(next_start))?;
        f.read_exact(&mut chunk)?;
        if chunks.is_empty() {
            trailing = usize::from(chunk.last().map(|b| *b != b'\n').unwrap_or(false));
        }
        newlines += chunk.iter().filter(|b| **b == b'\n').count();
        chunks.push(chunk);
        region_start = next_start;

        if region_start == 0 {
            break;
        }

        // How many WHOLE records the region currently holds. Every '\n'
        // terminates one, but while the region starts mid-file the first of them
        // closes a record whose head we never read — that one gets discarded, so
        // it must not be counted. Bytes after the final '\n' are a whole record
        // too (the file's last line, when it isn't newline-terminated).
        let complete = newlines.saturating_sub(1) + trailing;

        if complete >= max_records {
            break;
        }
        // Soft byte cap — only allowed to stop the walk once at least one whole
        // record is in hand. Without that condition a record longer than the cap
        // would end the walk with nothing to return, and paging could never get
        // past it.
        if end - region_start >= max_bytes && complete >= 1 {
            break;
        }
    }
    chunks.reverse();
    let buf = chunks.concat();

    // Record starts within `buf`. When the region begins mid-file, byte 0 is the
    // tail of a record whose head we never read — skip it.
    let mut starts: Vec<usize> = Vec::new();
    if region_start == 0 {
        starts.push(0);
    }
    for (i, b) in buf.iter().enumerate() {
        if *b == b'\n' {
            starts.push(i + 1);
        }
    }

    let mut segs: Vec<(usize, usize)> = Vec::new();
    for (i, s) in starts.iter().enumerate() {
        // Each record ends just before the next record's start (i.e. at its
        // newline); the final one runs to the end of the region.
        let e = starts.get(i + 1).map(|n| n - 1).unwrap_or(buf.len());
        if e > *s {
            segs.push((*s, e));
        }
    }
    if segs.is_empty() {
        return Ok((Vec::new(), region_start));
    }
    let take_from = segs.len().saturating_sub(max_records);
    let kept = &segs[take_from..];
    let cursor = region_start + kept[0].0 as u64;
    let records = kept
        .iter()
        .map(|(s, e)| {
            String::from_utf8_lossy(&buf[*s..*e])
                .trim_end_matches('\r')
                .to_string()
        })
        .collect();
    Ok((records, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn temp_log(name: &str, content: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "puppeteer_records_backwards_{}_{}_{}.log",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        p
    }

    /// Enough lines to force the backward walk across several 64KB chunks.
    fn numbered(n: usize, pad: usize) -> String {
        (0..n)
            .map(|i| format!("{}{}\n", i, "x".repeat(pad)))
            .collect()
    }

    #[test]
    fn reads_the_newest_records_in_order() {
        let p = temp_log("tail", "a\nb\nc\nd\ne\n");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 1 << 20).unwrap();
        assert_eq!(recs, vec!["d".to_string(), "e".to_string()]);
        // "d" starts after "a\nb\nc\n" = 6 bytes.
        assert_eq!(cursor, 6);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn paging_backwards_by_cursor_covers_every_record_exactly_once() {
        let p = temp_log("page", "a\nb\nc\nd\ne\n");
        let mut seen: Vec<String> = Vec::new();
        let mut before = u64::MAX;
        loop {
            let (recs, cursor) = read_records_backwards(&p, before, 2, 1 << 20).unwrap();
            if recs.is_empty() {
                break;
            }
            let mut next = recs;
            next.extend(seen);
            seen = next;
            if cursor == 0 {
                break;
            }
            before = cursor;
        }
        assert_eq!(seen, vec!["a", "b", "c", "d", "e"]);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn never_returns_a_partial_record() {
        // 5000 lines of ~200 bytes forces many chunk reads; every returned record
        // must still be whole.
        let content = numbered(5000, 200);
        let p = temp_log("partial", &content);
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert_eq!(recs.len(), 80);
        assert_eq!(recs[79], format!("4999{}", "x".repeat(200)));
        assert_eq!(recs[0], format!("4920{}", "x".repeat(200)));
        // The cursor must land exactly on a record boundary.
        assert_eq!(content.as_bytes()[cursor as usize - 1], b'\n');
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn stops_at_start_of_file_without_dropping_the_first_record() {
        let p = temp_log("head", "first\nsecond\n");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert_eq!(recs, vec!["first".to_string(), "second".to_string()]);
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn returns_a_newest_record_larger_than_the_byte_cap() {
        // A pasted image arrives as one huge base64 record. When it IS the newest
        // record the cap must not stop the walk early, or the caller would get an
        // empty page and paging could never advance past it.
        let big = "z".repeat(300_000);
        let p = temp_log("big_tail", &format!("small\n{}\n", big));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 64 * 1024).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0], "small");
        assert_eq!(recs[1].len(), big.len());
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn byte_cap_stops_early_rather_than_truncating_a_record() {
        // With a whole record already in hand the cap wins, so the oversized
        // record is left for the next page instead of being cut in half.
        let big = "z".repeat(300_000);
        let p = temp_log("big_mid", &format!("small\n{}\ntail\n", big));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 64 * 1024).unwrap();
        assert_eq!(recs, vec!["tail".to_string()]);
        assert!(cursor > 0);

        // …and the next page picks the big record up whole.
        let (older, _) = read_records_backwards(&p, cursor, 2, 64 * 1024).unwrap();
        assert_eq!(older.last().unwrap().len(), big.len());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn handles_a_file_with_no_trailing_newline() {
        let p = temp_log("nonl", "a\nb\nlast-unterminated");
        let (recs, _) = read_records_backwards(&p, u64::MAX, 2, 1 << 20).unwrap();
        assert_eq!(recs, vec!["b".to_string(), "last-unterminated".to_string()]);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn empty_file_yields_nothing() {
        let p = temp_log("empty", "");
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 80, 1 << 20).unwrap();
        assert!(recs.is_empty());
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    // Records shaped like each engine's log lines: the walk is engine-blind, but
    // both engines write their run log through it.
    const CLAUDE: &str =
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#;
    const CODEX: &str = r#"{"type":"item/completed","item":{"type":"agentMessage","text":"done"}}"#;

    /// A user turn carrying a pasted image, `len` bytes long on one line.
    fn image_record(len: usize) -> String {
        let head = r#"{"type":"user","message":{"content":[{"type":"image","source":{"data":""#;
        let tail = r#""}}]}}"#;
        format!(
            "{}{}{}",
            head,
            "A".repeat(len - head.len() - tail.len()),
            tail
        )
    }

    const FIVE_MB: usize = 5 * 1024 * 1024;

    #[test]
    fn multi_megabyte_record_between_small_ones_comes_back_whole() {
        let big = image_record(FIVE_MB);
        let p = temp_log("mb_mid", &format!("{}\n{}\n{}\n", CLAUDE, big, CODEX));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 1 << 24).unwrap();
        assert_eq!(recs, vec![big.clone(), CODEX.to_string()]);
        assert_eq!(cursor, CLAUDE.len() as u64 + 1);

        let (all, cursor) = read_records_backwards(&p, u64::MAX, 3, 1 << 24).unwrap();
        assert_eq!(all, vec![CLAUDE.to_string(), big, CODEX.to_string()]);
        assert_eq!(cursor, 0);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn multi_megabyte_newest_record_survives_a_smaller_byte_cap() {
        let big = image_record(FIVE_MB);
        let content = format!("{}\n{}\n{}\n", CLAUDE, CODEX, big);
        let p = temp_log("mb_tail", &content);
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 64 * 1024).unwrap();
        assert!(!recs.is_empty());
        assert_eq!(recs.last().unwrap(), &big);
        // The cursor sits exactly where the first returned record starts.
        let first = format!("{}\n", recs[0]);
        assert_eq!(
            &content.as_bytes()[cursor as usize..][..first.len()],
            first.as_bytes()
        );
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn multi_megabyte_record_in_the_middle_waits_for_the_next_page_under_the_cap() {
        let big = image_record(FIVE_MB);
        let p = temp_log("mb_cap", &format!("{}\n{}\n{}\n", CLAUDE, big, CODEX));
        // A 4 MB cap (the history page's) stops inside the 5 MB record, with the
        // newest record already whole.
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 4 * 1024 * 1024).unwrap();
        assert_eq!(recs, vec![CODEX.to_string()]);
        assert_eq!(cursor, (CLAUDE.len() + 1 + big.len() + 1) as u64);

        let (older, _) = read_records_backwards(&p, cursor, 2, 4 * 1024 * 1024).unwrap();
        assert_eq!(older.last().unwrap(), &big);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn unterminated_multi_megabyte_last_line_counts_as_a_record() {
        let big = image_record(FIVE_MB);
        let p = temp_log("mb_nonl", &format!("{}\n{}\n{}", CLAUDE, CODEX, big));
        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 1 << 24).unwrap();
        assert_eq!(recs, vec![CODEX.to_string(), big]);
        assert_eq!(cursor, CLAUDE.len() as u64 + 1);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn before_in_the_middle_of_the_file_reads_the_records_ending_there() {
        let content = numbered(3000, 100);
        let starts: Vec<usize> = std::iter::once(0)
            .chain(content.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let p = temp_log("before_mid", &content);
        let (recs, cursor) = read_records_backwards(&p, starts[2000] as u64, 5, 1 << 20).unwrap();
        let expected: Vec<String> = (1995..2000)
            .map(|i| format!("{}{}", i, "x".repeat(100)))
            .collect();
        assert_eq!(recs, expected);
        assert_eq!(cursor, starts[1995] as u64);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn crlf_split_across_a_chunk_boundary_reads_like_lf() {
        // The newest record plus its "\r\n" is 65535 bytes, so the "\n" before it
        // is the first byte of the last 64 KB chunk and its "\r" the last byte of
        // the chunk before.
        let newest = image_record(65_533);
        let crlf = format!("{}\r\n{}\r\n{}\r\n", CLAUDE, CODEX, newest);
        let bytes = crlf.as_bytes();
        assert_eq!(bytes[bytes.len() - 64 * 1024], b'\n');
        assert_eq!(bytes[bytes.len() - 64 * 1024 - 1], b'\r');
        let p = temp_log("crlf", &crlf);

        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 1, 1 << 20).unwrap();
        assert_eq!(recs, vec![newest.clone()]);
        assert_eq!(cursor, (bytes.len() - 64 * 1024 + 1) as u64);

        let (recs, cursor) = read_records_backwards(&p, u64::MAX, 2, 1 << 20).unwrap();
        assert_eq!(recs, vec![CODEX.to_string(), newest.clone()]);
        assert_eq!(cursor, CLAUDE.len() as u64 + 2);

        let lf = temp_log(
            "crlf_as_lf",
            &format!("{}\n{}\n{}\n", CLAUDE, CODEX, newest),
        );
        let (from_crlf, _) = read_records_backwards(&p, u64::MAX, 3, 1 << 20).unwrap();
        let (from_lf, _) = read_records_backwards(&lf, u64::MAX, 3, 1 << 20).unwrap();
        assert_eq!(from_crlf, from_lf);
        assert!(from_crlf.iter().all(|r| !r.contains('\r')));
        let _ = fs::remove_file(&p);
        let _ = fs::remove_file(&lf);
    }
}
