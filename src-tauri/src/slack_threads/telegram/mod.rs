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
