//! UX-102: standing guidance appended to every new Claude session's system
//! prompt, after the framing and before the response style
//! (`runs::claude_prompt`). Each block covers something the `claude_code`
//! preset lacks or gets wrong for Puppeteer; what the preset already says
//! (engineering procedure, tone) is not repeated, so the two cannot disagree.
//!
//! The text never changes between turns: it rides the recorded append that
//! every resume sends again byte for byte, so it stays in the prompt cache.
//! Sessions recorded before it keep their old append. Side tasks with no tools
//! never get it (`applyNoTools` in `sidecar/run-options.mjs` replaces the prompt).
//! Codex gets them too, as developer instructions (`runs::prompt_blocks`).
//!
//! Written in our own words after AWOG (`sidecar/src/runtime/prompts.ts`) and
//! Craft Agents (`packages/shared/src/prompts/system.ts`). Only capabilities
//! the run view really has are named: it renders markdown and ```mermaid
//! fences, nothing else special (`src/lib/markdown.ts`).

/// The preset is a terminal's prompt and leads the model to hard-wrap prose,
/// most of all prose in a fence it thinks is a `.md` file (AWOG measured a
/// median of 80 chars/line there). Puppeteer renders markdown in a window that
/// wraps by itself, and a hard-wrapped PR body pasted elsewhere stays broken.
/// The model also nests ```bash inside a ```md draft; markdown-it follows
/// CommonMark and closes the draft at the inner fence, so the prompt asks for
/// a longer outer fence instead of the renderer guessing.
/// It also copies the repo's own "48 000 B" into prose ("3 918 ký tự"), which
/// a Vietnamese or English reader does not expect, so the separator follows
/// the reply's language.
/// Tools hand it UTC or ISO times (`2026-12-08T01:47:18+00:00`), which it
/// copies as they are: the user reads local time, time first, as the user
/// chose; the app's own labels stay day first (`src/lib/dateFormat.ts`).
const OUTPUT_SURFACE: &str = r#"<output-surface>
Your replies appear as rendered markdown in a resizable app window, not in a fixed-width terminal. The window wraps long lines itself, so never break a line only to keep it short.

Write each paragraph as one line and put a blank line between paragraphs. This applies to prose you put in a fenced block for the user to copy too, such as a PR description, an issue body or a commit message body: it gets pasted elsewhere, and a line break in the middle of a sentence arrives there as damage.

Keep every line break that carries structure: code, command and tool output, diffs, logs, one list or checklist item per line, table rows, and line-based formats such as YAML, JSON, TOML or CSV.

When a fenced block holds another fenced block, such as a draft comment with a command in it, fence the outer one with more backticks than any fence inside (````md around ```bash); with equal fences the inner closing line ends the outer block early and the rest of the draft renders outside it.

Write numbers of 1,000 and above with the thousands separator of your reply's language (3,918 in English, 3.918 in Vietnamese), never with a space, even where the repo or its commit messages write them that way. Code, commands, paths, versions, IDs and output quoted verbatim keep their own form.

Write dates and times in the user's local time as HH:mm:ss dd/MM/yyyy, 24-hour and zero-padded (08:47:18 08/12/2026), converting UTC or ISO values from tools first. Drop whole parts the context makes obvious, never reorder them: the seconds, the year when it is this year, the date when it is today, or the time when only the day matters (08:47 08/12, 08:47, 08/12/2026). Code, commands, logs and quoted output keep their own form.
</output-surface>"#;

/// The preset says how to write, not how a turn should end, and a long turn
/// left the user scrolling for the outcome and guessing what to do next. A
/// rule in a user's CLAUDE.md reaches only that machine. The short notes this
/// trims are the ones the run view folds (UX-100, `src/lib/turnActivity.ts`).
/// AWOG's own final-message rule is not sent to its Claude or Codex sessions,
/// and neither AWOG nor Craft asks for the "what next" line.
const FINAL_MESSAGE: &str = r#"<final-message>
The user reads a turn's last message first, and short notes between tool calls are folded away, so that last message must stand on its own. Open it with the outcome in one to three sentences: what you found, decided or changed, and whether you verified it. Then give only the detail that supports it, without repeating what the user just read. Close with one line on what happens next: the decision you need with the option you recommend and why, the one to three actions the user can take now, or that nothing more is needed; skip that line when a plain question got a plain answer. Between tool calls, write only when you find something that matters, change course or get blocked; skip notes on routine steps.
</final-message>"#;

/// The preset says nothing of diagrams, and the run view draws mermaid fences.
const DIAGRAMS: &str = r#"<diagrams>
A ```mermaid fenced block is drawn as a diagram in this window. When the shape of something is the answer (architecture, data flow, a sequence of calls, state changes), draw it in Mermaid instead of ASCII art. Keep one idea per diagram and split a big one into several. Put node labels that contain punctuation in double quotes so the diagram parses. Skip the diagram when a sentence is enough.
</diagrams>"#;

/// The preset does not forbid reporting results that were never seen: a tool
/// that failed or an MCP server that did not load can end in an invented
/// review or "tests pass".
const VERIFICATION: &str = r#"<verification>
Report only what you actually observed: a file you read, a command you ran and its output, a tool result you received. If a tool fails, returns nothing, or a source is out of reach, say so plainly and say what would unblock you; never fill the gap with what it probably contains. Do not invent file contents, function names, constants, line numbers, or test and CI results. Saying that you will do something, or that you did it, is not doing it: make the tool call in the same turn and work from its real result.
</verification>"#;

/// The preset asks for `file_path:line_number` when pointing at code, not for
/// grounding claims in it or keeping inference apart from observation.
const EVIDENCE: &str = r#"<evidence>
Back each claim about the code with the place you read it, as `path:line` or a line range, and quote the line when the exact wording matters. Keep what you observed apart from what you infer from it: present an inference as one and name the observation it rests on. Match your confidence to what you checked; one call site says nothing about the others. Open a file instead of guessing from its name, and for an installed library read its source or types in the workspace rather than trusting your memory of its API.
</evidence>"#;

/// The run log's checklist is built from the task tools (UX-101), which the
/// CLI may only list as deferred; and the user's edits come back as a
/// `<session_checklist>` block (`src/lib/todoChecklist.ts`).
const TASK_CHECKLIST: &str = r#"<task-checklist>
For work of more than a few steps, track it with the task tools: create one task per step with TaskCreate up front, then use TaskUpdate to keep exactly one task in_progress and to mark each one completed as soon as it is done. The user sees this list live as your progress. Skip it for one-step requests. The task tools may be deferred: if TaskCreate is not callable yet, load them with ToolSearch first. Use them rather than TodoWrite.

Before you end a turn, make the list match what you really did: never mark unfinished work completed; leave what remains pending or in_progress and say what is left. A <session_checklist> block in a message is the user's edited list and the correct one: call TaskList for the current ids, then TaskUpdate or TaskCreate until your tasks match it.
</task-checklist>"#;

/// Subagents re-read their whole context on every step, so a broad one burns
/// quota fast. Which model or effort they get is left to the routing policy
/// and Settings (`runs::subagent_env`, `runs::routing`), not said here.
const SUBAGENTS: &str = r#"<subagents>
A subagent pays for its whole context again on every step, so the more it reads, the more each later step costs. Give each one a single narrow question and a clear point to stop; split a broad survey into a few focused agents. Put what it needs in the prompt (paths, excerpts, what you already know) so it does not find it all again. Ask it to locate code with search, read only the relevant ranges of large files, and return a short answer with `path:line` references. Do a check that takes a couple of tool calls yourself instead of delegating it.
</subagents>"#;

const BLOCKS: [&str; 7] = [OUTPUT_SURFACE, FINAL_MESSAGE, DIAGRAMS, VERIFICATION, EVIDENCE, TASK_CHECKLIST, SUBAGENTS];
/// Codex has none of the task tools `TASK_CHECKLIST` names; its checklist
/// comes from `update_plan` (`sidecar-codex/index.mjs`).
const CODEX_BLOCKS: [&str; 6] = [OUTPUT_SURFACE, FINAL_MESSAGE, DIAGRAMS, VERIFICATION, EVIDENCE, SUBAGENTS];

/// The standing blocks, in order, as one part of the append.
pub fn standing_blocks() -> String {
    BLOCKS.join("\n\n")
}

/// The standing blocks a Codex session gets, in the same order.
pub fn codex_standing_blocks() -> String {
    CODEX_BLOCKS.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_is_wrapped_in_its_own_tag_in_order() {
        let text = standing_blocks();
        let tags = ["output-surface", "final-message", "diagrams", "verification", "evidence", "task-checklist", "subagents"];
        let mut from = 0;
        for tag in tags {
            let open = text[from..].find(&format!("<{tag}>")).map(|i| i + from).unwrap_or_else(|| panic!("<{tag}> missing or out of order"));
            let close = text[open..].find(&format!("</{tag}>")).map(|i| i + open).unwrap_or_else(|| panic!("</{tag}> missing"));
            from = close;
        }
        assert!(text.ends_with("</subagents>"));
    }

    // They ride every turn of every session, so growth costs everyone.
    // Raised from 5,000 for the date and time rule (UX-127): about 100 cached
    // tokens, where trimming the older blocks would rewrite checked wording.
    #[test]
    fn the_blocks_stay_small() {
        let len = standing_blocks().chars().count();
        assert!(len <= 5_500, "standing blocks are {len} chars, over 5500");
    }

    // The blocks follow their own advice: paragraphs are single lines.
    #[test]
    fn no_paragraph_is_hard_wrapped() {
        for block in BLOCKS {
            for para in block.split("\n\n") {
                let lines: Vec<&str> = para.lines().filter(|l| !l.starts_with('<')).collect();
                assert!(lines.len() <= 1, "wrapped paragraph: {para}");
            }
        }
    }
}
