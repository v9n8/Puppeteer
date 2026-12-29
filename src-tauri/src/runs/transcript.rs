//! Export a run's conversation to a Markdown file the user can keep or share.
//!
//! The file holds what a reader sees of the conversation: the user's prompts
//! and the assistant's replies, read from the persisted log. Tool input /
//! output and thinking are left out — they are where file bodies, `.env`
//! contents and command lines with credentials end up. The secret notes vault
//! never reaches a log, so it cannot reach an export either. What is left still
//! goes through [`redact`]: a key pasted into a prompt, or echoed by the model,
//! must not travel with the file.
//!
//! The destination is chosen here, never by the caller: the project's exports folder in the data root's layout,
//! `<project>/.puppeteer/exports/` or `<root>/projects/<slug>/exports/`.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tauri::State;

use crate::db::Db;

#[path = "transcript_quote.rs"]
mod quote;
use quote::{bare_end, closing_quote, past_inner_hit, starts_word};

const REDACTED: &str = "[redacted]";

/// Credential prefixes recognised in text.
const TOKEN_PREFIXES: &[&str] = &[
    "sk-", "sk_live_", "sk_test_", "rk_live_", // OpenAI / Anthropic, Stripe
    "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", // GitHub
    "glpat-", // GitLab
    "xoxb-", "xoxp-", "xoxa-", "xoxs-", "xoxe-", "xapp-", // Slack
    "AKIA", "ASIA", // AWS access key ids
    "AIza", // Google API keys
    "npm_", "hf_", "pypi-",
];
/// Shortest token body after a prefix: shorter is a word, not a key.
const TOKEN_MIN_BODY: usize = 16;
/// `NAME=value` assignments and `--name value` flags redacted when the name (upper-cased, `-`
/// read as `_`) contains one of these.
const SECRET_NAMES: &[&str] =
    &["TOKEN", "SECRET", "PASSWORD", "PASSWD", "API_KEY", "APIKEY", "PRIVATE_KEY", "ACCESS_KEY", "CREDENTIAL"];
const MAX_NAME: usize = 64;
const MAX_VALUE: usize = 4096;
const MAX_AUTHORITY: usize = 256;

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn run_of(s: &[u8], from: usize, max: usize, ok: impl Fn(u8) -> bool) -> usize {
    let mut end = from;
    while end < s.len() && end - from < max && ok(s[end]) {
        end += 1;
    }
    end
}

fn find(s: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    s.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| from + p)
}

/// `end`, or where a PEM header found in `s[from..]` starts if it starts at or before `end`. A
/// run that takes `-----BEGIN` (all token bytes) ends there, so `pem_block` sees the whole block
/// next instead of a body left behind its header. `+ 11` finds a header that a capped run cut.
fn before_pem(s: &[u8], from: usize, end: usize) -> usize {
    find(&s[..s.len().min(end + 11)], from, b"-----BEGIN ").unwrap_or(end)
}

/// A PEM private key block starting at `i`, to its END line (or the text's end).
fn pem_block(s: &[u8], i: usize) -> Option<usize> {
    if !s[i..].starts_with(b"-----BEGIN ") {
        return None;
    }
    let header_end = find(s, i + 11, b"-----").filter(|e| e - i < 80)?;
    find(&s[..header_end], i, b"PRIVATE KEY")?;
    Some(match find(s, header_end + 5, b"-----END ") {
        Some(end) => find(s, end + 9, b"-----").map_or(s.len(), |e| e + 5),
        None => s.len(),
    })
}

fn prefixed_token(s: &[u8], i: usize) -> Option<usize> {
    TOKEN_PREFIXES.iter().find_map(|p| {
        let body = i + p.len();
        if !s[i..].starts_with(p.as_bytes()) {
            return None;
        }
        let end = before_pem(s, body, run_of(s, body, MAX_VALUE, is_token_byte));
        (end - body >= TOKEN_MIN_BODY && s[body..end].iter().any(u8::is_ascii_digit)).then_some(end)
    })
}

/// `eyJ…`.`…`.`…`: a JSON Web Token.
fn jwt(s: &[u8], i: usize) -> Option<usize> {
    if !s[i..].starts_with(b"eyJ") {
        return None;
    }
    let mut end = i;
    for part in 0..3 {
        if part > 0 {
            if s.get(end) != Some(&b'.') {
                return None;
            }
            end += 1;
        }
        let mut next = run_of(s, end, MAX_VALUE, is_token_byte);
        if part == 2 {
            next = before_pem(s, end, next);
        }
        if next - end < 8 {
            return None;
        }
        end = next;
    }
    Some(end)
}

/// `Bearer <token>`: the word kept, the token redacted.
fn bearer(s: &[u8], i: usize) -> Option<(usize, String)> {
    let word = s.get(i..i + 7)?;
    if !word.eq_ignore_ascii_case(b"bearer ") {
        return None;
    }
    let end = run_of(s, i + 7, MAX_VALUE, |b| is_token_byte(b) || b"._~+/=".contains(&b));
    let end = before_pem(s, i + 7, end);
    (end - (i + 7) >= TOKEN_MIN_BODY).then(|| (end, format!("{}{REDACTED}", String::from_utf8_lossy(word))))
}

/// `NAME=value` where NAME names a secret, e.g. `DB_PASSWORD=hunter2!`. A value
/// that is a variable (`$TOKEN`), a plain number (`max_tokens=4096`) or only
/// letters (a name, not a secret) is left alone.
fn assignment(s: &[u8], i: usize) -> Option<(usize, String)> {
    let (start, end) = secret_value(s, assignment_name(s, i)? + 1)?;
    Some((end, format!("{}{REDACTED}", String::from_utf8_lossy(&s[i..start]))))
}

/// Where the secret `NAME` of an assignment at `i` ends, at its `=`.
fn assignment_name(s: &[u8], i: usize) -> Option<usize> {
    let name_end = run_of(s, i, MAX_NAME + 1, |b| b.is_ascii_alphanumeric() || b == b'_');
    if name_end == i || name_end - i > MAX_NAME || s.get(name_end) != Some(&b'=') {
        return None;
    }
    let name = String::from_utf8_lossy(&s[i..name_end]).to_ascii_uppercase();
    SECRET_NAMES.iter().any(|n| name.contains(n)).then_some(name_end)
}

/// `--api-key=…`, `-password=…` or `--token …`: a command-line flag whose name, with `-` read
/// as `_`, names a secret. The flag is kept; its value follows `assignment`'s rules, so
/// `--max-tokens 4096` or `--token $GH_TOKEN` stay.
fn flag(s: &[u8], i: usize) -> Option<(usize, String)> {
    let start = flag_value(s, i)?;
    // A flag in a Markdown code span ends at the closing backtick, which stays.
    let stop = find(&s[..s.len().min(start + MAX_VALUE + 2)], start, b"`").unwrap_or(s.len());
    let (start, end) = secret_value(&s[..stop], start)?;
    // Prose puts a sentence mark after the flag (`use the --token option.`): the skip rules
    // judge the value without it, and it stays visible.
    let end = start + s[start..end].iter().rposition(|b| !b".,:;)]}*".contains(b))? + 1;
    let value = &s[start..end];
    if value.iter().all(u8::is_ascii_digit) || value.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    Some((end, format!("{}{REDACTED}", String::from_utf8_lossy(&s[i..start]))))
}

/// Where the value of a secret flag at `i` starts: after its `=`, or after the spaces of `--token value`.
fn flag_value(s: &[u8], i: usize) -> Option<usize> {
    // Three or more dashes are a PEM line or a rule, not a flag.
    let dashes = run_of(s, i, 3, |b| b == b'-') - i;
    let name_start = i + dashes;
    if !(1..=2).contains(&dashes) || !s.get(name_start).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    let name_end = run_of(s, name_start, MAX_NAME + 1, is_token_byte);
    if name_end - name_start > MAX_NAME {
        return None;
    }
    let name = String::from_utf8_lossy(&s[name_start..name_end]).to_ascii_uppercase().replace('-', "_");
    if !SECRET_NAMES.iter().any(|n| name.contains(n)) {
        return None;
    }
    // `--token value` (spaces or tabs, never a newline: that is prose or the next command), but
    // not `--token --verbose`, `--password-stdin < file` or `--token (see docs)`. `-p value`
    // never gets here: no secret name is one letter.
    let gap_end = run_of(s, name_end, 8, |b| b == b' ' || b == b'\t');
    match s.get(name_end) {
        Some(b'=') => Some(name_end + 1),
        Some(b' ' | b'\t')
            if !matches!(s.get(gap_end), None | Some(b'-' | b'<' | b'>' | b'|' | b'&' | b';' | b'(')) =>
        {
            Some(gap_end)
        }
        _ => None,
    }
}

/// The secret value starting at `start` (bare, quoted or JSON-escaped quoted) as
/// `(value_start, value_end)`, or `None` when it is empty, a variable (`$TOKEN`), a plain
/// number or only letters. A quoted value runs to its closing quote on the line, spaces included.
fn secret_value(s: &[u8], mut start: usize) -> Option<(usize, usize)> {
    let is_quote = |b: Option<&u8>| matches!(b, Some(b'"' | b'\''));
    // JSON-escaped text quotes a value as `\"…\"`: without this the value is only the `\`,
    // and the `\` of the closing `\"` is not part of the value either.
    let escaped = s.get(start) == Some(&b'\\') && is_quote(s.get(start + 1));
    let quoted = !escaped && is_quote(s.get(start));
    let open = start;
    if escaped {
        start += 2;
    } else if quoted {
        start += 1;
    }
    let close = (escaped || quoted).then(|| closing_quote(s, start, &s[open..start])).flatten();
    let mut end = close.unwrap_or_else(|| {
        let run = run_of(s, start, MAX_VALUE, |b| !b.is_ascii_whitespace() && b != b'"' && b != b'\'');
        bare_end(s, start, run)
    });
    // An odd run of `\` before a quote, or before a token byte where the run was cut (`\nPASSWORD=`
    // or `\n--token` above, or the length cap), ends in an escape; an even run is escaped `\`s.
    let slashes = s[start..end].iter().rev().take_while(|b| **b == b'\\').count();
    if slashes % 2 == 1 && (is_quote(s.get(end)) || s.get(end).is_some_and(|b| is_token_byte(*b))) {
        end -= 1;
    }
    let end = before_pem(s, start, end);
    let value = &s[start..end];
    if value.is_empty()
        || value[0] == b'$'
        || value.iter().all(u8::is_ascii_digit)
        || value.iter().all(u8::is_ascii_alphabetic)
        // `"set TOKEN=","n":1`: a `"` before only JSON punctuation ended the JSON string.
        || (start > open && s[start - 1] == b'"' && value.iter().all(|b| b",}] \t".contains(b)))
    {
        return None;
    }
    Some((start, end))
}

/// `scheme://user:password@host`: the user info redacted.
fn url_credentials(s: &[u8], i: usize) -> Option<(usize, String)> {
    if !s[i..].starts_with(b"://") {
        return None;
    }
    let from = i + 3;
    let end = run_of(s, from, MAX_AUTHORITY, |b| !b.is_ascii_whitespace() && !b"/\"'<>".contains(&b));
    let at = s[from..end].iter().rposition(|b| *b == b'@')? + from;
    s[from..at].contains(&b':').then(|| (at, format!("://{REDACTED}")))
}

/// `text` with the credentials it shows replaced by `[redacted]`: known key
/// prefixes, JWTs, bearer tokens, PEM private keys, passwords in URLs,
/// secret-named `NAME=value` assignments and command-line flags. Bare
/// high-entropy strings are kept: they are mostly hashes and ids, which a
/// reader of the transcript needs.
pub fn redact(text: &str) -> String {
    let s = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        // A PEM header is tried at every byte: keys follow `-----` or a JSON `\n` escape.
        let hit = url_credentials(s, i)
            .or_else(|| pem_block(s, i).map(|end| (end, "[redacted private key]".to_string())))
            .or_else(|| {
                if i > 0 && !starts_word(s, i) {
                    return None;
                }
                let (end, replacement) = prefixed_token(s, i)
                    .or_else(|| jwt(s, i))
                    .map(|end| (end, REDACTED.to_string()))
                    .or_else(|| bearer(s, i))
                    .or_else(|| assignment(s, i))
                    .or_else(|| flag(s, i))?;
                Some((past_inner_hit(s, i, end), replacement))
            });
        match hit {
            Some((end, replacement)) => {
                out.extend_from_slice(replacement.as_bytes());
                i = end;
            }
            None => {
                out.push(s[i]);
                i += 1;
            }
        }
    }
    // Every cut falls on an ASCII byte, so the bytes are still UTF-8.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Post-compaction summary the engine injects as a user message.
const COMPACT_PRELUDE: &str = "This session is being continued from a previous conversation";

enum Piece {
    Prompt(String),
    Reply(String),
    /// A `_puppeteer_turn_cut` record: the turn above ended early.
    Cut,
}

fn texts(content: Option<&Value>) -> (Vec<&str>, usize, bool) {
    let (mut texts, mut images, mut tool) = (Vec::new(), 0, false);
    match content {
        Some(Value::String(s)) => texts.push(s.as_str()),
        Some(Value::Array(blocks)) => {
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => texts.extend(b.get("text").and_then(Value::as_str)),
                    Some("image") => images += 1,
                    Some("tool_result") => tool = true,
                    _ => {}
                }
            }
        }
        _ => {}
    }
    (texts.into_iter().map(str::trim).filter(|t| !t.is_empty()).collect(), images, tool)
}

/// What one log record adds to the transcript: a prompt the user sent, or
/// reply text of the main conversation (a subagent's is part of its tool call).
fn piece(v: &Value) -> Option<Piece> {
    if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
        return None;
    }
    let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    match v.get("type").and_then(Value::as_str)? {
        "user" => {
            if flag("isCompactSummary") || flag("isMeta") || flag("isSynthetic") || v.get("note").is_some() {
                return None;
            }
            let (parts, images, tool) = texts(v.pointer("/message/content"));
            let text = parts.join("\n\n");
            if tool
                || text.starts_with(COMPACT_PRELUDE)
                || text.contains("<command-name>")
                || text.contains("<local-command-")
            {
                return None;
            }
            let mut lines: Vec<String> = Vec::new();
            if !text.is_empty() {
                lines.push(text);
            }
            lines.extend(std::iter::repeat_n("_[image]_".to_string(), images));
            (!lines.is_empty()).then(|| Piece::Prompt(lines.join("\n\n")))
        }
        "assistant" => {
            let (parts, _, _) = texts(v.pointer("/message/content"));
            (!parts.is_empty()).then(|| Piece::Reply(parts.join("\n\n")))
        }
        super::turn_cut::MARKER => Some(Piece::Cut),
        _ => None,
    }
}

pub struct Header<'a> {
    pub title: &'a str,
    pub project: &'a str,
    pub engine: &'a str,
    pub run_id: &'a str,
    pub exported_at: &'a str,
}

/// The transcript of `log` (JSON records, one per line) as Markdown: a header,
/// then one `## Turn n` section per prompt with the prompt under **You** and
/// the replies to it under **Assistant**. Everything is redacted.
pub fn to_markdown(log: impl BufRead, header: &Header) -> std::io::Result<String> {
    let mut out = format!(
        "# {}\n\n- Project: {}\n- Engine: {}\n- Session: {}\n- Exported: {}\n",
        redact(header.title),
        header.project,
        header.engine,
        header.run_id,
        header.exported_at
    );
    let mut turn = 0;
    let mut replied = false;
    for line in log.split(b'\n') {
        let line = line?;
        if line.first() != Some(&b'{') {
            continue;
        }
        let Some(piece) = serde_json::from_slice::<Value>(&line).ok().as_ref().and_then(piece) else {
            continue;
        };
        match piece {
            Piece::Prompt(text) => {
                turn += 1;
                replied = false;
                out.push_str(&format!("\n## Turn {turn}\n\n**You**\n\n{}\n", redact(&text)));
            }
            Piece::Cut => {
                if turn > 0 {
                    out.push_str("\n_(Stopped mid-turn)_\n");
                }
            }
            Piece::Reply(text) => {
                if turn == 0 {
                    // Replies before any prompt (a session continued from elsewhere).
                    turn = 1;
                    out.push_str("\n## Turn 1\n");
                }
                if !replied {
                    out.push_str("\n**Assistant**\n");
                    replied = true;
                }
                out.push_str(&format!("\n{}\n", redact(&text)));
            }
        }
    }
    if turn == 0 {
        out.push_str("\n_No messages._\n");
    }
    Ok(out)
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(data)
}

/// The file the transcript of `run_id`, exported at `now`, is written to.
pub(crate) fn export_path(project_path: &str, run_id: &str, now: chrono::DateTime<chrono::Utc>) -> PathBuf {
    let short: String = run_id.chars().take(8).collect();
    let name = format!("transcript-{short}-{}.md", now.format("%Y%m%d-%H%M%S"));
    crate::data_root::get().exports_dir(project_path).join(name)
}

/// Write the run's transcript to [`export_path`] and return the file's path.
#[tauri::command]
pub async fn export_run_transcript(db: State<'_, Db>, run_id: String) -> Result<String, String> {
    let (title, engine, project_name, project_path): (Option<String>, String, String, String) = sqlx::query_as(
        "SELECT r.title, r.engine, p.name, p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(&run_id)
    .fetch_one(db.inner())
    .await
    .map_err(|e| e.to_string())?;
    let row = crate::commands::runs::fetch_run_log_row(db.inner(), &run_id).await?;
    let Some((_, log)) = crate::commands::runs::resolve_log_source(&row, &run_id) else {
        return Err("no_log".into());
    };
    let now = chrono::Utc::now();
    let path = export_path(&project_path, &run_id, now);
    let exported_at = now.to_rfc3339();
    let written = path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = std::fs::File::open(&log).map_err(|e| e.to_string())?;
        let header = Header {
            title: title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or("Session"),
            project: &project_name,
            engine: &engine,
            run_id: &run_id,
            exported_at: &exported_at,
        };
        let markdown = to_markdown(std::io::BufReader::new(file), &header).map_err(|e| e.to_string())?;
        if let Some(dir) = written.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        write_private(&written, markdown.as_bytes()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    tracing::info!(event = "run_transcript_exported", path = %path.display());
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
#[path = "transcript_redact_tests.rs"]
mod redact_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(records: &[Value]) -> String {
        let mut out = String::from("[stderr] starting\n");
        for r in records {
            out.push_str(&r.to_string());
            out.push('\n');
        }
        out
    }

    fn header() -> Header<'static> {
        Header { title: "Fix login", project: "web", engine: "claude", run_id: "r-1", exported_at: "2026-11-08T00:00:00+00:00" }
    }

    fn assistant(content: Value) -> Value {
        json!({ "type": "assistant", "uuid": "a", "parent_tool_use_id": null, "message": { "role": "assistant", "content": content } })
    }

    #[test]
    fn the_export_is_one_section_per_prompt_with_its_replies() {
        let text = log(&[
            json!({ "type": "system", "subtype": "init", "session_id": "s", "cwd": "/home/me/web" }),
            json!({ "type": "user", "message": { "role": "user", "content": "Why does login fail?" }, "turn": 1 }),
            assistant(json!([{ "type": "thinking", "thinking": "hmm" }, { "type": "text", "text": "Let me look." }])),
            assistant(json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "cat .env" } }])),
            json!({ "type": "user", "parent_tool_use_id": null, "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "DB_PASSWORD=hunter2!" } ] } }),
            json!({ "type": "assistant", "parent_tool_use_id": "t9", "message": { "content": [{ "type": "text", "text": "subagent says" }] } }),
            assistant(json!([{ "type": "text", "text": "The cookie expired." }])),
            json!({ "type": "result", "subtype": "success", "result": "The cookie expired." }),
            json!({ "type": "user", "message": { "role": "user", "content": [
                { "type": "text", "text": "And this?" },
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } } ] } }),
            json!({ "type": "user", "isCompactSummary": true, "message": { "content": "This session is being continued from a previous conversation…" } }),
            assistant(json!([{ "type": "text", "text": "A screenshot of the form." }])),
        ]);
        let md = to_markdown(text.as_bytes(), &header()).unwrap();
        assert_eq!(
            md,
            "# Fix login\n\n- Project: web\n- Engine: claude\n- Session: r-1\n- Exported: 2026-11-08T00:00:00+00:00\n\
             \n## Turn 1\n\n**You**\n\nWhy does login fail?\n\
             \n**Assistant**\n\nLet me look.\n\nThe cookie expired.\n\
             \n## Turn 2\n\n**You**\n\nAnd this?\n\n_[image]_\n\
             \n**Assistant**\n\nA screenshot of the form.\n"
        );
    }

    #[test]
    fn a_cut_turn_gets_one_line() {
        let md = to_markdown(
            log(&[
                json!({ "type": "user", "message": { "role": "user", "content": "go" } }),
                assistant(json!([{ "type": "text", "text": "Starting" }])),
                json!({ "type": "_puppeteer_turn_cut", "reason": "user", "at": "2026-11-16T10:52:03Z" }),
            ])
            .as_bytes(),
            &header(),
        )
        .unwrap();
        assert!(md.ends_with("Starting\n\n_(Stopped mid-turn)_\n"), "{md}");
    }

    #[test]
    fn an_empty_log_says_so_and_replies_before_any_prompt_get_a_turn() {
        let md = to_markdown("".as_bytes(), &header()).unwrap();
        assert!(md.ends_with("\n_No messages._\n"), "{md}");
        let md = to_markdown(log(&[assistant(json!([{ "type": "text", "text": "hi" }]))]).as_bytes(), &header()).unwrap();
        assert!(md.ends_with("\n## Turn 1\n\n**Assistant**\n\nhi\n"), "{md}");
    }

    #[test]
    fn prompts_and_replies_are_redacted() {
        let text = log(&[
            json!({ "type": "user", "message": { "content": "use ghp_abcdefghijklmnopqrstuvwxyz0123456789 please" } }),
            assistant(json!([{ "type": "text", "text": "Set OPENAI_API_KEY=sk-proj-AbC123dEf456GhI789jKl0" }])),
        ]);
        let md = to_markdown(text.as_bytes(), &header()).unwrap();
        assert!(md.contains("use [redacted] please"), "{md}");
        assert!(md.contains("Set OPENAI_API_KEY=[redacted]"), "{md}");
        assert!(!md.contains("ghp_") && !md.contains("sk-proj"), "{md}");
    }

    #[test]
    fn redact_hides_credentials_by_shape() {
        let cases = [
            ("key sk-ant-api03-AbCdEf0123456789xyz end", "key [redacted] end"),
            ("AKIAIOSFODNN7EXAMPLE1", "[redacted]"),
            ("xoxb-1234567890-abcdefghijkl", "[redacted]"),
            ("glpat-abcdefgh12345678wxyz", "[redacted]"),
            ("AIzaSyA1234567890abcdefghijklmnopqrstu", "[redacted]"),
            ("Authorization: Bearer abc.def-1234567890XYZ", "Authorization: Bearer [redacted]"),
            ("t=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U", "t=[redacted]"),
            ("git clone https://me:s3cret@github.com/a/b", "git clone https://[redacted]@github.com/a/b"),
            ("export DB_PASSWORD=\"hunter2!\" && go", "export DB_PASSWORD=\"[redacted]\" && go"),
            (
                "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH PRIVATE KEY-----\nafter",
                "[redacted private key]\nafter",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn redact_hides_a_key_glued_to_the_text_before_it() {
        let cases = [
            (
                "{\"tls\":\"-----BEGIN CERTIFICATE-----\\nMIIC\\n-----END CERTIFICATE-----\\n\
                 -----BEGIN PRIVATE KEY-----\\nMIIEsecret\\n-----END PRIVATE KEY-----\\n\"}",
                "{\"tls\":\"-----BEGIN CERTIFICATE-----\\nMIIC\\n-----END CERTIFICATE-----\\n\
                 [redacted private key]\\n\"}",
            ),
            (
                "-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE----------BEGIN RSA PRIVATE KEY-----\n\
                 MIIEsecret\n-----END RSA PRIVATE KEY-----\nafter",
                "-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----[redacted private key]\nafter",
            ),
            (
                "-----BEGIN PRIVATE KEY-----a1-----END PRIVATE KEY----------BEGIN PRIVATE KEY-----b2\
                 -----END PRIVATE KEY----------BEGIN PRIVATE KEY-----c3-----END PRIVATE KEY-----",
                "[redacted private key][redacted private key][redacted private key]",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn redact_hides_a_key_inside_an_assignment_or_after_a_token() {
        // A token run capped at MAX_VALUE in the middle of the header.
        let long_token = format!("sk-{}-----BEGIN PRIVATE KEY-----\nMIIEsecret\n-----END PRIVATE KEY-----", "a1".repeat(2046));
        let cases = [
            (
                "PRIVATE_KEY=\"-----BEGIN RSA PRIVATE KEY-----\\nMIIEsecret\\n-----END RSA PRIVATE KEY-----\"",
                "PRIVATE_KEY=\"[redacted private key]\"",
            ),
            (
                "PRIVATE_KEY=-----BEGIN PRIVATE KEY-----\nMIIEsecret\n-----END PRIVATE KEY-----\nafter",
                "PRIVATE_KEY=[redacted private key]\nafter",
            ),
            (
                "sk-ant-api03-AbCdEf0123456789-----BEGIN PRIVATE KEY-----\nMIIEsecret\n-----END PRIVATE KEY-----\nafter",
                "[redacted][redacted private key]\nafter",
            ),
            (
                "PRIVATE_KEY=\"\\n-----BEGIN RSA PRIVATE KEY-----\\nMIIEsecret\\n-----END RSA PRIVATE KEY-----\"",
                "PRIVATE_KEY=\"[redacted][redacted private key]\"",
            ),
            (
                "PRIVATE_KEY=abc123-----BEGIN PRIVATE KEY-----\nMIIEsecret\n-----END PRIVATE KEY-----\nafter",
                "PRIVATE_KEY=[redacted][redacted private key]\nafter",
            ),
            (long_token.as_str(), "[redacted][redacted private key]"),
            (
                "Authorization: Bearer abcdef0123456789-----BEGIN PRIVATE KEY-----\nMIIEsecret\n-----END PRIVATE KEY-----",
                "Authorization: Bearer [redacted][redacted private key]",
            ),
            (
                "t=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVm-----BEGIN PRIVATE KEY-----\n\
                 MIIEsecret\n-----END PRIVATE KEY-----",
                "t=[redacted][redacted private key]",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn redact_reads_a_json_escaped_quoted_value() {
        let cases = [
            ("DB_PASSWORD=\\\"hunter2!\\\"", "DB_PASSWORD=\\\"[redacted]\\\""),
            ("API_KEY=\\'abc123xyz\\' next", "API_KEY=\\'[redacted]\\' next"),
            (
                "{\"cmd\":\"export DB_PASSWORD=\\\"hunter2!\\\" && go\"}",
                "{\"cmd\":\"export DB_PASSWORD=\\\"[redacted]\\\" && go\"}",
            ),
            (
                "PRIVATE_KEY=\\\"-----BEGIN RSA PRIVATE KEY-----\\nMIIEsecret\\n-----END RSA PRIVATE KEY-----\\\"",
                "PRIVATE_KEY=\\\"[redacted private key]\\\"",
            ),
            ("PASSWORD=\\\"$DB_PASSWORD\\\"", "PASSWORD=\\\"$DB_PASSWORD\\\""),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn redact_keeps_what_only_looks_like_a_secret() {
        for text in [
            "commit 3f2a9c1b7d4e5f60718293a4b5c6d7e8f9012345 fixed it",
            "set max_tokens=4096 and PASSWORD=$DB_PASSWORD",
            "the token=placeholder stays, so does task-runner-version-2",
            "https://github.com/a/b and user@example.com",
            "sk-short1 and ghp_tooShort1",
            "Mật khẩu: không có ở đây — ghi chú tiếng Việt",
            "-----BEGIN PUBLIC KEY-----\nMFkw\n-----END PUBLIC KEY-----",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn redact_hides_a_secret_passed_as_a_flag() {
        let cases = [
            ("run --api-key=abc123XYZ now", "run --api-key=[redacted] now"),
            ("gh --token abc123XYZ", "gh --token [redacted]"),
            ("-password=hunter2!", "-password=[redacted]"),
            ("{\"args\":[\"--api-key=abc123XYZ\"]}", "{\"args\":[\"--api-key=[redacted]\"]}"),
            ("--client-secret \"s3cret!\"", "--client-secret \"[redacted]\""),
            ("--API_KEY=abc123", "--API_KEY=[redacted]"),
            // A path is hidden too: base64 secrets hold `/`, and `TOKEN_FILE=path/x` is hidden already.
            ("--token-file path/to/file", "--token-file [redacted]"),
            ("--token abc123XYZ.", "--token [redacted]."),
            ("consul acl -token abc123XYZ", "consul acl -token [redacted]"),
            ("vault -password hunter2!", "vault -password [redacted]"),
            ("--token  abc123XYZ", "--token  [redacted]"),
            ("--token\tabc123XYZ", "--token\t[redacted]"),
            ("--token 'abc123XYZ'", "--token '[redacted]'"),
            ("{\"cmd\":\"gh --token \\\"abc123XYZ\\\"\"}", "{\"cmd\":\"gh --token \\\"[redacted]\\\"\"}"),
            ("{\"cmd\":\"echo x\\n--token=abc123XYZ\"}", "{\"cmd\":\"echo x\\n--token=[redacted]\"}"),
            ("Run `gh --token abc123XYZ` now", "Run `gh --token [redacted]` now"),
            ("**--token abc123XYZ**", "**--token [redacted]**"),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn redact_keeps_flags_that_hold_no_secret() {
        for text in [
            "--max-tokens 4096",
            "--max-tokens=4096",
            "--token $GH_TOKEN",
            "--api-key=placeholder",
            "gh auth --token --verbose",
            "docker login --password-stdin < pw.txt",
            "pass the --token flag",
            "use `--token`: see docs",
            "-p abc123",
            "--token\nabc123",
            "Run `claude --max-tokens 4096` now",
            "use the --token option.",
            "--token (see docs)",
            "**--max-tokens 4096** is enough",
        ] {
            assert_eq!(redact(text), text);
        }
    }
}
