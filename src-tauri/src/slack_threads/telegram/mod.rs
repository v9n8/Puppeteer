//! Telegram threads (read only; nothing is ever sent to Telegram).
//!
//! A Telegram Desktop JSON export (`result.json`) is picked in the app: the user
//! chooses reply chains (or a whole forum topic), each becomes a
//! `source='telegram'` thread keyed `tg:<peer>[:<topic>]` + `<date>.<id:010>`.
//! The import hands each thread to the job as a [`crate::slack_threads::fetched::FetchedThread`]
//! (the job stays the only writer); without that hand-off a Telegram thread has
//! nothing to fetch and asks for the file again (`reimport_required`). The
//! file's path is never stored.
//!
//! - `export`: read + parse the file (size and type checks first)
//! - `threads`: reply chains and forum topics (pure)
//! - `markdown`: message parts → escaped mrkdwn (pure)
//! - `import`: inspect / import / Channels list
//! - `source`: the job's Telegram arm, refresh and restart rules
//!
//! A bot the user adds (Bot API, read only) feeds threads live instead:
//! - `bot_api`: the client (`getMe`, `getUpdates` only); `bot_tokens`: the token store
//! - `bot_poll`: one long-poll loop per bot while the app runs and the prop is on
//! - `bot_message`, `bot_store`: updates → the chats and the 30-day buffer
//! - `bot_threads`: buffer → threads (add by link / pick, refresh); `bot_link`: `t.me` links
//! - `bots`: add / validate / remove / watch, behind the commands

pub mod bot_api;
pub mod bot_link;
pub mod bot_message;
pub mod bot_poll;
pub mod bot_store;
pub mod bot_threads;
pub mod bot_tokens;
pub mod bots;
pub mod export;
pub mod import;
pub mod markdown;
pub mod source;
pub mod threads;

/// Largest export read: 200 MB (this size itself is accepted).
pub const MAX_FILE_BYTES: u64 = 209_715_200;

pub const TELEGRAM_BAD_FILE: &str = "telegram_bad_file";
pub const TELEGRAM_TOO_LARGE: &str = "telegram_too_large";
pub const TELEGRAM_READ_FAILED: &str = "telegram_read_failed";
pub const TELEGRAM_FILE_CHANGED: &str = "telegram_file_changed";
/// A Telegram thread is updated by importing the file again.
pub const REIMPORT_REQUIRED: &str = "reimport_required";

pub const TELEGRAM_INVALID_TOKEN: &str = "telegram_invalid_token";
pub const TELEGRAM_NETWORK: &str = "telegram_network";
pub const TELEGRAM_BOT_CONFLICT: &str = "telegram_bot_conflict";
pub const TELEGRAM_INVALID_LINK: &str = "telegram_invalid_link";
pub const TELEGRAM_CHAT_NOT_WATCHED: &str = "telegram_chat_not_watched";
pub const TELEGRAM_MESSAGE_NOT_FOUND: &str = "telegram_message_not_found";
/// Warning of a bot-fed thread whose chat no bot watches any more.
pub const TELEGRAM_NOT_WATCHED: &str = "telegram_not_watched";
/// The OS secret store refused a token write (detail: the store's name).
pub const SECRET_STORE_UNAVAILABLE: &str = "secret_store_unavailable";
pub const NO_TOKEN: &str = "telegram_no_token";

/// Channel key of a chat (`tg:<peer>`) or of one of its forum topics.
pub fn channel_key(peer: &str, topic: Option<i64>) -> String {
    match topic {
        Some(t) => format!("tg:{peer}:{t}"),
        None => format!("tg:{peer}"),
    }
}

/// `tg:<peer>` of a thread's channel key (`tg:<peer>:<topic>` included).
pub fn chat_key(channel_id: &str) -> Option<String> {
    let rest = channel_id.strip_prefix("tg:")?;
    let peer = rest.split(':').next().filter(|p| !p.is_empty())?;
    Some(format!("tg:{peer}"))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod bot_tests;
#[cfg(test)]
mod bot_unit_tests;
