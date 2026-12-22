//! Read a Telegram Desktop JSON export (`result.json`): one chat ("Export chat
//! history") or a whole account (`chats.list`). Field names follow Telegram
//! Desktop's JSON writer (`export_output_json.cpp`). Phone numbers (the account,
//! its contacts, shared contacts) are not modelled, so they never leave this
//! parse. Errors carry fixed English details: never the path, the content or a
//! serde message (those quote the file).

use super::markdown::{base_name, Media, Part};
use super::{MAX_FILE_BYTES, TELEGRAM_BAD_FILE, TELEGRAM_READ_FAILED, TELEGRAM_TOO_LARGE};
use crate::slack_threads::CodedError;
use serde::de::{self, Deserializer, IgnoredAny};
use serde::Deserialize;
use std::io::Read;
use std::path::Path;

/// One readable message (service messages included: they carry topics).
#[derive(Debug, Clone)]
pub struct Msg {
    pub id: i64,
    /// Unix seconds.
    pub date: i64,
    pub edited: Option<i64>,
    pub service: bool,
    /// Service action (`topic_created`, `pin_message`, …).
    pub action: Option<String>,
    /// Topic title of a `topic_created` action.
    pub title: Option<String>,
    /// Author name; `None` for a deleted account.
    pub from: Option<String>,
    pub from_id: Option<String>,
    pub forwarded_from: Option<String>,
    pub reply_to: Option<i64>,
    pub parts: Vec<Part>,
    pub media: Option<Media>,
}

#[derive(Debug, Clone)]
pub struct Chat {
    /// The chat's `id` as written (the bare id, as in `t.me/c/<id>`).
    pub peer: String,
    pub name: String,
    pub kind: String,
    pub messages: Vec<Msg>,
    /// Messages that could not be read.
    pub skipped: u32,
}

#[derive(Debug, Clone)]
pub struct Export {
    /// Chats with at least one message, in file order.
    pub chats: Vec<Chat>,
    pub skipped: u32,
}

pub fn bad_file() -> CodedError {
    CodedError::new(TELEGRAM_BAD_FILE, "not a Telegram JSON export")
}

fn read_failed() -> CodedError {
    CodedError::new(TELEGRAM_READ_FAILED, "could not read the file")
}

fn too_large() -> CodedError {
    CodedError::new(TELEGRAM_TOO_LARGE, "the file is larger than 200 MB")
}

/// `len` bytes may be read: up to exactly [`MAX_FILE_BYTES`].
pub fn size_ok(len: u64) -> bool {
    len <= MAX_FILE_BYTES
}

/// `result.json`, `RESULT.JSON`, … (compared without case, on every OS).
pub fn is_json_name(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// What the metadata alone decides, before a byte is read: a `.json` file of
/// 1 byte up to [`MAX_FILE_BYTES`].
pub fn check_meta(is_file: bool, len: u64, path: &Path) -> Result<(), CodedError> {
    if !is_file || !is_json_name(path) {
        return Err(bad_file());
    }
    if !size_ok(len) {
        return Err(too_large());
    }
    if len == 0 {
        return Err(bad_file());
    }
    Ok(())
}

/// Check the file (metadata only), then read and parse it. Blocking: run it
/// off the async runtime.
pub fn read_export(path: &Path) -> Result<Export, CodedError> {
    let meta = std::fs::metadata(path).map_err(|_| read_failed())?;
    check_meta(meta.is_file(), meta.len(), path)?;
    let file = std::fs::File::open(path).map_err(|_| read_failed())?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    // The file may grow between the check and the read.
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| read_failed())?;
    if !size_ok(buf.len() as u64) {
        return Err(too_large());
    }
    parse(&buf)
}

/// Parse an export's bytes (a UTF-8 BOM is skipped).
pub fn parse(bytes: &[u8]) -> Result<Export, CodedError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let root: RawRoot = serde_json::from_slice(bytes).map_err(|_| bad_file())?;
    // Neither a listed chat nor one chat with its id: not a Telegram export.
    let raw_chats = match (root.chats, root.messages) {
        (Some(chats), _) if !chats.list.is_empty() => chats.list,
        (None, Some(messages)) if root.id.as_ref().is_some_and(|i| i.0.is_some()) => vec![RawChat {
            name: root.name,
            kind: root.kind,
            id: root.id,
            messages,
        }],
        _ => return Err(bad_file()),
    };
    let mut out = Export {
        chats: Vec::new(),
        skipped: 0,
    };
    for raw in raw_chats {
        // A listed chat without a usable id is skipped; its messages count as unread.
        let Some(peer) = raw.id.and_then(|i| i.0) else {
            out.skipped += raw.messages.len() as u32;
            continue;
        };
        let mut chat = Chat {
            peer,
            name: raw.name.unwrap_or_default(),
            kind: raw.kind.unwrap_or_default(),
            messages: Vec::with_capacity(raw.messages.len()),
            skipped: 0,
        };
        for slot in raw.messages {
            match slot {
                Slot::Ok(m) => match m.into_msg() {
                    Some(m) => chat.messages.push(m),
                    None => chat.skipped += 1,
                },
                Slot::Bad(_) => chat.skipped += 1,
            }
        }
        out.skipped += chat.skipped;
        if chat.messages.iter().any(|m| !m.service) {
            out.chats.push(chat);
        }
    }
    Ok(out)
}

// ---- raw shapes ----------------------------------------------------------

#[derive(Deserialize)]
struct RawRoot {
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<RawId>,
    #[serde(default)]
    messages: Option<Vec<Slot>>,
    #[serde(default)]
    chats: Option<RawChats>,
}

#[derive(Deserialize)]
struct RawChats {
    #[serde(default)]
    list: Vec<RawChat>,
}

#[derive(Deserialize)]
struct RawChat {
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<RawId>,
    #[serde(default)]
    messages: Vec<Slot>,
}

/// A chat id written as a number or a string; `None` for one that cannot be a
/// key (see [`is_plain_id`]).
struct RawId(Option<String>);

impl<'de> Deserialize<'de> for RawId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match NumOrStr::deserialize(d)? {
            NumOrStr::Num(n) => Ok(RawId(Some(n.to_string()))),
            // The id becomes the `tg:<peer>` key agents read: letters, digits, `-`, `_` only.
            NumOrStr::Str(s) => Ok(RawId(is_plain_id(s.trim()).then(|| s.trim().to_string()))),
        }
    }
}

fn is_plain_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NumOrStr {
    Num(i64),
    Str(String),
}

/// `date_unixtime` is a string in the writer; a number is read too.
fn unix<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    match Option::<NumOrStr>::deserialize(d)? {
        None => Ok(None),
        Some(NumOrStr::Num(n)) => Ok(Some(n)),
        Some(NumOrStr::Str(s)) => s.trim().parse().map(Some).map_err(de::Error::custom),
    }
}

/// The field is there (even as `null`).
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(d)?;
    Ok(true)
}

/// A message that does not fit [`RawMessage`] is skipped and counted, not fatal.
#[derive(Deserialize)]
#[serde(untagged)]
enum Slot {
    Ok(Box<RawMessage>),
    Bad(IgnoredAny),
}

#[derive(Deserialize)]
struct RawMessage {
    id: i64,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default, deserialize_with = "unix")]
    date_unixtime: Option<i64>,
    #[serde(default, deserialize_with = "unix")]
    edited_unixtime: Option<i64>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    from_id: Option<String>,
    #[serde(default)]
    forwarded_from: Option<String>,
    #[serde(default)]
    reply_to_message_id: Option<i64>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    text: Option<RawText>,
    #[serde(default)]
    photo: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    sticker_emoji: Option<String>,
    #[serde(default)]
    poll: Option<RawPoll>,
    #[serde(default, deserialize_with = "present")]
    location_information: bool,
    #[serde(default)]
    contact_information: Option<RawContact>,
}

/// `text`: a plain string, or an array of strings and `{type, text, href}`.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawText {
    Str(String),
    Parts(Vec<RawPart>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawPart {
    Str(String),
    Obj {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        href: Option<String>,
    },
}

#[derive(Deserialize)]
struct RawPoll {
    #[serde(default)]
    question: Option<RawText>,
}

/// Name only: `phone_number` is never read.
#[derive(Deserialize)]
struct RawContact {
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
}

impl RawText {
    fn parts(self) -> Vec<Part> {
        match self {
            RawText::Str(s) if s.is_empty() => Vec::new(),
            RawText::Str(s) => vec![Part::plain(&s)],
            RawText::Parts(v) => v
                .into_iter()
                .map(|p| match p {
                    RawPart::Str(s) => Part::plain(&s),
                    RawPart::Obj { kind, text, href } => Part { kind, text, href },
                })
                .collect(),
        }
    }
}

/// `2026-12-01T10:00:00` (the writer's local time, no zone) read as UTC.
fn naive_date(s: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|d| d.and_utc().timestamp())
}

fn join_name(first: Option<String>, last: Option<String>) -> String {
    [first, last]
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl RawMessage {
    fn media(&mut self) -> Option<Media> {
        let file_name = || {
            self.file_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .or_else(|| self.file.as_deref().and_then(base_name))
                .and_then(|n| base_name(&n))
        };
        match self.media_type.as_deref() {
            Some("sticker") => return Some(Media::Sticker(self.sticker_emoji.clone())),
            Some("voice_message") => return Some(Media::Voice),
            Some("video_message") | Some("video_file") => return Some(Media::Video),
            Some("animation") => return Some(Media::Animation),
            Some(_) => return Some(Media::File(file_name())),
            None => {}
        }
        if let Some(photo) = &self.photo {
            return Some(Media::Photo(base_name(photo)));
        }
        if self.file.is_some() {
            return Some(Media::File(file_name()));
        }
        if let Some(poll) = self.poll.take() {
            let q = poll.question.map(|q| super::markdown::plain(&q.parts())).unwrap_or_default();
            return Some(Media::Poll(q));
        }
        if self.location_information {
            return Some(Media::Location);
        }
        self.contact_information
            .take()
            .map(|c| Media::Contact(join_name(c.first_name, c.last_name)))
    }

    /// `None` when a required field is missing (no date at all).
    fn into_msg(mut self) -> Option<Msg> {
        let date = self
            .date_unixtime
            .or_else(|| self.date.as_deref().and_then(naive_date))?;
        let service = self.kind == "service";
        if !service && self.kind != "message" {
            return None;
        }
        let media = if service { None } else { self.media() };
        Some(Msg {
            id: self.id,
            date,
            edited: self.edited_unixtime,
            service,
            action: self.action,
            title: self.title,
            from: self.from.filter(|f| !f.trim().is_empty()),
            from_id: self.from_id,
            forwarded_from: self.forwarded_from,
            reply_to: self.reply_to_message_id,
            parts: self.text.map(RawText::parts).unwrap_or_default(),
            media,
        })
    }
}
