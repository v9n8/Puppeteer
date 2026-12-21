//! Which lines of a native Claude transcript a mirrored log keeps, and in what shape
//! (`sessions::parse_transcript`).
//!
//! A slash command typed in the `claude` CLI is written as a `<command-name>` wrapper,
//! its output as `<local-command-stdout>` (a user line, or a `system` line of subtype
//! `local_command`), and a skill command's body as an `isMeta` user line. They are kept
//! as written: the renderer (`streamUserMessage.ts`) draws the wrapper as the prompt
//! `/name args`, the way a command sent from Puppeteer is logged, so it opens a turn,
//! and the output as a mark and the body as a skill chip. Also kept: bash mode
//! (`<bash-input>`, then `<bash-stdout>` / `<bash-stderr>`) and memory input
//! (`<user-memory-input>`) lines, drawn as `!` / `#` marks. Dropped: the
//! `<local-command-caveat>` line meant for the model, and every other `isMeta` line
//! (`<system-reminder>`, notes to the model), which the user never saw in the CLI either.

use serde_json::{json, Map, Value};

use crate::runs::turn_marks;

const SKILL_BODY_PREFIX: &str = "Base directory for this skill:";
const COMPACT_COMMAND: &str = "<command-name>/compact</command-name>";

/// What the mirror does with one main-chain `user` line.
pub(crate) enum UserLine {
    /// A prompt, a tool result: logged, and may name the session.
    Prompt,
    /// A command wrapper or its output, normalised: logged, never the first message.
    Command(String),
    /// A skill body: logged with its `isMeta` flag, never the first message.
    SkillBody,
    /// A bash-mode command (`! ls`): logged as written, since it may carry pasted
    /// images, never the first message.
    ShellInput,
    Skip,
}

pub(crate) fn classify_user(v: &Value, text: Option<&str>) -> UserLine {
    let head = text.map(str::trim_start).unwrap_or("");
    if v.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return if head.starts_with(SKILL_BODY_PREFIX) { UserLine::SkillBody } else { UserLine::Skip };
    }
    if head.starts_with("<local-command-caveat>") {
        return UserLine::Skip;
    }
    if head.starts_with("<command-name>") || head.starts_with("<command-message>") || head.starts_with("<local-command-") {
        return UserLine::Command(command_text(head));
    }
    if head.starts_with("<bash-input>") {
        return UserLine::ShellInput;
    }
    if head.starts_with("<bash-std") || head.starts_with("<user-memory-input>") {
        return UserLine::Command(command_text(head));
    }
    UserLine::Prompt
}

/// The command text of a main-chain `system` / `local_command` line (newer CLIs write a
/// command and its output this way), normalised like a user wrapper line.
pub(crate) fn local_command(v: &Value) -> Option<String> {
    if v.get("subtype").and_then(Value::as_str) != Some("local_command")
        || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    Some(command_text(v.get("content")?.as_str()?.trim_start()))
}

/// Terminal colour codes removed, and stderr renamed to stdout: the renderer folds only
/// `<local-command-stdout>` into its command, and an error is still the command's output.
fn command_text(text: &str) -> String {
    crate::procs::dev_servers::strip_ansi(text)
        .replace("<local-command-stderr>", "<local-command-stdout>")
        .replace("</local-command-stderr>", "</local-command-stdout>")
}

/// The instructions of a plain `/compact` prompt (empty when none), or `None` for any
/// other prompt (`/compactor` included).
fn compact_args(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/compact")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The trimmed `<command-args>` of a command wrapper (empty when absent).
fn wrapper_args(text: &str) -> &str {
    text.split_once("<command-args>")
        .and_then(|(_, rest)| rest.split_once("</command-args>"))
        .map_or("", |(args, _)| args.trim())
}

/// What the transcript shows of a slash-command message: the prompt `/name args`
/// as `streamUserMessage.ts` writes it (so the text on screen finds it), any
/// other text, then the stdout. The model's caveat and `<command-message>` go.
pub(crate) fn shown_command_text(text: &str) -> String {
    let inner = |tag: &str| {
        let open = format!("<{tag}>");
        let start = text.find(&open)? + open.len();
        Some(text[start..start + text[start..].find(&format!("</{tag}>"))?].trim())
    };
    let mut rest = text.to_string();
    for tag in ["local-command-caveat", "command-message", "command-name", "command-args", "local-command-stdout"] {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        while let Some(at) = rest.find(&open) {
            let Some(len) = rest[at..].find(&close) else { break };
            rest.replace_range(at..at + len + close.len(), "");
        }
    }
    let prompt = inner("command-name").map(|n| format!("{n} {}", inner("command-args").unwrap_or("")));
    let parts = [prompt.as_deref().unwrap_or(""), rest.as_str(), inner("local-command-stdout").unwrap_or("")];
    parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n")
}

/// The prompt time (`at`, see `runs::turn_marks`) of a mirrored user line: when
/// the transcript says it was written.
fn stamp_prompt_time(out: &mut Value, v: &Value) {
    if let Some(at) = turn_marks::timestamp_ms(v) {
        out["at"] = json!(at);
    }
}

/// The mirrored stream-json log being built.
#[derive(Default)]
pub(crate) struct MirrorLog {
    pub log: String,
    /// Where a plain `/compact` prompt starts in `log` and its instructions, until the next
    /// exchange. The CLI writes `/compact` both as that prompt and, after the summary, as a
    /// command wrapper with its output; the wrapper replaces the prompt so the command
    /// shows once.
    plain_compact: Option<(usize, String)>,
}

impl MirrorLog {
    /// Log a user / assistant line, keeping the top-level flags the renderer reads.
    pub(crate) fn push(&mut self, v: &Value, kind: &str, msg: &Value, text: Option<&str>) {
        let mut out = Map::new();
        out.insert("type".into(), json!(kind));
        out.insert("message".into(), msg.clone());
        let mut flagged = false;
        for flag in ["isMeta", "isCompactSummary"] {
            if v.get(flag).and_then(Value::as_bool) == Some(true) {
                out.insert(flag.into(), json!(true));
                flagged = true;
            }
        }
        if !flagged {
            let args = if kind == "user" { text.and_then(compact_args) } else { None };
            self.plain_compact = args.map(|a| (self.log.len(), a.to_string()));
        }
        let mut out = Value::Object(out);
        if kind == "user" {
            stamp_prompt_time(&mut out, v);
        }
        self.write(&out);
    }

    /// Log a command wrapper or output (from the transcript line `v`) as the
    /// user line the renderer expects.
    pub(crate) fn push_command(&mut self, text: &str, v: &Value) {
        if text.contains(COMPACT_COMMAND) {
            let args = wrapper_args(text);
            if let Some((start, _)) = self.plain_compact.take_if(|(_, plain)| *plain == args) {
                let end = self.log[start..].find('\n').map_or(self.log.len(), |n| start + n + 1);
                self.log.replace_range(start..end, "");
            }
        }
        let mut out = json!({ "type": "user", "message": { "role": "user", "content": text } });
        stamp_prompt_time(&mut out, v);
        self.write(&out);
    }

    /// Log a main-thread `system/turn_duration` line as the answer's end mark
    /// (`runs::turn_marks`): a mirrored log has no `result`, so the mark
    /// carries the transcript's own duration. A line without an integer
    /// duration or a readable `timestamp` logs nothing: no time is guessed.
    pub(crate) fn push_turn_end(&mut self, v: &Value) {
        if v.get("subtype").and_then(Value::as_str) != Some("turn_duration") || v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let (Some(duration), Some(at)) = (v.get("durationMs").and_then(Value::as_i64), turn_marks::timestamp_ms(v)) else { return };
        self.write(&turn_marks::turn_end(at, Some(duration)));
    }

    fn write(&mut self, v: &Value) {
        self.log.push_str(&serde_json::to_string(v).unwrap_or_default());
        self.log.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use crate::commands::sessions::parse_transcript;
    use serde_json::{json, Value};

    fn line(v: Value) -> String {
        format!("{v}\n")
    }

    fn user(content: Value) -> String {
        line(json!({"type": "user", "cwd": "/proj", "isSidechain": false, "message": {"role": "user", "content": content}}))
    }

    fn meta(content: Value) -> String {
        line(json!({"type": "user", "isMeta": true, "cwd": "/proj", "isSidechain": false, "message": {"role": "user", "content": content}}))
    }

    fn caveat() -> String {
        meta(json!("<local-command-caveat>The command below was run directly in Claude Code, not sent to you as a request, and its output goes straight to the user. It's recorded here as context for later messages.</local-command-caveat>"))
    }

    fn system_output(content: &str) -> String {
        line(json!({"type": "system", "subtype": "local_command", "content": content, "isMeta": false, "cwd": "/proj", "isSidechain": false, "level": "info"}))
    }

    fn reply(text: &str) -> String {
        line(json!({"type": "assistant", "cwd": "/proj", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}))
    }

    /// The parsed log, one JSON value per line.
    fn mirror(transcript: &str) -> (Vec<Value>, String) {
        let file = std::env::temp_dir().join(format!("puppeteer-transcript-lines-{}.jsonl", uuid::Uuid::new_v4()));
        std::fs::write(&file, transcript).unwrap();
        let parsed = parse_transcript(&file, "/proj").expect("a session");
        let _ = std::fs::remove_file(&file);
        let lines = parsed.log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (lines, parsed.title)
    }

    fn text_of(v: &Value) -> String {
        match &v["message"]["content"] {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks[0]["text"].as_str().unwrap_or("").to_string(),
            _ => String::new(),
        }
    }

    #[test]
    fn a_skill_command_keeps_its_wrapper_and_its_skill_body_in_place() {
        let transcript = caveat()
            + &user(json!("<command-name>/clear</command-name>\n            <command-message>clear</command-message>\n            <command-args></command-args>"))
            + &system_output("<local-command-stdout></local-command-stdout>")
            + &user(json!("<command-message>dev</command-message>\n<command-name>/dev</command-name>\n<command-args>#62</command-args>"))
            + &meta(json!([{"type": "text", "text": "Base directory for this skill: /home/u/.claude/skills/dev\n\n# /dev\n\nImplement the plan."}]))
            + &meta(json!("<system-reminder>\nThe task tools haven't been used recently.\n</system-reminder>"))
            + &reply("On it.");
        let (lines, title) = mirror(&transcript);
        let texts: Vec<String> = lines.iter().map(text_of).collect();
        assert_eq!(lines.len(), 5, "{texts:#?}");
        assert!(texts[0].contains("<command-name>/clear</command-name>"));
        assert_eq!(texts[1], "<local-command-stdout></local-command-stdout>");
        assert!(texts[2].contains("<command-name>/dev</command-name>") && texts[2].contains("<command-args>#62</command-args>"));
        // The skill body carries `isMeta`, which the renderer turns into a skill chip.
        assert!(texts[3].starts_with("Base directory for this skill:"));
        assert_eq!(lines[3]["isMeta"], json!(true));
        assert_eq!(lines[4]["type"], "assistant");
        // Neither the caveat nor a `<system-reminder>` is mirrored, and wrappers are not prompts.
        assert!(texts.iter().all(|t| !t.contains("local-command-caveat") && !t.contains("system-reminder")));
        assert!(lines[..3].iter().all(|l| l.get("isMeta").is_none()));
        assert_eq!(title, "/dev #62");
    }

    #[test]
    fn a_local_command_shows_with_its_output_in_both_encodings() {
        let transcript = user(json!("Hello"))
            + &reply("Hi")
            + &caveat()
            + &user(json!("<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>"))
            + &user(json!("<local-command-stdout>Set model to `Opus 5.5` for this session only</local-command-stdout>"))
            + &system_output("<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>")
            + &system_output("<local-command-stdout>Kept model as \u{1b}[1mOpus 5.5\u{1b}[22m</local-command-stdout>")
            + &system_output("<command-name>/btw</command-name>\n            <command-message>btw</command-message>\n            <command-args></command-args>")
            + &system_output("<local-command-stderr>Usage: /btw <your question></local-command-stderr>");
        let (lines, title) = mirror(&transcript);
        let texts: Vec<String> = lines.iter().map(text_of).collect();
        assert_eq!(lines.len(), 8, "{texts:#?}");
        assert!(lines.iter().all(|l| l["type"] == "user" || l["type"] == "assistant"));
        assert!(texts[2].contains("<command-name>/model</command-name>"));
        assert_eq!(texts[3], "<local-command-stdout>Set model to `Opus 5.5` for this session only</local-command-stdout>");
        assert!(texts[4].contains("<command-name>/model</command-name>"));
        // Terminal colour codes are not shown as text.
        assert_eq!(texts[5], "<local-command-stdout>Kept model as Opus 5.5</local-command-stdout>");
        // The renderer folds only stdout into a command: an error is shown the same way.
        assert_eq!(texts[7], "<local-command-stdout>Usage: /btw <your question></local-command-stdout>");
        assert_eq!(title, "Hello");
    }

    #[test]
    fn a_compact_shows_once_and_keeps_its_summary_flag() {
        let summary = "This session is being continued from a previous conversation that ran out of context.";
        let transcript = user(json!("Hello"))
            + &reply("Hi")
            + &user(json!("/compact"))
            + &line(json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "cwd": "/proj", "isSidechain": false, "level": "info"}))
            + &line(json!({"type": "user", "isCompactSummary": true, "isVisibleInTranscriptOnly": true, "cwd": "/proj", "isSidechain": false, "message": {"role": "user", "content": summary}}))
            + &caveat()
            + &user(json!("<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"))
            + &user(json!("<local-command-stdout>\u{1b}[2mCompacted (ctrl+o to see full summary)\u{1b}[22m\n\u{1b}[2mPostCompact [echo done] completed successfully\u{1b}[22m</local-command-stdout>"))
            + &user(json!("Next"))
            + &reply("Sure");
        let (lines, _) = mirror(&transcript);
        let texts: Vec<String> = lines.iter().map(text_of).collect();
        assert!(!texts.iter().any(|t| t.trim() == "/compact"), "{texts:#?}");
        assert_eq!(texts.iter().filter(|t| t.contains("<command-name>/compact</command-name>")).count(), 1);
        assert_eq!(lines.len(), 7, "{texts:#?}");
        assert_eq!(lines[2]["isCompactSummary"], json!(true));
        assert!(texts[3].contains("<command-name>/compact</command-name>"));
        assert_eq!(
            texts[4],
            "<local-command-stdout>Compacted (ctrl+o to see full summary)\nPostCompact [echo done] completed successfully</local-command-stdout>"
        );
    }

    #[test]
    fn bash_mode_and_memory_lines_are_kept_but_never_name_the_session() {
        let transcript = caveat()
            + &user(json!("<bash-input>ls</bash-input>"))
            + &user(json!("<bash-stdout>\u{1b}[34ma.txt\u{1b}[0m</bash-stdout><bash-stderr></bash-stderr>"))
            + &user(json!([
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
                {"type": "text", "text": "<bash-input>open shot.png</bash-input>"}
            ]))
            + &user(json!("<bash-stderr>Command failed: exit 1</bash-stderr>"))
            + &user(json!("<user-memory-input>Always use pnpm</user-memory-input>"))
            + &user(json!("Hello"))
            + &reply("Hi");
        let (lines, title) = mirror(&transcript);
        let texts: Vec<String> = lines.iter().map(text_of).collect();
        assert_eq!(lines.len(), 7, "{texts:#?}");
        assert_eq!(texts[0], "<bash-input>ls</bash-input>");
        // Terminal colour codes are not shown as text.
        assert_eq!(texts[1], "<bash-stdout>a.txt</bash-stdout><bash-stderr></bash-stderr>");
        // A command sent with a pasted image keeps the image.
        assert_eq!(lines[2]["message"]["content"][0]["type"], "image");
        assert_eq!(lines[2]["message"]["content"][1]["text"], "<bash-input>open shot.png</bash-input>");
        assert_eq!(texts[3], "<bash-stderr>Command failed: exit 1</bash-stderr>");
        assert_eq!(texts[4], "<user-memory-input>Always use pnpm</user-memory-input>");
        assert_eq!(title, "Hello");
    }

    #[test]
    fn a_compact_with_instructions_shows_once() {
        let transcript = user(json!("Hello"))
            + &reply("Hi")
            + &user(json!("/compact keep the API notes"))
            + &line(json!({"type": "user", "isCompactSummary": true, "cwd": "/proj", "isSidechain": false, "message": {"role": "user", "content": "Summary"}}))
            + &caveat()
            + &user(json!("<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args>keep the API notes</command-args>"))
            + &user(json!("<local-command-stdout>Compacted</local-command-stdout>"));
        let (lines, _) = mirror(&transcript);
        let texts: Vec<String> = lines.iter().map(text_of).collect();
        assert!(!texts.iter().any(|t| t.starts_with("/compact")), "{texts:#?}");
        assert_eq!(lines.len(), 5, "{texts:#?}");
        assert!(texts[3].contains("<command-args>keep the API notes</command-args>"));
    }

    #[test]
    fn a_prompt_that_only_starts_like_compact_stays() {
        let transcript = user(json!("Hello"))
            + &reply("Hi")
            + &user(json!("/compactor is a word"))
            + &caveat()
            + &user(json!("<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"));
        let (lines, _) = mirror(&transcript);
        assert_eq!(text_of(&lines[2]), "/compactor is a word");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn a_plain_compact_with_no_wrapper_after_it_stays() {
        let transcript = user(json!("Hello")) + &reply("Hi") + &user(json!("/compact")) + &reply("Nothing to compact");
        let (lines, _) = mirror(&transcript);
        assert_eq!(lines.len(), 4);
        assert_eq!(text_of(&lines[2]), "/compact");
    }

    #[test]
    fn a_wrapper_is_searched_as_the_prompt_it_shows() {
        use super::shown_command_text;
        let older = "<command-name>/us</command-name>\n            <command-message>us</command-message>\n            <command-args>phân tích #12</command-args>";
        assert_eq!(shown_command_text(older), "/us phân tích #12");
        let newer = "<command-message>g-ba</command-message>\n<command-name>/g-ba</command-name>\n<command-args>#1327</command-args>";
        assert_eq!(shown_command_text(newer), "/g-ba #1327");
        let with_output = "<command-name>/cost</command-name><command-args></command-args>\n<local-command-stdout>Total cost: $0.12</local-command-stdout>";
        assert_eq!(shown_command_text(with_output), "/cost\nTotal cost: $0.12");
        assert_eq!(shown_command_text("<local-command-stdout></local-command-stdout>"), "");
        assert_eq!(shown_command_text("<local-command-caveat>Caveat.</local-command-caveat>"), "");
    }

    /// `record` (one log line) written at `timestamp`.
    fn at(record: String, timestamp: &str) -> String {
        let mut v: Value = serde_json::from_str(record.trim_end()).unwrap();
        v["timestamp"] = json!(timestamp);
        line(v)
    }

    fn turn_duration(ms: Value, timestamp: &str, sidechain: bool) -> String {
        line(json!({"type": "system", "subtype": "turn_duration", "durationMs": ms, "timestamp": timestamp, "isSidechain": sidechain, "isMeta": false, "cwd": "/proj"}))
    }

    #[test]
    fn a_mirrored_prompt_carries_its_time_and_a_turn_duration_ends_the_answer() {
        let transcript = at(user(json!("Hello")), "2026-12-21T07:32:00.000Z")
            + &at(reply("Hi"), "2026-12-21T07:34:40.000Z")
            + &turn_duration(json!(161_000), "2026-12-21T07:34:41.000Z", false)
            + &at(user(json!("<command-name>/model</command-name>\n<command-args></command-args>")), "2026-12-21T07:35:00.000Z");
        let (lines, _) = mirror(&transcript);
        assert_eq!(lines.len(), 4, "{lines:#?}");
        assert_eq!(lines[0]["at"], json!(1_797_838_320_000_i64));
        assert!(lines[1].get("at").is_none(), "only prompts carry a time");
        assert_eq!(lines[2], json!({"type": "_puppeteer_turn_end", "at": 1_797_838_481_000_i64, "duration_ms": 161_000}));
        assert_eq!(lines[3]["at"], json!(1_797_838_500_000_i64), "a command wrapper is a prompt too");
    }

    #[test]
    fn no_time_is_guessed_for_a_mirrored_turn() {
        let transcript = user(json!("Hello"))
            + &at(reply("Hi"), "2026-12-21T07:34:40.000Z")
            + &turn_duration(json!(5_000), "2026-12-21T07:34:41.000Z", true)
            + &turn_duration(json!("5s"), "2026-12-21T07:34:41.000Z", false)
            + &turn_duration(json!(5_000), "later", false)
            + &at(user(json!("Again")), "2026-12-21T07:36:00.000Z")
            + &reply("Done");
        let (lines, _) = mirror(&transcript);
        assert_eq!(lines.len(), 4, "{lines:#?}");
        assert!(lines[0].get("at").is_none(), "a line without `timestamp` has no time");
        assert!(lines.iter().all(|l| l["type"] != "_puppeteer_turn_end"), "no usable turn_duration, no end mark");
        assert_eq!(lines[2]["at"], json!(1_797_838_560_000_i64));
    }
}
