//! A run log rebuilt from its transcript keeps what only the app's log held (RT-53).
//!
//! The rebuild (`sessions::upsert_session_run_core`, both the watcher's and a Re-sync)
//! replaces the whole log with a mirror of the transcript. The app's own log also held:
//!
//! - conductor result cards: carried by `log_carry` (CF-01), unchanged, first;
//! - a prompt's `quote_set` (`commands::runs::quoted_prompt_log_line`): the quote cards;
//! - the answer's duration: the engine's `result.duration_ms`, or a `_puppeteer_turn_end`
//!   mark's `duration_ms` (`runs::turn_marks`). The transcript of an app turn often has no
//!   `turn_duration`, so the mirror shows no duration for it.
//!
//! Both are put on the matching prompt of the rebuilt log; nothing else is.
//!
//! - Matching: a prompt's key is its text (trimmed string content, or its non-empty text
//!   blocks joined). The k-th old prompt with a key pairs with the k-th new one only when
//!   both logs hold that key the same number of times. The pairs are then taken in old
//!   order, and one whose new prompt is not after the last kept pair's is dropped, so what
//!   is kept runs in the same order on both sides. When unsure, nothing is attached: a
//!   guess would put a quote or a duration on the wrong turn.
//! - Duration: the turn's last `result.duration_ms`, else its last end mark's. It goes in
//!   as an end mark at the end of the new turn (before the next prompt), with the old
//!   mark's `at`, or the prompt's `at` plus the duration. The prompt's `at` is the old
//!   one, else the new one: logs written before UX-175 have no `at` anywhere, and the
//!   Claude mirror stamps its prompts with the transcript's time. A Codex mirror prompt
//!   has no `at`, so such a turn gets no mark (the end mark needs a time). A new turn
//!   that already has an end mark (the engine's own) keeps it alone. No duration is ever
//!   worked out from two timestamps.
//! - A prompt's Rewind `turn` is not carried: the mirror has no `system/init` and no
//!   entry `uuid`s, so a Rewind cut on it would start a new Claude session, and a Codex
//!   cut would count the CLI's prompts too.
//!
//! Accepted edges: a steer is mirrored as a plain prompt, so a steered turn's carried
//! mark lands before that steer; a command sent from the app (`/name args`) is mirrored
//! as its wrapper text and never matches.
//!
//! Carrying is best effort: a log it cannot read leaves the rebuild as it was (with a
//! warning), lines it cannot parse are skipped (counted in the warning); it never fails
//! the rebuild.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use serde_json::Value;

use crate::runs::turn_marks::{turn_end, TURN_END};

/// The rebuilt log (with the old log's cards, `log_carry`) with the old log's quote sets
/// and answer durations, or None to write `rebuilt` as is.
pub(crate) async fn keep(old_log: &Path, run_id: &str, rebuilt: &str) -> Option<String> {
    let cards = super::log_carry::with_cards(old_log, run_id, rebuilt).await;
    let base = cards.clone().unwrap_or_else(|| rebuilt.to_owned());
    // A log runs to megabytes: read and scan it off the async runtime (RT-29).
    let path = old_log.to_path_buf();
    let job = tokio::task::spawn_blocking(move || Ok::<_, io::Error>(read_old(&path)?.map(|old| carry_turns(&old, &base))));
    let carried = match job.await {
        Ok(Ok(Some(carried))) => carried,
        // Not written yet: a first import has nothing to carry.
        Ok(Ok(None)) => return cards,
        Ok(Err(e)) => return read_failed(old_log, run_id, &e, cards),
        Err(e) => return read_failed(old_log, run_id, &e, cards),
    };
    if carried.bad_lines > 0 {
        tracing::warn!(event = "app_carry_lines_skipped", run_id = %run_id, lines = carried.bad_lines);
    }
    let Some(log) = carried.log else { return cards };
    tracing::info!(
        event = "app_lines_carried",
        run_id = %run_id,
        quotes = carried.quotes,
        durations = carried.durations,
        unmatched = carried.unmatched,
    );
    Some(log)
}

/// The old log's text; None when there is none yet. Bytes that are not UTF-8 (a write
/// torn by a crash) become U+FFFD, so only their line fails to parse or to match.
fn read_old(path: &Path) -> io::Result<Option<String>> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        read => read?,
    };
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn read_failed(path: &Path, run_id: &str, error: &dyn std::fmt::Display, cards: Option<String>) -> Option<String> {
    tracing::warn!(event = "app_carry_read_failed", run_id = %run_id, path = %path.display(), error = %error);
    cards
}

/// A rebuilt log with the old log's quote sets and durations, and how many went where.
pub(super) struct TurnCarry {
    /// None when nothing was carried.
    pub log: Option<String>,
    pub quotes: usize,
    pub durations: usize,
    /// Old turns with a quote set or a duration that matched no new prompt.
    pub unmatched: usize,
    /// Old JSON lines that did not parse (skipped).
    pub bad_lines: usize,
}

/// What the old log knew about one turn (a prompt up to the next prompt).
#[derive(Default)]
struct OldTurn {
    key: Option<String>,
    quote_set: Option<String>,
    prompt_at: Option<i64>,
    result_ms: Option<i64>,
    mark_ms: Option<i64>,
    mark_at: Option<i64>,
}

impl OldTurn {
    fn duration_ms(&self) -> Option<i64> {
        self.result_ms.or(self.mark_ms)
    }

    /// When the answer ended: the end mark's time, else the prompt's time plus the
    /// duration, the prompt's time being the old prompt's or else `new_prompt_at`.
    fn end_at(&self, new_prompt_at: Option<i64>) -> Option<i64> {
        self.mark_at.or_else(|| Some(self.prompt_at.or(new_prompt_at)? + self.duration_ms()?))
    }

    fn has_carry(&self) -> bool {
        self.quote_set.is_some() || self.duration_ms().is_some()
    }
}

/// A `user` record the user sent as a turn: not a steer, an app note, an engine echo
/// (`uuid`), a meta / compact-summary line, or a tool result.
pub(super) fn is_prompt(v: &Value) -> bool {
    if v.get("type").and_then(Value::as_str) != Some("user") {
        return false;
    }
    if ["steer", "note", "uuid"].iter().any(|k| v.get(k).is_some())
        || ["isMeta", "isCompactSummary"].iter().any(|k| v.get(k).and_then(Value::as_bool) == Some(true))
    {
        return false;
    }
    match v.pointer("/message/content") {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Array(blocks)) => {
            !blocks.is_empty() && blocks.iter().all(|b| b.get("type").and_then(Value::as_str) != Some("tool_result"))
        }
        _ => false,
    }
}

/// A prompt's text as the renderer reads it; None when it has none (never matched).
pub(super) fn prompt_key(v: &Value) -> Option<String> {
    let text = match v.pointer("/message/content")? {
        Value::String(s) => s.trim().to_string(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str).map(str::trim))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// A JSON line of a log, or None for a text line (`[stderr] …`). `bad` counts JSON
/// lines that do not parse.
fn parse_line(line: &str, bad: &mut usize) -> Option<Value> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let parsed = serde_json::from_str(line).ok();
    *bad += usize::from(parsed.is_none());
    parsed
}

fn old_turns(old: &str, bad: &mut usize) -> Vec<OldTurn> {
    let mut turns: Vec<OldTurn> = Vec::new();
    for v in old.lines().filter_map(|line| parse_line(line, bad)) {
        if is_prompt(&v) {
            turns.push(OldTurn {
                key: prompt_key(&v),
                quote_set: v.get("quote_set").and_then(Value::as_str).map(str::to_owned),
                prompt_at: v.get("at").and_then(Value::as_i64),
                ..OldTurn::default()
            });
            continue;
        }
        let Some(turn) = turns.last_mut() else { continue };
        let duration = v.get("duration_ms").and_then(Value::as_i64);
        match v.get("type").and_then(Value::as_str) {
            Some("result") => turn.result_ms = duration.or(turn.result_ms),
            Some(TURN_END) => {
                turn.mark_ms = duration.or(turn.mark_ms);
                turn.mark_at = v.get("at").and_then(Value::as_i64).or(turn.mark_at);
            }
            _ => {}
        }
    }
    turns
}

/// Pair old and new prompts by key (see the module docs): `(old index, new index)`,
/// increasing on both sides. The order filter is greedy: it keeps the first pair in old
/// order and drops any later pair that would cross a kept one (old `[A, B, C]`, new
/// `[B, C, A]` keeps only A).
fn pair(old: &[Option<String>], new: &[Option<String>]) -> Vec<(usize, usize)> {
    fn positions(keys: &[Option<String>]) -> HashMap<&str, Vec<usize>> {
        let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, key) in keys.iter().enumerate() {
            if let Some(key) = key {
                at.entry(key).or_default().push(i);
            }
        }
        at
    }
    let new_at = positions(new);
    let mut pairs: Vec<(usize, usize)> = positions(old)
        .into_iter()
        .filter_map(|(key, olds)| new_at.get(key).filter(|news| news.len() == olds.len()).map(|news| olds.into_iter().zip(news.iter().copied())))
        .flatten()
        .collect();
    pairs.sort_unstable();
    let mut last = None;
    pairs.retain(|&(_, n)| {
        let in_order = last.is_none_or(|l| n > l);
        if in_order {
            last = Some(n);
        }
        in_order
    });
    pairs
}

/// A prompt of the rebuilt log.
struct NewPrompt {
    line: usize,
    key: Option<String>,
    value: Value,
}

/// Put `old`'s quote sets and durations into `rebuilt` (see the module docs). Only the
/// prompt lines that get a quote set are written anew; every other line is copied byte
/// for byte.
pub(super) fn carry_turns(old: &str, rebuilt: &str) -> TurnCarry {
    let mut bad_lines = 0;
    let turns = old_turns(old, &mut bad_lines);
    let lines: Vec<&str> = rebuilt.split_inclusive('\n').collect();
    let mut prompts = Vec::new();
    let mut marks = Vec::new();
    for (line, v) in lines.iter().enumerate().filter_map(|(i, l)| Some((i, parse_line(l, &mut 0)?))) {
        if is_prompt(&v) {
            prompts.push(NewPrompt { line, key: prompt_key(&v), value: v });
        } else if v.get("type").and_then(Value::as_str) == Some(TURN_END) {
            marks.push(line);
        }
    }

    let old_keys: Vec<_> = turns.iter().map(|t| t.key.clone()).collect();
    let new_keys: Vec<_> = prompts.iter().map(|p| p.key.clone()).collect();
    let pairs = pair(&old_keys, &new_keys);
    let mut rewritten: HashMap<usize, String> = HashMap::new();
    let mut after: HashMap<usize, String> = HashMap::new();
    let (mut quotes, mut durations) = (0, 0);
    for &(o, n) in &pairs {
        let (turn, prompt) = (&turns[o], &prompts[n]);
        if let Some(set) = turn.quote_set.as_deref().filter(|_| prompt.value.get("quote_set").is_none()) {
            let mut v = prompt.value.clone();
            v["quote_set"] = Value::from(set);
            rewritten.insert(prompt.line, v.to_string());
            quotes += 1;
        }
        let new_at = prompt.value.get("at").and_then(Value::as_i64);
        let (Some(duration), Some(at)) = (turn.duration_ms(), turn.end_at(new_at)) else { continue };
        let end = prompts.get(n + 1).map_or(lines.len(), |next| next.line);
        let has_mark = marks.iter().any(|&m| m > prompt.line && m < end);
        if !has_mark && end > prompt.line + 1 {
            after.insert(end - 1, turn_end(at, Some(duration)).to_string());
            durations += 1;
        }
    }
    let paired: std::collections::HashSet<usize> = pairs.iter().map(|&(o, _)| o).collect();
    let unmatched = turns.iter().enumerate().filter(|(i, t)| t.has_carry() && !paired.contains(i)).count();
    if quotes + durations == 0 {
        return TurnCarry { log: None, quotes, durations, unmatched, bad_lines };
    }

    let extra: usize = after.values().map(|m| m.len() + 2).sum::<usize>() + quotes * 64;
    let mut log = String::with_capacity(rebuilt.len() + extra);
    for (i, line) in lines.iter().enumerate() {
        match rewritten.get(&i) {
            Some(new) => {
                log.push_str(new);
                if line.ends_with('\n') {
                    log.push('\n');
                }
            }
            None => log.push_str(line),
        }
        if let Some(mark) = after.get(&i) {
            if !log.ends_with('\n') {
                log.push('\n');
            }
            log.push_str(mark);
            log.push('\n');
        }
    }
    TurnCarry { log: Some(log), quotes, durations, unmatched, bad_lines }
}

#[cfg(test)]
#[path = "app_carry_tests.rs"]
mod tests;
