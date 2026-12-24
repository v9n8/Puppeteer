//! History replay shaping: read the log tail, slim each line, keep the
//! newest lines inside a byte budget and split them into bounded batches.
//!
//! A run log can hold base64 screenshots (hundreds of KB per line) or huge tool
//! outputs. Sent as-is, a replay pushes several MB over the relay and the phone
//! parses it all on its main thread. Desktop views read the log file directly
//! and keep full fidelity; this only shapes what goes to the Controller. The
//! same rules serve Claude and Codex runs: both logs use the SDK line shape.

use serde_json::{Map, Value};

/// Cap on how many log lines a single replay returns, to protect the link.
/// Newer-than-cap logs are truncated from the FRONT (oldest dropped)
/// so the Controller still lands on the most recent context.
pub const REPLAY_MAX_LINES: usize = 2000;
/// Bytes read from the end of a log for a replay: a log of a few huge lines
/// must not be read whole either.
pub(crate) const REPLAY_READ_BYTES: u64 = 4 * 1024 * 1024;
/// Bytes of slimmed lines one replay sends; the newest line goes even if over.
pub(crate) const REPLAY_BUDGET_BYTES: usize = 2 * 1024 * 1024;
/// Lines per replay batch envelope.
pub(crate) const REPLAY_BATCH: usize = 200;
/// Rough bytes per replay batch envelope; a bigger line travels alone.
pub(crate) const REPLAY_BATCH_BYTES: usize = 256 * 1024;
/// Longest string kept whole in a replayed line.
pub(crate) const REPLAY_MAX_STRING: usize = 64 * 1024;
/// Stands in for an inline image. English in the data, no i18n key: every
/// Controller bundle already renders a `text` block as is.
pub(crate) const REPLAY_IMAGE_PLACEHOLDER: &str = "[image omitted on remote]";

/// The last lines of the log (at most [`REPLAY_MAX_LINES`]), from its
/// last [`REPLAY_READ_BYTES`] only. No log → none.
pub(crate) fn log_tail(path: &std::path::Path) -> Vec<String> {
    log_tail_ends(path).0
}

/// [`log_tail`], and whether the bytes read end a line (nothing read: true).
pub(crate) fn log_tail_ends(path: &std::path::Path) -> (Vec<String>, bool) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return (Vec::new(), true) };
    let start = f.metadata().map_or(0, |m| m.len().saturating_sub(REPLAY_READ_BYTES));
    let mut bytes = Vec::new();
    if f.seek(SeekFrom::Start(start)).and_then(|_| f.take(REPLAY_READ_BYTES).read_to_end(&mut bytes)).is_err() {
        return (Vec::new(), true);
    }
    let ends_with_newline = bytes.last().is_none_or(|&b| b == b'\n');
    let text = String::from_utf8_lossy(&bytes);
    // Read from the middle of a line: drop that partial first line.
    let skip = usize::from(start > 0);
    let lines: Vec<&str> = text.lines().skip(skip).collect();
    let lines = lines[lines.len().saturating_sub(REPLAY_MAX_LINES)..].iter().map(|l| l.to_string()).collect();
    (lines, ends_with_newline)
}

/// The file's tail followed by a live run's complete unwritten lines, under the
/// same line cap. With none, `file` as is. A file that ends mid-line ends on a
/// torn append (failing disk): any part of the unwritten bytes may be in it,
/// so the file goes alone, without its partial line.
pub(crate) fn with_unwritten(mut file: Vec<String>, ends_with_newline: bool, unwritten: &str) -> Vec<String> {
    if !unwritten.contains('\n') {
        return file;
    }
    if !ends_with_newline {
        file.pop();
        return file;
    }
    file.extend(unwritten.lines().map(str::to_owned));
    file.drain(..file.len().saturating_sub(REPLAY_MAX_LINES));
    file
}

/// `s` cut to at most [`REPLAY_MAX_STRING`] bytes on a char boundary, plus a
/// marker saying how much was dropped. `None` when it already fits.
fn truncate_str(s: &str) -> Option<String> {
    if s.len() <= REPLAY_MAX_STRING {
        return None;
    }
    let mut cut = REPLAY_MAX_STRING;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    Some(format!("{}…[truncated {} bytes]", &s[..cut], s.len() - cut))
}

/// An inline image block: Claude's `source.data` (prompt images the Host logs
/// for both engines, old tool results), an MCP image's own `data` (Codex logs
/// MCP results raw), or a `data:` URL under `url` / `image_url`.
fn is_inline_image(map: &Map<String, Value>) -> bool {
    if map.get("type").and_then(Value::as_str) != Some("image") {
        return false;
    }
    let source_data = map.get("source").and_then(|s| s.get("data")).is_some_and(Value::is_string);
    let mcp_data = map.get("data").is_some_and(Value::is_string);
    let data_url = ["url", "image_url"]
        .iter()
        .any(|k| map.get(*k).and_then(Value::as_str).is_some_and(|u| u.starts_with("data:")));
    source_data || mcp_data || data_url
}

/// The CLI's own copy of a tool-result picture, `{"type":"image/png","base64":..}`
/// under `tool_use_result.file` in Claude logs written before the images moved
/// to the run folder.
fn is_cli_image_copy(map: &Map<String, Value>) -> bool {
    map.get("base64").is_some_and(Value::is_string)
        && map.get("type").and_then(Value::as_str).is_some_and(|t| t.starts_with("image/"))
}

/// Replace inline images and cut oversized strings in place. True when anything
/// changed, so untouched lines ship byte-for-byte.
fn slim_value(v: &mut Value) -> bool {
    match v {
        Value::Object(map) if is_inline_image(map) => {
            *v = serde_json::json!({ "type": "text", "text": REPLAY_IMAGE_PLACEHOLDER });
            true
        }
        Value::Object(map) => {
            let mut changed = false;
            if is_cli_image_copy(map) {
                map.insert("base64".into(), Value::from(REPLAY_IMAGE_PLACEHOLDER));
                changed = true;
            }
            // No short-circuit: every child must be slimmed.
            map.values_mut().fold(changed, |acc, x| slim_value(x) | acc)
        }
        Value::Array(items) => items.iter_mut().fold(false, |acc, x| slim_value(x) | acc),
        Value::String(s) => match truncate_str(s) {
            Some(t) => {
                *s = t;
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// One log line as the Controller gets it: images become a text placeholder,
/// huge strings are cut, a non-JSON line is only cut. A line that needs no
/// change keeps its original bytes (no re-serialization).
pub(crate) fn slim_line(line: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else {
        return truncate_str(line).unwrap_or_else(|| line.to_string());
    };
    if !slim_value(&mut v) {
        return line.to_string();
    }
    serde_json::to_string(&v).unwrap_or_else(|_| line.to_string())
}

/// The newest slimmed lines that fit [`REPLAY_BUDGET_BYTES`], oldest first. The
/// newest line is kept even when it alone is over. Works from the tail so
/// dropped lines are never parsed.
pub(crate) fn select_lines(raw: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    for raw in raw.iter().rev() {
        let line = slim_line(raw);
        if !kept.is_empty() && bytes + line.len() > REPLAY_BUDGET_BYTES {
            break;
        }
        bytes += line.len();
        kept.push(line);
    }
    kept.reverse();
    kept
}

/// Lines split into batches of at most [`REPLAY_BATCH`] lines and roughly
/// [`REPLAY_BATCH_BYTES`]; every batch holds at least one line.
pub(crate) fn batches(lines: Vec<String>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cur_bytes = 0usize;
    for line in lines {
        if !cur.is_empty() && (cur.len() >= REPLAY_BATCH || cur_bytes + line.len() > REPLAY_BATCH_BYTES) {
            out.push(std::mem::take(&mut cur));
            cur_bytes = 0;
        }
        cur_bytes += line.len();
        cur.push(line);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The replay of the log at `path`: lines sent, and their batches.
pub(crate) fn replay_batches(path: &std::path::Path) -> (usize, Vec<Vec<String>>) {
    replay_batches_of(log_tail(path))
}

/// The replay of raw log lines (oldest first): lines sent, and their batches.
pub(crate) fn replay_batches_of(raw: Vec<String>) -> (usize, Vec<Vec<String>>) {
    let lines = select_lines(raw);
    (lines.len(), batches(lines))
}

#[cfg(test)]
#[path = "replay_slim_tests.rs"]
mod tests;
