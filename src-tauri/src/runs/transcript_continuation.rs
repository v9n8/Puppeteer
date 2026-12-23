//! The Claude CLI's `continued-in` record: when it carries a session on in a new
//! one, it appends `{"type":"continued-in","continuedInSessionId":"<next>"}` to
//! the old transcript, then keeps writing only the new file. Metadata lines
//! (`cost-state`, `api-request-route`, …) can still follow the record, so the
//! old session is "continued" when the record comes after its last message,
//! not when it is the last line. Same rule as the Claude Agent SDK, which scans
//! a transcript backwards until its first `user` / `assistant` record.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

/// The `type` of the record the Claude CLI appends when it continues a session in a new one.
pub const CONTINUED_IN: &str = "continued-in";
/// How much of a transcript's end [`continued_in_file`] reads.
pub const TAIL_BYTES: u64 = 256 << 10;

/// The session the CLI continued this transcript in: scanning `transcript` (a whole Claude
/// transcript or its tail) backwards, the `continuedInSessionId` of a `continued-in` record met
/// before any `user` / `assistant` record. None otherwise, and when that id is not a plain one:
/// callers join it into paths.
pub fn continued_in(transcript: &[u8]) -> Option<String> {
    for line in transcript.split(|b| *b == b'\n').rev() {
        // Blank, or not a whole record: the tail window's cut first line, a line still being written.
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("user" | "assistant") => return None,
            Some(CONTINUED_IN) => {
                return v
                    .get("continuedInSessionId")
                    .and_then(Value::as_str)
                    .filter(|s| crate::commands::runs::is_plain_session_id(s))
                    .map(str::to_string)
            }
            _ => {}
        }
    }
    None
}

/// [`continued_in`] over the last [`TAIL_BYTES`] of the file at `path`; Ok(None) when it is missing.
pub fn continued_in_file(path: &Path) -> std::io::Result<Option<String>> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail)?;
    Ok(continued_in(&tail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lines(records: &[Value]) -> Vec<u8> {
        records.iter().map(|r| format!("{r}\n")).collect::<String>().into_bytes()
    }

    fn assistant() -> Value {
        json!({ "type": "assistant", "uuid": "a1", "isSidechain": false, "message": { "role": "assistant", "content": [] } })
    }

    fn continued(next: &str) -> Value {
        json!({ "type": CONTINUED_IN, "timestamp": "2026-12-23T02:40:21.770Z", "sessionId": "A", "continuedInSessionId": next })
    }

    fn meta(kind: &str) -> Value {
        json!({ "type": kind, "sessionId": "A" })
    }

    #[test]
    fn the_record_is_found_behind_trailing_metadata() {
        // The tail seen in a real transcript (anonymised).
        let t = lines(&[assistant(), meta("api-request-route"), meta("cost-state"), continued("B"), meta("cost-state")]);
        assert_eq!(continued_in(&t), Some("B".to_string()));
    }

    #[test]
    fn a_message_after_the_record_or_no_record_means_not_continued() {
        let user = json!({ "type": "user", "isSidechain": true, "message": { "role": "user", "content": "go on" } });
        assert_eq!(continued_in(&lines(&[continued("B"), meta("cost-state"), user])), None);
        assert_eq!(continued_in(&lines(&[continued("B"), assistant()])), None);
        assert_eq!(continued_in(&lines(&[assistant(), meta("cost-state")])), None);
        assert_eq!(continued_in(b""), None);
        // A record without a usable id names no session.
        assert_eq!(continued_in(&lines(&[assistant(), continued("")])), None);
        assert_eq!(continued_in(&lines(&[assistant(), json!({ "type": CONTINUED_IN })])), None);
        assert_eq!(continued_in(&lines(&[assistant(), json!({ "type": CONTINUED_IN, "continuedInSessionId": 5 })])), None);
        // Nor does one that would name a path outside the transcript store.
        for id in ["../x", "a/b", "B.jsonl", "B C"] {
            assert_eq!(continued_in(&lines(&[assistant(), continued(id)])), None, "{id}");
        }
        assert_eq!(continued_in(&lines(&[assistant(), continued("0b5c-08_x")])), Some("0b5c-08_x".to_string()));
    }

    #[test]
    fn cut_and_partial_lines_are_skipped() {
        let mut t = b"ssage\":{\"role\":\"user\"}}\n".to_vec();
        t.extend(lines(&[continued("B")]));
        t.extend(b"{\"type\":\"cost-st");
        assert_eq!(continued_in(&t), Some("B".to_string()));
    }

    #[test]
    fn the_file_is_read_from_its_tail() {
        let dir = std::env::temp_dir().join(format!("puppeteer-continued-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("A.jsonl");
        assert_eq!(continued_in_file(&path).unwrap(), None, "a missing file is not continued");

        // Larger than the window: the head is never read, the record at the end is found.
        let filler = format!("{}\n", json!({ "type": "user", "message": { "content": "x".repeat(4096) } }));
        let mut big = filler.repeat((TAIL_BYTES as usize / filler.len()) + 8).into_bytes();
        assert!(big.len() as u64 > TAIL_BYTES);
        big.extend(lines(&[assistant(), continued("B"), meta("cost-state")]));
        std::fs::write(&path, &big).unwrap();
        assert_eq!(continued_in_file(&path).unwrap(), Some("B".to_string()));

        std::fs::write(&path, lines(&[assistant()])).unwrap();
        assert_eq!(continued_in_file(&path).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
