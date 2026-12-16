//! Release notes of the offered version, read from `latest.json`.
//!
//! The release workflow adds them under [`NOTES_KEY`] (the `releases.json` entry of the tag,
//! minus `version`). The plugin's own `notes` key is a plain string it reads itself, so it
//! stays unused. The plugin keeps the whole manifest in `Update::raw_json`, and a manifest
//! without the key (every release before this one) still parses.
//!
//! The notes are untrusted text from the network: anything off-shape or over a cap drops the
//! notes as a whole, and the offer goes on without them (the window links the release page).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Top-level `latest.json` key the release workflow writes.
pub const NOTES_KEY: &str = "puppeteer_notes";
/// Cap on the serialized notes (compact JSON, UTF-8 bytes).
pub const MAX_BYTES: usize = 65_536;
pub const MAX_ITEMS: usize = 50;
/// Cap on each `en` / `vi` text, in Unicode scalar values after trimming.
pub const MAX_CHARS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseNotes {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub items: Vec<NoteItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteItem {
    pub kind: NoteKind,
    pub en: String,
    pub vi: String,
}

/// The What's new kinds (`src/lib/whatsNew.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Added,
    Improved,
    Changed,
    Fixed,
}

impl NoteKind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "added" => Some(Self::Added),
            "improved" => Some(Self::Improved),
            "changed" => Some(Self::Changed),
            "fixed" => Some(Self::Fixed),
            _ => None,
        }
    }
}

/// The notes in `raw` (the manifest), or `None` when they are absent or invalid. Only invalid
/// notes are logged: a manifest without them is normal (every release before this one).
pub fn notes_from_manifest(raw: &Value) -> Option<ReleaseNotes> {
    let value = raw.get(NOTES_KEY).filter(|v| !v.is_null())?;
    match parse(value) {
        Ok(notes) => Some(notes),
        Err(reason) => {
            tracing::warn!(event = "update_notes_invalid", reason);
            None
        }
    }
}

fn parse(value: &Value) -> Result<ReleaseNotes, &'static str> {
    let Value::Object(obj) = value else {
        return Err("not_an_object");
    };
    if serde_json::to_vec(value).map_or(true, |bytes| bytes.len() > MAX_BYTES) {
        return Err("too_large");
    }
    let date = obj.get("date").and_then(Value::as_str).ok_or("bad_date")?;
    if !is_date(date) {
        return Err("bad_date");
    }
    let items = obj.get("items").and_then(Value::as_array).ok_or("bad_items")?;
    if items.is_empty() || items.len() > MAX_ITEMS {
        return Err("bad_item_count");
    }
    let items = items.iter().map(item).collect::<Result<Vec<_>, _>>()?;
    Ok(ReleaseNotes { date: date.to_string(), items })
}

/// One item; keys other than `kind`, `en`, `vi` are dropped.
fn item(value: &Value) -> Result<NoteItem, &'static str> {
    let obj = value.as_object().ok_or("bad_item")?;
    let kind = obj.get("kind").and_then(Value::as_str).and_then(NoteKind::parse).ok_or("bad_kind")?;
    Ok(NoteItem { kind, en: text(obj.get("en"))?, vi: text(obj.get("vi"))? })
}

fn text(value: Option<&Value>) -> Result<String, &'static str> {
    let text = value.and_then(Value::as_str).ok_or("bad_text")?.trim();
    match text.chars().count() {
        1..=MAX_CHARS => Ok(text.to_string()),
        _ => Err("bad_text"),
    }
}

/// `^\d{4}-\d{2}-\d{2}$`.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
