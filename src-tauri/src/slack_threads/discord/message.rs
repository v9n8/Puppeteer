//! Discord message JSON → the source-neutral rows the job stores (`FetchedMessage`,
//! `FetchedUser`, `RemoteFile`). Pure. Names are someone else's data: one line, escaped in
//! text; webhook messages keep their posted name and get no user id.

use super::api::{opt_snowflake, snowflake};
use super::markdown::{to_mrkdwn, Names};
use super::snowflake_ts;
use crate::slack_threads::fetched::{FetchedMessage, FetchedUser};
use crate::slack_threads::files::RemoteFile;
use crate::slack_threads::untrusted::{escape, link, one_line, NAME_MAX_CHARS};
use serde::Deserialize;

/// Kept message types: default, reply, slash command, context-menu command. The thread
/// starter stub (21) and system messages (joins, pins, renames…) are dropped.
pub const KEPT_TYPES: [u8; 4] = [0, 19, 20, 23];

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Author {
    #[serde(default, deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bot: bool,
}

impl Author {
    /// `global_name`, else `username`, as one line.
    pub fn shown_name(&self) -> String {
        let n = self.global_name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&self.username);
        one_line(n, NAME_MAX_CHARS)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Attachment {
    #[serde(deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Embed {
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sticker {
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PollText {
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Poll {
    #[serde(default)]
    pub question: PollText,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    #[serde(deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(rename = "type", default)]
    pub kind: u8,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub author: Option<Author>,
    #[serde(default, deserialize_with = "opt_snowflake")]
    pub webhook_id: Option<u64>,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub embeds: Vec<Embed>,
    #[serde(default)]
    pub sticker_items: Vec<Sticker>,
    #[serde(default)]
    pub poll: Option<Poll>,
    #[serde(default)]
    pub mentions: Vec<Author>,
}

impl Message {
    pub fn is_kept(&self) -> bool {
        KEPT_TYPES.contains(&self.kind)
    }

    /// The author as a user row; `None` for a webhook (its name is per message).
    pub(in crate::slack_threads) fn user(&self, cdn_base: &str) -> Option<FetchedUser> {
        if self.webhook_id.is_some() {
            return None;
        }
        self.author.as_ref().filter(|a| a.id != 0).map(|a| user_of(a, cdn_base))
    }
}

/// `<cdn>avatars/<user>/<hash>.png`, when the hash is a plain token.
pub fn avatar_url(cdn_base: &str, user: u64, hash: Option<&str>) -> Option<String> {
    let h = hash.filter(|h| !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))?;
    Some(format!("{cdn_base}avatars/{user}/{h}.png"))
}

pub(in crate::slack_threads) fn user_of(a: &Author, cdn_base: &str) -> FetchedUser {
    FetchedUser {
        user_id: a.id.to_string(),
        display_name: Some(a.shown_name()),
        real_name: Some(one_line(&a.username, NAME_MAX_CHARS)).filter(|n| !n.is_empty()),
        avatar_url: avatar_url(cdn_base, a.id, a.avatar.as_deref()),
        is_bot: a.bot,
    }
}

/// `<unix secs>.000000` of an RFC 3339 time (display only).
fn edited_ts(t: Option<&str>) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(t?).ok()?;
    Some(format!("{}.000000", at.timestamp()))
}

fn embed_text(e: &Embed, names: &Names) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(t) = e.title.as_deref().filter(|t| !t.trim().is_empty()) {
        lines.push(escape(&one_line(t, 256)));
    }
    if let Some(d) = e.description.as_deref().filter(|d| !d.trim().is_empty()) {
        lines.push(to_mrkdwn(d, names));
    }
    if let Some(u) = e.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        let web = u.to_ascii_lowercase().starts_with("https://") || u.to_ascii_lowercase().starts_with("http://");
        lines.push(if web { link(u, u) } else { escape(u) });
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The stored text: content, then (for a message without text, or a bot's rich embed) its
/// embeds, then sticker and poll placeholders. Attachments are listed as files.
pub fn text_of(m: &Message, names: &Names) -> String {
    let mut parts = Vec::new();
    let body = to_mrkdwn(&m.content, names);
    let empty = body.trim().is_empty();
    if !empty {
        parts.push(body);
    }
    for e in &m.embeds {
        // Link previews repeat what the text already shows.
        if empty || e.kind.as_deref() == Some("rich") {
            parts.extend(embed_text(e, names));
        }
    }
    for s in &m.sticker_items {
        parts.push(format!("[sticker] {}", escape(&one_line(&s.name, NAME_MAX_CHARS))));
    }
    if let Some(q) = m.poll.as_ref().and_then(|p| p.question.text.as_deref()) {
        parts.push(format!("[poll] {}", escape(&one_line(q, 300))));
    }
    parts.join("\n")
}

pub fn files_of(m: &Message, ts: &str) -> Vec<RemoteFile> {
    m.attachments
        .iter()
        .filter(|a| a.url.is_some())
        .map(|a| RemoteFile {
            slack_file_id: format!("dc{}", a.id),
            message_ts: ts.to_string(),
            name: if a.filename.is_empty() { format!("file-{}", a.id) } else { a.filename.clone() },
            title: None,
            mime: a.content_type.clone(),
            filetype: a.filename.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()),
            size: a.size,
            remote_updated: None,
            permalink: None,
            width: a.width,
            height: a.height,
            mode: None,
            url: a.url.clone(),
        })
        .collect()
}

/// One message as the job stores it.
pub(in crate::slack_threads) fn to_fetched(m: &Message, names: &Names, cdn_base: &str) -> FetchedMessage {
    let ts = snowflake_ts(m.id);
    let webhook = m.webhook_id.map(|w| (w, m.author.clone().unwrap_or_default()));
    FetchedMessage {
        user_id: match &webhook {
            Some(_) => None,
            None => m.author.as_ref().filter(|a| a.id != 0).map(|a| a.id.to_string()),
        },
        bot_id: webhook.as_ref().map(|(w, _)| w.to_string()),
        author_name: webhook.as_ref().map(|(_, a)| one_line(&a.username, NAME_MAX_CHARS)),
        author_icon_url: webhook.as_ref().and_then(|(_, a)| avatar_url(cdn_base, a.id, a.avatar.as_deref())),
        subtype: None,
        text: text_of(m, names),
        edited_ts: edited_ts(m.edited_timestamp.as_deref()),
        reactions: Vec::new(),
        files: files_of(m, &ts),
        ts,
    }
}
