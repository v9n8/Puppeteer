use super::*;

/// Records the "files changed" list needs, reduced to the fields it reads.
#[derive(Debug, Serialize)]
pub struct RunToolRecords {
    pub records: Vec<String>,
    pub revision: RunLogRevision,
}

/// `input` keys that can name a file. Mirrors `FILE_PATH_KEYS` plus the payload
/// keys `fileTargets()` inspects in `src/components/MentionedFiles.vue`.
const TOOL_INPUT_KEEP_KEYS: [&str; 6] =
    ["file_path", "notebook_path", "path", "changes", "input", "patch"];

/// Scan a whole log for the tool calls that touched files, WITHOUT sending the
/// log to the frontend.
///
/// This backs the "files changed" button, which needs a count over the entire run
/// — the run viewer now only loads a window, so deriving it from what's on screen
/// would under-report. Rather than reimplementing the (engine-specific) path
/// extraction in Rust and risking it drifting from the TypeScript, this returns
/// the matching records in their original shape and lets the existing
/// `writeActionOf` / `fileTargets` logic run on them unchanged.
///
/// Safe to do generically because the log is already normalised: Codex's
/// `fileChange` / `apply_patch` items are rewritten into Claude-shaped
/// `tool_use` blocks by the Codex sidecar before they are ever written
/// (`sidecar-codex/index.mjs`), so both engines look identical here.
///
/// Each record is PRUNED to the fields the caller actually reads. That matters:
/// a `Write` tool_use carries the entire file body in `input.content`, and a
/// `tool_result` carries whole file reads — keeping those would rebuild the very
/// payload this is meant to avoid. Only `is_error` is kept from results.
#[tauri::command]
pub async fn get_run_tool_records(
    db: State<'_, Db>,
    run_id: String,
) -> Result<RunToolRecords, String> {
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader};

    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let revision = build_revision(&row, &run_id);
    let Some(path) = revision.path.as_ref().map(PathBuf::from) else {
        return Ok(RunToolRecords {
            records: Vec::new(),
            revision,
        });
    };

    let file = fs::File::open(&path).map_err(|e| format!("open log: {}", e))?;
    // Large enough that a multi-MB record (a pasted image) doesn't thrash, but
    // the reader still streams — the file is never held in memory as a whole.
    let reader = BufReader::with_capacity(256 * 1024, file);
    let mut records: Vec<String> = Vec::new();

    for line in reader.lines() {
        let Ok(line) = line else { continue };
        // Cheap substring reject before paying for a JSON parse. The vast
        // majority of records are assistant text and never match.
        if !line.contains("tool_use") && !line.contains("tool_result") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let Some(content) = v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_array())
        else {
            continue;
        };

        let mut kept: Vec<Value> = Vec::new();
        for block in content {
            let btype = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match (ty, btype) {
                ("assistant", "tool_use") => {
                    let mut input = serde_json::Map::new();
                    if let Some(obj) = block.get("input").and_then(|i| i.as_object()) {
                        for k in TOOL_INPUT_KEEP_KEYS {
                            if let Some(v) = obj.get(k) {
                                input.insert(k.to_string(), v.clone());
                            }
                        }
                    }
                    kept.push(json!({
                        "type": "tool_use",
                        "id": block.get("id").cloned().unwrap_or(Value::Null),
                        "name": block.get("name").cloned().unwrap_or(Value::Null),
                        "input": Value::Object(input),
                    }));
                }
                ("user", "tool_result") => {
                    kept.push(json!({
                        "type": "tool_result",
                        "tool_use_id": block.get("tool_use_id").cloned().unwrap_or(Value::Null),
                        "is_error": block.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false),
                        // Deliberately empty: only `is_error` is read, and real
                        // contents are whole file reads.
                        "content": "",
                    }));
                }
                _ => {}
            }
        }
        if kept.is_empty() {
            continue;
        }
        let reduced = json!({ "type": ty, "message": { "content": kept } });
        records.push(reduced.to_string());
    }

    Ok(RunToolRecords { records, revision })
}

/// One pruned `type: "user"` record plus the byte offset it starts at, so the
/// viewer can jump straight to it with a forward read instead of paging back.
#[derive(Debug, Serialize)]
pub struct UserRecord {
    pub offset: u64,
    pub json: String,
}

/// The `type: "user"` records of a run, pruned to just what the turn navigator
/// needs. One per record, in chronological order.
#[derive(Debug, Serialize)]
pub struct RunUserRecords {
    pub records: Vec<UserRecord>,
    pub revision: RunLogRevision,
}

/// Longest user-text kept per block. A preview only ever shows the first ~160
/// chars (see `turnLabel`), so anything beyond a small bound is dead weight.
const USER_TEXT_MAX: usize = 4000;

/// Prune a `type: "user"` record down to what the frontend turn navigator reads.
///
/// Keeps every top-level field (so `isCompactSummary` and friends still drive the
/// SAME frontend detection) but strips the message content to text + image
/// placeholders: `tool_result` blocks (the SDK's echo of tool output — often
/// whole file reads) are dropped, and an image block's multi-MB base64 payload is
/// replaced with a stub so an image-only turn still registers without shipping
/// the bytes. Returns the record re-serialised as one JSON line.
fn prune_user_record(mut v: serde_json::Value) -> String {
    use serde_json::{json, Value};
    if let Some(msg) = v.get_mut("message").and_then(|m| m.as_object_mut()) {
        if let Some(content) = msg.remove("content") {
            let pruned = match content {
                Value::String(s) => Value::String(truncate_chars(&s, USER_TEXT_MAX)),
                Value::Array(blocks) => {
                    let mut kept: Vec<Value> = Vec::new();
                    for block in &blocks {
                        match block.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                            "text" => {
                                let text = block.get("text").and_then(|t| t.as_str()).unwrap_or("");
                                kept.push(json!({
                                    "type": "text",
                                    "text": truncate_chars(text, USER_TEXT_MAX),
                                }));
                            }
                            "image" => {
                                let media = block
                                    .get("source")
                                    .and_then(|s| s.get("media_type"))
                                    .and_then(|m| m.as_str())
                                    .unwrap_or("image/png");
                                kept.push(json!({
                                    "type": "image",
                                    "source": { "type": "base64", "media_type": media, "data": "x" },
                                }));
                            }
                            // tool_result and anything else carry no user text.
                            _ => {}
                        }
                    }
                    Value::Array(kept)
                }
                other => other,
            };
            msg.insert("content".to_string(), pruned);
        }
    }
    v.to_string()
}

/// Scan a whole log for the user's own prompts, WITHOUT sending the log to the
/// frontend. Backs the turn navigator, which must reflect every prompt in the
/// session — the run viewer only loads a tail window, so deriving the list from
/// what's on screen under-reports (a single turn spans many tool records).
///
/// Returns the pruned `type: "user"` records in their original shape so the
/// existing `parseStreamLogWindow` logic runs on them unchanged (compaction
/// summaries, slash-command messages and tool_result-only echoes are filtered
/// there, exactly as in the main view) — no risk of a Rust reimplementation
/// drifting from the TypeScript.
#[tauri::command]
pub async fn get_run_user_records(
    db: State<'_, Db>,
    run_id: String,
) -> Result<RunUserRecords, String> {
    use serde_json::Value;
    use std::io::{BufRead, BufReader};

    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let revision = build_revision(&row, &run_id);
    let Some(path) = revision.path.as_ref().map(PathBuf::from) else {
        return Ok(RunUserRecords {
            records: Vec::new(),
            revision,
        });
    };

    let file = fs::File::open(&path).map_err(|e| format!("open log: {}", e))?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut records: Vec<UserRecord> = Vec::new();

    // Track the byte offset of each line start — `read_until` keeps the raw bytes
    // (newline included) so the running total matches what the forward reader
    // seeks to.
    let mut offset: u64 = 0;
    let mut raw: Vec<u8> = Vec::new();
    loop {
        raw.clear();
        let n = reader
            .read_until(b'\n', &mut raw)
            .map_err(|e| format!("read log: {}", e))?;
        if n == 0 {
            break;
        }
        let start = offset;
        offset += n as u64;

        let line = String::from_utf8_lossy(&raw[..n]);
        let line = line.trim_end_matches('\n').trim_end_matches('\r');
        // Cheap substring reject before paying for a JSON parse.
        if !line.contains("\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("user") {
            continue;
        }
        records.push(UserRecord {
            offset: start,
            json: prune_user_record(v),
        });
    }

    Ok(RunUserRecords { records, revision })
}

// ── Find in a run (⌘F) ───────────────────────────────────────────────────────
//
// The run viewer only holds a window of the log in the DOM, so a DOM search
// misses every turn outside it. `search_run_log` scans the whole file instead;
// the viewer jumps to a hit with a forward read and highlights it there.

/// Most hits one search returns; past it the result says `truncated`.
const LOG_SEARCH_MAX_HITS: usize = 500;
/// Characters of context kept on each side of a match in its snippet.
const LOG_SEARCH_CONTEXT_CHARS: usize = 60;

/// A log record whose text matches, one per record.
#[derive(Debug, Serialize, PartialEq)]
pub struct RunLogHit {
    /// Byte offset the record starts at — a `get_run_log_forward` cursor.
    pub offset: u64,
    /// The record's first match with some context, whitespace collapsed.
    pub snippet: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RunLogSearch {
    pub hits: Vec<RunLogHit>,
    /// More records matched than were returned.
    pub truncated: bool,
}

/// The text a reader sees of a record: user prompts and assistant replies.
/// Tool input / output and thinking are left out — they are mostly file bodies,
/// and shown collapsed, so a hit there could not be highlighted after the jump.
/// So are the user records the transcript (`lib/streamEvents.ts`) turns into
/// collapsed markers or drops: harness-injected ones (`isMeta` / `isSynthetic`:
/// skill bodies, local-command caveats) and a slash command's `<command-*>`
/// wrapper, shown as the prompt `/name args` and its stdout.
///
/// The session-search index (`session_search`) stores these texts. Since CA-21
/// a growing log only appends records past the last indexed one, so rows
/// before it are never read again: a change to what this returns must ship
/// with an index reset, e.g. a migration `DELETE FROM session_search_runs;`,
/// so `catch_up` rebuilds every run with the new rule.
pub(crate) fn record_texts(v: &serde_json::Value) -> Vec<Cow<'_, str>> {
    use serde_json::Value;
    let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if ty != "user" && ty != "assistant" {
        return Vec::new();
    }
    let texts: Vec<&str> = match v.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
            .collect(),
        _ => Vec::new(),
    };
    if ty == "assistant" {
        return texts.into_iter().map(Cow::Borrowed).collect();
    }
    let injected = ["isMeta", "isSynthetic"].iter().any(|k| v.get(*k) == Some(&Value::Bool(true)));
    texts
        .into_iter()
        .filter_map(|t| {
            if t.contains("<command-name>") || t.contains("<local-command-") {
                let shown = super::transcript_lines::shown_command_text(t);
                (!shown.is_empty()).then_some(Cow::Owned(shown))
            } else {
                (!injected).then_some(Cow::Borrowed(t))
            }
        })
        .collect()
}

/// Byte range of the first match of `needle` in `hay`. Case-insensitive
/// matching folds char by char, so the range is always in `hay`'s own bytes
/// (lowercasing the whole string can change its length, e.g. `İ`).
pub(crate) fn find_match(hay: &str, needle: &str, case_sensitive: bool) -> Option<(usize, usize)> {
    if case_sensitive {
        return hay.find(needle).map(|i| (i, i + needle.len()));
    }
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return None;
    }
    'start: for (start, _) in hay.char_indices() {
        let mut k = 0;
        for (i, c) in hay[start..].char_indices() {
            for l in c.to_lowercase() {
                if k == needle.len() || l != needle[k] {
                    continue 'start;
                }
                k += 1;
            }
            if k == needle.len() {
                return Some((start, start + i + c.len_utf8()));
            }
        }
    }
    None
}

/// `text[start..end]` with up to [`LOG_SEARCH_CONTEXT_CHARS`] chars on each
/// side, on one line, `…` marking a cut.
pub(crate) fn match_snippet(text: &str, start: usize, end: usize) -> String {
    let from = text[..start]
        .char_indices()
        .rev()
        .nth(LOG_SEARCH_CONTEXT_CHARS - 1)
        .map(|(i, _)| i)
        .unwrap_or(0);
    let to = text[end..]
        .char_indices()
        .nth(LOG_SEARCH_CONTEXT_CHARS)
        .map(|(i, _)| end + i)
        .unwrap_or(text.len());
    let body = text[from..to].split_whitespace().collect::<Vec<_>>().join(" ");
    let head = if from > 0 { "…" } else { "" };
    let tail = if to < text.len() { "…" } else { "" };
    format!("{head}{body}{tail}")
}

/// Find `query` across the WHOLE log of a run, not just the window on screen.
/// Read-only, like `get_run_log_page`, so a remote Controller may call it too.
#[tauri::command]
pub async fn search_run_log(
    db: State<'_, Db>,
    run_id: String,
    query: String,
    case_sensitive: bool,
) -> Result<RunLogSearch, String> {
    crate::features::require(db.inner(), FIND_IN_PAGE_FEATURE).await?;
    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let Some((_, path)) = resolve_log_source(&row, &run_id) else {
        return Ok(RunLogSearch { hits: Vec::new(), truncated: false });
    };
    search_log_file(&path, &query, case_sensitive, LOG_SEARCH_MAX_HITS)
        .map_err(|e| format!("read log: {}", e))
}

#[cfg(test)]
mod tool_record_tests {
    use super::*;
    use serde_json::{json, Value};

    /// The pruning half of `get_run_tool_records`, lifted out so it can be
    /// exercised without a database. Mirrors the loop body exactly.
    fn reduce(line: &str) -> Option<String> {
        if !line.contains("tool_use") && !line.contains("tool_result") {
            return None;
        }
        let v: Value = serde_json::from_str(line).ok()?;
        let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let content = v.get("message")?.get("content")?.as_array()?;
        let mut kept: Vec<Value> = Vec::new();
        for block in content {
            let btype = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match (ty, btype) {
                ("assistant", "tool_use") => {
                    let mut input = serde_json::Map::new();
                    if let Some(obj) = block.get("input").and_then(|i| i.as_object()) {
                        for k in TOOL_INPUT_KEEP_KEYS {
                            if let Some(v) = obj.get(k) {
                                input.insert(k.to_string(), v.clone());
                            }
                        }
                    }
                    kept.push(json!({
                        "type": "tool_use",
                        "id": block.get("id").cloned().unwrap_or(Value::Null),
                        "name": block.get("name").cloned().unwrap_or(Value::Null),
                        "input": Value::Object(input),
                    }));
                }
                ("user", "tool_result") => {
                    kept.push(json!({
                        "type": "tool_result",
                        "tool_use_id": block.get("tool_use_id").cloned().unwrap_or(Value::Null),
                        "is_error": block.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false),
                        "content": "",
                    }));
                }
                _ => {}
            }
        }
        if kept.is_empty() {
            return None;
        }
        Some(json!({ "type": ty, "message": { "content": kept } }).to_string())
    }

    #[test]
    fn drops_the_file_body_but_keeps_the_path() {
        let body = "x".repeat(100_000);
        let line = json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use", "id": "t1", "name": "Write",
                "input": { "file_path": "/proj/a.ts", "content": body }
            }]}
        })
        .to_string();
        let out = reduce(&line).unwrap();
        assert!(out.contains("/proj/a.ts"));
        assert!(out.contains("\"name\":\"Write\""));
        // The 100KB payload must not survive.
        assert!(out.len() < 500, "reduced record still huge: {}", out.len());
    }

    #[test]
    fn keeps_the_codex_patch_text_which_names_the_files() {
        let line = json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use", "id": "t2", "name": "Edit",
                "input": { "input": "*** Update File: src/main.rs\n-a\n+b\n" }
            }]}
        })
        .to_string();
        let out = reduce(&line).unwrap();
        assert!(out.contains("*** Update File: src/main.rs"));
    }

    #[test]
    fn keeps_codex_changes_payload() {
        let line = json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use", "id": "t3", "name": "Edit",
                "input": { "changes": [{ "path": "src/lib.rs", "kind": "update" }], "unified_diff": "noise" }
            }]}
        })
        .to_string();
        let out = reduce(&line).unwrap();
        assert!(out.contains("src/lib.rs"));
        assert!(!out.contains("noise"));
    }

    #[test]
    fn tool_result_keeps_only_the_error_flag() {
        let line = json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result", "tool_use_id": "t1",
                "is_error": true, "content": "y".repeat(50_000)
            }]}
        })
        .to_string();
        let out = reduce(&line).unwrap();
        assert!(out.contains("\"is_error\":true"));
        assert!(out.contains("\"tool_use_id\":\"t1\""));
        assert!(out.len() < 300);
    }

    #[test]
    fn ignores_records_with_no_tool_blocks() {
        let line = json!({
            "type": "assistant",
            "message": { "content": [{ "type": "text", "text": "just talking about tool_use" }]}
        })
        .to_string();
        assert!(reduce(&line).is_none());
    }

    #[test]
    fn ignores_plain_assistant_text() {
        let line = json!({
            "type": "assistant",
            "message": { "content": [{ "type": "text", "text": "hello" }]}
        })
        .to_string();
        assert!(reduce(&line).is_none());
    }
}
