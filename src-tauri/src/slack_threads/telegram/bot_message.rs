//! A Bot API update → what the buffer keeps. Pure. Everything here is someone else's data:
//! text goes through DV-92's converter (`markdown`, escaped by `untrusted`), names become one
//! bounded line, and a shared contact never keeps its phone number (it is not even read).
//!
//! Entity offsets are UTF-16 code units (Bot API). Only `group` / `supergroup` chats count:
//! private chats with the bot and channel posts are dropped.

use super::markdown::{self, Media, Part, DELETED_ACCOUNT};
use crate::slack_threads::untrusted::{self, one_line, NAME_MAX_CHARS};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub is_forum: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub id: i64,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Entity {
    #[serde(rename = "type", default)]
    pub kind: String,
    pub offset: usize,
    pub length: usize,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ReplyRef {
    message_id: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct Named {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    emoji: Option<String>,
    #[serde(default)]
    question: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub message_id: i64,
    pub date: i64,
    #[serde(default)]
    pub edit_date: Option<i64>,
    pub chat: Chat,
    #[serde(default)]
    from: Option<User>,
    #[serde(default)]
    sender_chat: Option<Chat>,
    #[serde(default)]
    message_thread_id: Option<i64>,
    #[serde(default)]
    is_topic_message: Option<bool>,
    #[serde(default)]
    reply_to_message: Option<ReplyRef>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    entities: Vec<Entity>,
    #[serde(default)]
    caption: Option<String>,
    #[serde(default)]
    caption_entities: Vec<Entity>,
    #[serde(default)]
    photo: Option<Value>,
    #[serde(default)]
    animation: Option<Value>,
    #[serde(default)]
    document: Option<Named>,
    #[serde(default)]
    audio: Option<Named>,
    #[serde(default)]
    voice: Option<Value>,
    #[serde(default)]
    video: Option<Value>,
    #[serde(default)]
    video_note: Option<Value>,
    #[serde(default)]
    sticker: Option<Named>,
    #[serde(default)]
    poll: Option<Named>,
    #[serde(default)]
    location: Option<Value>,
    #[serde(default)]
    venue: Option<Value>,
    /// Only the names are read: `phone_number` has no field here, so it is never kept.
    #[serde(default)]
    contact: Option<Named>,
    #[serde(default)]
    forward_origin: Option<Value>,
    #[serde(default)]
    forum_topic_created: Option<Named>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MemberStatus {
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatMemberUpdated {
    pub chat: Chat,
    pub new_chat_member: MemberStatus,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Update {
    #[serde(default)]
    pub message: Option<Message>,
    #[serde(default)]
    pub edited_message: Option<Message>,
    #[serde(default)]
    pub my_chat_member: Option<ChatMemberUpdated>,
}

/// One buffer row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferRow {
    pub message_id: i64,
    pub topic_id: Option<i64>,
    pub reply_to: Option<i64>,
    pub date: i64,
    pub edit_date: Option<i64>,
    pub from_id: Option<String>,
    pub from_name: String,
    /// Escaped mrkdwn; for a "topic created" row, the topic name (one plain line).
    pub text: String,
    pub service: bool,
}

/// Group chats only (D-2).
pub fn is_group(kind: &str) -> bool {
    kind == "group" || kind == "supergroup"
}

/// The id a chat's `t.me/c/<id>` links and DV-92 thread keys use: a supergroup's Bot API id
/// `-100<n>` → `<n>`; a basic group's `-<n>` → `<n>`.
///
/// Known limit (inherited from DV-92's `tg:<peer>` keys): a basic group and a supergroup with the
/// same `<n>` would share a key. Only supergroups have `t.me/c/` links, and a basic group becomes
/// a supergroup (new id) once it gets topics, a public link or 200+ members, so this is accepted
/// rather than changing the keys DV-92 imports already use.
pub fn peer_of(chat_id: i64, kind: &str) -> String {
    let s = chat_id.to_string();
    if kind == "supergroup" {
        if let Some(n) = s.strip_prefix("-100").filter(|n| !n.is_empty()) {
            return n.to_string();
        }
    }
    s.trim_start_matches('-').to_string()
}

/// `text` split by its entities (UTF-16 offsets) into DV-92 parts. Nested or overlapping
/// entities keep the outer one; a range past the end is cut.
pub fn parts(text: &str, entities: &[Entity]) -> Vec<Part> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let slice = |a: usize, b: usize| String::from_utf16_lossy(&units[a.min(units.len())..b.min(units.len())]);
    let mut sorted: Vec<&Entity> = entities.iter().filter(|e| e.length > 0).collect();
    sorted.sort_by_key(|e| e.offset);
    let mut out = Vec::new();
    let mut at = 0usize;
    for e in sorted {
        let (start, end) = (e.offset.min(units.len()), e.offset.saturating_add(e.length).min(units.len()));
        if start < at || start >= end {
            continue;
        }
        if start > at {
            out.push(Part::plain(&slice(at, start)));
        }
        let kind = match e.kind.as_str() {
            "text_mention" => "mention_name",
            k => k,
        };
        out.push(Part { kind: kind.into(), text: slice(start, end), href: e.url.clone() });
        at = end;
    }
    if at < units.len() {
        out.push(Part::plain(&slice(at, units.len())));
    }
    out
}

fn full_name(first: &str, last: Option<&str>) -> String {
    let name = match last.map(str::trim).filter(|l| !l.is_empty()) {
        Some(l) => format!("{} {l}", first.trim()),
        None => first.trim().to_string(),
    };
    one_line(&name, NAME_MAX_CHARS)
}

fn media(m: &Message) -> Option<Media> {
    let file = |n: &Option<Named>| n.as_ref().and_then(|n| n.file_name.as_deref()).and_then(markdown::base_name);
    if m.photo.is_some() {
        Some(Media::Photo(None))
    } else if m.animation.is_some() {
        Some(Media::Animation)
    } else if m.document.is_some() {
        Some(Media::File(file(&m.document)))
    } else if m.audio.is_some() {
        Some(Media::File(file(&m.audio)))
    } else if m.voice.is_some() {
        Some(Media::Voice)
    } else if m.video.is_some() || m.video_note.is_some() {
        Some(Media::Video)
    } else if let Some(s) = &m.sticker {
        Some(Media::Sticker(s.emoji.clone()))
    } else if let Some(p) = &m.poll {
        Some(Media::Poll(one_line(p.question.as_deref().unwrap_or(""), NAME_MAX_CHARS)))
    } else if m.location.is_some() || m.venue.is_some() {
        Some(Media::Location)
    } else {
        m.contact
            .as_ref()
            .map(|c| Media::Contact(full_name(c.first_name.as_deref().unwrap_or(""), c.last_name.as_deref())))
    }
}

/// `Forwarded from …`: the original author's name as the origin gives it.
fn forwarded(origin: &Value) -> Option<String> {
    let s = |v: &Value| v.as_str().map(str::to_string);
    let name = match origin.get("type")?.as_str()? {
        "user" => {
            let u = origin.get("sender_user")?;
            full_name(u.get("first_name").and_then(Value::as_str).unwrap_or(""), u.get("last_name").and_then(Value::as_str))
        }
        "hidden_user" => s(origin.get("sender_user_name")?)?,
        "chat" => s(origin.get("sender_chat")?.get("title")?)?,
        "channel" => s(origin.get("chat")?.get("title")?)?,
        _ => return None,
    };
    Some(name)
}

/// The forum topic a message belongs to (`None`: not a forum topic, or "General").
fn topic(m: &Message) -> Option<i64> {
    m.message_thread_id.filter(|_| m.is_topic_message == Some(true))
}

/// The buffer row of a group message, or `None` when there is nothing to keep (a service
/// message other than "topic created", an empty message).
pub fn buffer_row(m: &Message) -> Option<BufferRow> {
    let topic_id = topic(m);
    let from_id = m.from.as_ref().map(|u| u.id.to_string());
    let from_name = match (&m.sender_chat, &m.from) {
        (Some(c), _) => one_line(c.title.as_deref().unwrap_or(DELETED_ACCOUNT), NAME_MAX_CHARS),
        (None, Some(u)) => full_name(&u.first_name, u.last_name.as_deref()),
        (None, None) => DELETED_ACCOUNT.to_string(),
    };
    if let Some(created) = &m.forum_topic_created {
        return Some(BufferRow {
            message_id: m.message_id,
            topic_id: Some(m.message_id),
            reply_to: None,
            date: m.date,
            edit_date: None,
            from_id,
            from_name,
            text: one_line(created.name.as_deref().unwrap_or(""), NAME_MAX_CHARS),
            service: true,
        });
    }
    let (text, entities) = match (&m.text, &m.caption) {
        (Some(t), _) => (t.as_str(), m.entities.as_slice()),
        (None, Some(c)) => (c.as_str(), m.caption_entities.as_slice()),
        (None, None) => ("", &[][..]),
    };
    let fwd = m.forward_origin.as_ref().and_then(forwarded);
    let body = untrusted::text(&markdown::message(fwd.as_deref(), media(m).as_ref(), &parts(text, entities)));
    if body.trim().is_empty() {
        return None;
    }
    // In a forum, a message that replies to nothing points at the topic's first message.
    let reply_to = m.reply_to_message.as_ref().map(|r| r.message_id).filter(|r| Some(*r) != topic_id);
    Some(BufferRow {
        message_id: m.message_id,
        topic_id,
        reply_to,
        date: m.date,
        edit_date: m.edit_date,
        from_id,
        from_name,
        text: body,
        service: false,
    })
}
