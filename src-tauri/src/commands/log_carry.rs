//! A run log rebuilt from its transcript keeps the old log's result cards (CF-01).
//!
//! A conductor's result cards (`_puppeteer_worker_results`) exist only in the
//! log our drain wrote: the transcript never holds them, so a rebuild from it
//! dropped every card for good. Each card is put back right after the nudge it
//! followed in the old log, which is the nudge the renderer pairs it with.
//!
//! - Nudges are matched between the old and the rebuilt log by their text and
//!   occurrence, not by raw line: the two logs write a `user` line in different
//!   shapes.
//! - A card whose nudge is gone follows the nearest earlier nudge that is still
//!   there; with none, it goes before the first nudge (at the end when the
//!   rebuilt log has no nudge). Both places come out the same on the next
//!   rebuild, which "at the end" after a nudge would not.
//! - Card lines are copied byte for byte, so `card_log::settle_exit` still finds
//!   them. Every other app-only record is dropped, as before.
//!
//! Accepted edges: logs written before V3-R20 (2026-11-17) had a card *before*
//! its nudge, so their cards land one nudge early. Two nudges with the same
//! text where an earlier one left the transcript map a later card one
//! occurrence early.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use crate::conductor::worker_results::RECORD_TYPE;

/// How a conductor nudge's text begins; the renderer pairs cards with it.
const NUDGE_PREFIX: &str = "[session] ";

/// The old log's result cards put back into a log rebuilt from the transcript,
/// or None to write `rebuilt` as is (no card, or the old log cannot be read).
pub(crate) async fn with_cards(old_log: &Path, run_id: &str, rebuilt: &str) -> Option<String> {
    // A log runs to megabytes: read and scan it off the async runtime (RT-29).
    let path = old_log.to_path_buf();
    let old = match tokio::task::spawn_blocking(move || read_if_cards(&path)).await {
        Ok(Ok(old)) => old?,
        Ok(Err(e)) => return read_failed(old_log, run_id, &e),
        Err(e) => return read_failed(old_log, run_id, &e),
    };
    // Only a log with a card pays for this copy.
    let rebuilt = rebuilt.to_owned();
    let carried = match tokio::task::spawn_blocking(move || carry(&old, &rebuilt)).await {
        Ok(c) => c?,
        Err(e) => {
            tracing::warn!(event = "log_carry_failed", run_id = %run_id, path = %old_log.display(), error = %e);
            return None;
        }
    };
    tracing::info!(event = "log_cards_carried", run_id = %run_id, cards = carried.cards, unanchored = carried.unanchored);
    Some(carried.log)
}

/// The old log's text when it holds a card. A log not written yet has none.
fn read_if_cards(path: &Path) -> io::Result<Option<String>> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        read => read?,
    };
    let text = String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(text.contains(RECORD_TYPE).then_some(text))
}

/// Carrying is best effort: the rebuild goes on without the cards.
fn read_failed(path: &Path, run_id: &str, error: &dyn std::fmt::Display) -> Option<String> {
    tracing::warn!(event = "log_carry_read_failed", run_id = %run_id, path = %path.display(), error = %error);
    None
}

/// Tries after a refused rename, and the wait before each.
const RENAME_RETRIES: u32 = 3;
const RENAME_RETRY_WAIT: Duration = Duration::from_millis(50);

/// Replace the file at `path` whole: write a sibling temp file, then rename it
/// over. The old log is the only copy of the cards, and two rebuilds of one
/// run can overlap; a truncate-then-write let the other one read a cut log,
/// carry nothing and write over the cards for good.
/// On failure the old file stays as it was; a later sync of the grown
/// transcript, or a Re-sync, writes it again.
pub(crate) async fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.tmp-{}", uuid::Uuid::new_v4()));
    let written = async {
        // On disk before the rename: the old log is the only copy of the cards, and a
        // power loss right after the rename must not leave an empty or cut log in its place.
        let mut file = tokio::fs::File::create(&tmp).await?;
        file.write_all(contents.as_bytes()).await?;
        // tokio's `write_all` only hands the bytes to a background write, and `sync_all` keeps
        // that write's error to itself: `flush` is what returns it (a full disk, an I/O error).
        file.flush().await?;
        file.sync_all().await?;
        // Every write is done: close our handle before the file takes the log's name.
        drop(file);
        let may_clear = |e: &io::Error| rename_may_clear(std::env::consts::OS, e);
        rename_retrying(|| tokio::fs::rename(&tmp, path), may_clear, RENAME_RETRY_WAIT).await
    }
    .await;
    if let Err(e) = &written {
        tracing::warn!(event = "log_write_failed", path = %path.display(), error = %e);
        // The write's own error is the one to report; this only tidies up. A
        // write that failed before creating the temp file leaves none to remove.
        match tokio::fs::remove_file(&tmp).await {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(event = "log_temp_remove_failed", path = %tmp.display(), error = %e);
            }
            _ => {}
        }
    }
    written
}

/// Whether a refused rename can go through if tried again. Windows will not
/// replace a file another program holds open without delete sharing (an
/// editor, antivirus, the search indexer), and that program lets go within
/// moments. `std` reports it as `PermissionDenied` (ERROR_ACCESS_DENIED) or,
/// uncategorized, as ERROR_SHARING_VIOLATION (32) / ERROR_LOCK_VIOLATION (33).
/// On macOS and Linux a rename replaces an open file, so no error clears by
/// waiting (and 32 is EPIPE there). Takes the OS name so tests cover every OS.
fn rename_may_clear(os: &str, e: &io::Error) -> bool {
    os == "windows" && (e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33)))
}

/// Run `rename`, trying again up to [`RENAME_RETRIES`] times after `wait` while
/// its error `may_clear`. The last error comes back when the tries run out.
async fn rename_retrying<F, Fut>(
    mut rename: F,
    may_clear: impl Fn(&io::Error) -> bool,
    wait: Duration,
) -> io::Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = io::Result<()>>,
{
    let mut left = RENAME_RETRIES;
    loop {
        match rename().await {
            Err(e) if left > 0 && may_clear(&e) => {
                left -= 1;
                tokio::time::sleep(wait).await;
            }
            done => return done,
        }
    }
}

/// A rebuilt log with the old log's cards, and how many went where.
pub(super) struct Carried {
    pub log: String,
    pub cards: usize,
    /// Cards placed with no surviving nudge before them.
    pub unanchored: usize,
}

enum Line {
    /// A conductor nudge, keyed by its text.
    Nudge(String),
    Card,
    Other,
}

fn classify(line: &str) -> Line {
    let maybe_card = line.contains(RECORD_TYPE);
    if !maybe_card && !line.contains(NUDGE_PREFIX) {
        return Line::Other;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Line::Other };
    match v.get("type").and_then(Value::as_str) {
        Some(RECORD_TYPE) => Line::Card,
        Some("user") => nudge_text(&v).map_or(Line::Other, Line::Nudge),
        _ => Line::Other,
    }
}

/// A `user` line's text as the renderer reads it (trimmed string content, or
/// the non-empty text blocks joined), when it is a nudge.
fn nudge_text(v: &Value) -> Option<String> {
    let text = match v.get("message")?.get("content")? {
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
    text.starts_with(NUDGE_PREFIX).then_some(text)
}

/// Key every nudge of a log by its text and how many earlier nudges share it.
fn keyed(seen: &mut HashMap<String, usize>, text: String) -> (String, usize) {
    let n = seen.entry(text.clone()).or_default();
    *n += 1;
    (text, *n - 1)
}

/// Put `old`'s cards into `rebuilt`. None when `old` holds no card.
pub(super) fn carry(old: &str, rebuilt: &str) -> Option<Carried> {
    let mut seen = HashMap::new();
    let mut anchors = Vec::new();
    // Each card with the index of the nearest nudge before it in `old`.
    let mut cards: Vec<(&str, Option<usize>)> = Vec::new();
    for line in old.split('\n') {
        match classify(line) {
            Line::Nudge(text) => anchors.push(keyed(&mut seen, text)),
            Line::Card => cards.push((line, anchors.len().checked_sub(1))),
            Line::Other => {}
        }
    }
    if cards.is_empty() {
        return None;
    }

    let lines: Vec<&str> = rebuilt.split_inclusive('\n').collect();
    let mut seen = HashMap::new();
    let mut at = HashMap::new();
    let mut first = None;
    for (i, line) in lines.iter().enumerate() {
        if let Line::Nudge(text) = classify(line.trim_end_matches('\n')) {
            first.get_or_insert(i);
            at.insert(keyed(&mut seen, text), i);
        }
    }

    let mut after: HashMap<usize, Vec<&str>> = HashMap::new();
    let mut head = Vec::new();
    for &(card, anchor) in &cards {
        let kept = anchor.and_then(|k| anchors[..=k].iter().rev().find_map(|a| at.get(a)));
        match kept {
            Some(&i) => after.entry(i).or_default().push(card),
            None => head.push(card),
        }
    }

    let extra: usize = cards.iter().map(|(c, _)| c.len() + 2).sum();
    let mut log = String::with_capacity(rebuilt.len() + extra);
    for (i, line) in lines.iter().enumerate() {
        if first == Some(i) {
            push_cards(&mut log, &head);
        }
        log.push_str(line);
        if let Some(group) = after.get(&i) {
            push_cards(&mut log, group);
        }
    }
    if first.is_none() {
        push_cards(&mut log, &head);
    }
    Some(Carried { log, cards: cards.len(), unanchored: head.len() })
}

fn push_cards(log: &mut String, cards: &[&str]) {
    for card in cards {
        if !log.is_empty() && !log.ends_with('\n') {
            log.push('\n');
        }
        log.push_str(card);
        log.push('\n');
    }
}

#[cfg(test)]
#[path = "log_carry_tests.rs"]
mod tests;
