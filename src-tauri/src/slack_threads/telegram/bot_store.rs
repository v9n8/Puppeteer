//! The `telegram_*` tables: bots, the group chats each bot has seen, and the 30-day buffer of
//! watched chats. Only the poller and the bot commands write here; threads are written by the
//! job (from this buffer, `bot_threads`).
//!
//! - A chat starts `pending`; only a `watched` chat keeps messages, and only those dated from
//!   the moment it was watched. "Ignore" / "Stop watching" delete the chat's buffer.
//! - A batch of updates and the next offset commit in one transaction: a failure keeps both.
//! - Gap rule: a successful poll more than 24 h after the previous one marks the bot's watched
//!   chats for 7 days ("messages may be missing").
//! - Anyone can add a public bot to a group: a bot keeps at most [`MAX_PENDING_CHATS`] pending
//!   chats; a new chat past that is not recorded (known chats still update).

use super::bot_message::{buffer_row, is_group, peer_of, Chat, Update};
use crate::db::Db;
use crate::slack_threads::untrusted::{one_line, NAME_MAX_CHARS};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;

pub const PENDING: &str = "pending";
pub const WATCHED: &str = "watched";
pub const IGNORED: &str = "ignored";

/// Buffer retention.
pub const KEEP_DAYS: i64 = 30;
/// A gap longer than this between two successful polls may have lost updates (Telegram keeps
/// them 24 h).
pub const GAP_HOURS: i64 = 24;
/// How long a chat shows the gap warning.
pub const GAP_WARNING_DAYS: i64 = 7;
/// Pending chats kept per bot; watching or ignoring one frees a place.
pub const MAX_PENDING_CHATS: i64 = 100;
/// `watched_at` is this machine's clock, a message `date` Telegram's: a clock up to this many
/// seconds fast still keeps the messages sent right after Watch.
pub const WATCH_CLOCK_SLACK_SECS: i64 = 60;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BotRow {
    pub id: String,
    pub username: String,
    pub last_update_at: Option<String>,
    pub last_error: Option<String>,
    pub stopped: bool,
    pub watched: u32,
    pub pending: u32,
    /// The pending cap is reached: a new group the bot joins is not listed (P-2).
    pub pending_full: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatRow {
    pub chat_id: i64,
    pub peer: String,
    pub title: String,
    pub username: Option<String>,
    pub is_forum: bool,
    pub state: String,
    pub watched_at: Option<i64>,
    pub left: bool,
    pub gap_warning: bool,
}

/// A message a batch stored or changed (to refresh the threads that hold it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub bot_id: String,
    pub chat_id: i64,
    pub peer: String,
    pub message_id: i64,
    pub reply_to: Option<i64>,
    pub topic_id: Option<i64>,
}

pub async fn upsert_bot(db: &Db, id: &str, username: &str, now: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO telegram_bots (id, username, added_at) VALUES (?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET username = excluded.username, stopped = 0, last_error = NULL",
    )
    .bind(id)
    .bind(username)
    .bind(now.to_rfc3339())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn bot_exists(db: &Db, id: &str) -> sqlx::Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telegram_bots WHERE id = ?").bind(id).fetch_one(db).await?;
    Ok(n > 0)
}

/// Bots whose loop should run (not stopped by a revoked token).
pub async fn bots_to_poll(db: &Db) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT id FROM telegram_bots WHERE stopped = 0 ORDER BY added_at, id").fetch_all(db).await
}

pub async fn offset(db: &Db, id: &str) -> sqlx::Result<i64> {
    Ok(sqlx::query_scalar("SELECT next_offset FROM telegram_bots WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .unwrap_or(0))
}

/// `last_error` (a code, or `None` to clear); `stop`: the loop stays off until Validate.
pub async fn set_error(db: &Db, id: &str, code: Option<&str>, stop: bool) -> sqlx::Result<()> {
    sqlx::query("UPDATE telegram_bots SET last_error = ?, stopped = CASE WHEN ? THEN 1 ELSE stopped END WHERE id = ?")
        .bind(code)
        .bind(stop)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

fn clean_username(u: Option<&str>) -> Option<String> {
    u.filter(|u| !u.is_empty() && u.len() <= 32 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .map(str::to_string)
}

/// Insert or refresh a chat; its `(state, watched_at)`, or `None` for a new chat over the
/// pending cap (not recorded).
async fn upsert_chat(
    tx: &mut sqlx::SqliteConnection,
    bot_id: &str,
    chat: &Chat,
) -> sqlx::Result<Option<(String, Option<i64>)>> {
    let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telegram_bot_chats WHERE bot_id = ? AND chat_id = ?")
        .bind(bot_id)
        .bind(chat.id)
        .fetch_one(&mut *tx)
        .await?;
    if known == 0 {
        let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telegram_bot_chats WHERE bot_id = ? AND state = 'pending'")
            .bind(bot_id)
            .fetch_one(&mut *tx)
            .await?;
        if pending >= MAX_PENDING_CHATS {
            return Ok(None);
        }
    }
    sqlx::query(
        "INSERT INTO telegram_bot_chats (bot_id, chat_id, peer, title, username, is_forum) VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT(bot_id, chat_id) DO UPDATE SET peer = excluded.peer, title = excluded.title, \
         username = excluded.username, is_forum = excluded.is_forum",
    )
    .bind(bot_id)
    .bind(chat.id)
    .bind(peer_of(chat.id, &chat.kind))
    .bind(one_line(chat.title.as_deref().unwrap_or(""), NAME_MAX_CHARS))
    .bind(clean_username(chat.username.as_deref()))
    .bind(chat.is_forum.unwrap_or(false))
    .execute(&mut *tx)
    .await?;
    sqlx::query_as("SELECT state, watched_at FROM telegram_bot_chats WHERE bot_id = ? AND chat_id = ?")
        .bind(bot_id)
        .bind(chat.id)
        .fetch_optional(&mut *tx)
        .await
}

/// Apply one `getUpdates` answer in order and move the offset past it, in one transaction
/// (IMMEDIATE: it reads first).
pub async fn apply_batch(db: &Db, bot_id: &str, updates: &[Value], now: DateTime<Utc>) -> sqlx::Result<Vec<Changed>> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let mut last: Option<i64> = None;
    let mut changed = Vec::new();
    let mut capped = 0usize;
    let now_text = now.to_rfc3339();
    for raw in updates {
        let Some(update_id) = raw.get("update_id").and_then(Value::as_i64) else { continue };
        last = Some(last.map_or(update_id, |l| l.max(update_id)));
        // A shape this build cannot read is skipped, never retried forever.
        let Ok(update) = serde_json::from_value::<Update>(raw.clone()) else { continue };
        if let Some(member) = update.my_chat_member.filter(|m| is_group(&m.chat.kind)) {
            if upsert_chat(&mut tx, bot_id, &member.chat).await?.is_none() {
                capped += 1;
                continue;
            }
            let gone = matches!(member.new_chat_member.status.as_str(), "left" | "kicked");
            sqlx::query("UPDATE telegram_bot_chats SET left_at = ? WHERE bot_id = ? AND chat_id = ?")
                .bind(gone.then(|| now_text.clone()))
                .bind(bot_id)
                .bind(member.chat.id)
                .execute(&mut *tx)
                .await?;
        }
        for m in [update.message, update.edited_message].into_iter().flatten() {
            if !is_group(&m.chat.kind) {
                continue;
            }
            let Some((state, watched_at)) = upsert_chat(&mut tx, bot_id, &m.chat).await? else {
                capped += 1;
                continue;
            };
            if state != WATCHED || watched_at.is_none_or(|w| m.date < w - WATCH_CLOCK_SLACK_SECS) {
                continue;
            }
            let Some(row) = buffer_row(&m) else { continue };
            sqlx::query(
                "INSERT INTO telegram_bot_messages (bot_id, chat_id, message_id, topic_id, reply_to, date, edit_date, \
                 from_id, from_name, text_mrkdwn, service, received_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT(bot_id, chat_id, message_id) DO UPDATE SET topic_id = excluded.topic_id, \
                 reply_to = excluded.reply_to, edit_date = excluded.edit_date, from_id = excluded.from_id, \
                 from_name = excluded.from_name, text_mrkdwn = excluded.text_mrkdwn, service = excluded.service",
            )
            .bind(bot_id)
            .bind(m.chat.id)
            .bind(row.message_id)
            .bind(row.topic_id)
            .bind(row.reply_to)
            .bind(row.date)
            .bind(row.edit_date)
            .bind(&row.from_id)
            .bind(&row.from_name)
            .bind(&row.text)
            .bind(row.service)
            .bind(&now_text)
            .execute(&mut *tx)
            .await?;
            if !row.service {
                changed.push(Changed {
                    bot_id: bot_id.to_string(),
                    chat_id: m.chat.id,
                    peer: peer_of(m.chat.id, &m.chat.kind),
                    message_id: row.message_id,
                    reply_to: row.reply_to,
                    topic_id: row.topic_id,
                });
            }
        }
    }
    if let Some(last) = last {
        sqlx::query("UPDATE telegram_bots SET next_offset = ? WHERE id = ?")
            .bind(last + 1)
            .bind(bot_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if capped > 0 {
        // Ids and counts only: chat titles are someone else's data.
        tracing::info!(event = "telegram_pending_cap", bot_id, skipped = capped, cap = MAX_PENDING_CHATS);
    }
    Ok(changed)
}

/// Whether the time between two successful polls may have lost updates (strictly over 24 h).
pub fn has_gap(prev_ok: Option<&str>, now: DateTime<Utc>) -> bool {
    prev_ok
        .and_then(|p| DateTime::parse_from_rfc3339(p).ok())
        .is_some_and(|p| now.signed_duration_since(p.with_timezone(&Utc)) > Duration::hours(GAP_HOURS))
}

/// After a successful `getUpdates`: the gap rule, then the bot's poll marks.
pub async fn record_ok_poll(db: &Db, bot_id: &str, had_updates: bool, now: DateTime<Utc>) -> sqlx::Result<()> {
    let prev: Option<String> = sqlx::query_scalar("SELECT last_ok_poll_at FROM telegram_bots WHERE id = ?")
        .bind(bot_id)
        .fetch_optional(db)
        .await?
        .flatten();
    if has_gap(prev.as_deref(), now) {
        sqlx::query("UPDATE telegram_bot_chats SET gap_until = ? WHERE bot_id = ? AND state = 'watched'")
            .bind((now + Duration::days(GAP_WARNING_DAYS)).to_rfc3339())
            .bind(bot_id)
            .execute(db)
            .await?;
    }
    sqlx::query(
        "UPDATE telegram_bots SET last_ok_poll_at = ?, last_error = NULL, \
         last_update_at = CASE WHEN ? THEN ? ELSE last_update_at END WHERE id = ?",
    )
    .bind(now.to_rfc3339())
    .bind(had_updates)
    .bind(now.to_rfc3339())
    .bind(bot_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Watch (messages dated from now on are kept; an already watched chat keeps its start) or
/// ignore (its buffer is deleted). `false` when the chat is unknown.
pub async fn set_chat_state(db: &Db, bot_id: &str, chat_id: i64, state: &str, now: DateTime<Utc>) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let r = if state == WATCHED {
        // All numbered: sqlx counts a plain `?` from 1 on its own, so after `?1` it would bind
        // `now` again to the first plain `?` (sqlx-sqlite `arguments.rs`).
        sqlx::query(
            "UPDATE telegram_bot_chats SET watched_at = CASE WHEN state = 'watched' THEN COALESCE(watched_at, ?1) ELSE ?1 END, \
             state = 'watched' WHERE bot_id = ?2 AND chat_id = ?3",
        )
        .bind(now.timestamp())
    } else {
        sqlx::query("UPDATE telegram_bot_chats SET state = 'ignored', watched_at = NULL, gap_until = NULL WHERE bot_id = ? AND chat_id = ?")
    }
    .bind(bot_id)
    .bind(chat_id)
    .execute(&mut *tx)
    .await?;
    if state != WATCHED {
        sqlx::query("DELETE FROM telegram_bot_messages WHERE bot_id = ? AND chat_id = ?")
            .bind(bot_id)
            .bind(chat_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(r.rows_affected() > 0)
}

/// Drop buffer rows dated more than 30 days before `now`.
pub async fn purge(db: &Db, now: DateTime<Utc>) -> sqlx::Result<u64> {
    let cut = (now - Duration::days(KEEP_DAYS)).timestamp();
    Ok(sqlx::query("DELETE FROM telegram_bot_messages WHERE date < ?").bind(cut).execute(db).await?.rows_affected())
}

pub async fn list_bots(db: &Db) -> sqlx::Result<Vec<BotRow>> {
    let rows: Vec<(String, String, Option<String>, Option<String>, bool, i64, i64)> = sqlx::query_as(
        "SELECT b.id, b.username, b.last_update_at, b.last_error, b.stopped, \
         (SELECT COUNT(*) FROM telegram_bot_chats c WHERE c.bot_id = b.id AND c.state = 'watched'), \
         (SELECT COUNT(*) FROM telegram_bot_chats c WHERE c.bot_id = b.id AND c.state = 'pending') \
         FROM telegram_bots b ORDER BY b.added_at, b.id",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, username, last_update_at, last_error, stopped, watched, pending)| BotRow {
            id,
            username,
            last_update_at,
            last_error,
            stopped,
            watched: watched as u32,
            pending: pending as u32,
            pending_full: pending >= MAX_PENDING_CHATS,
        })
        .collect())
}

pub async fn list_chats(db: &Db, bot_id: &str, now: DateTime<Utc>) -> sqlx::Result<Vec<ChatRow>> {
    type Row = (i64, String, String, Option<String>, bool, String, Option<i64>, Option<String>, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT chat_id, peer, title, username, is_forum, state, watched_at, left_at, gap_until \
         FROM telegram_bot_chats WHERE bot_id = ? \
         ORDER BY CASE state WHEN 'pending' THEN 0 WHEN 'watched' THEN 1 ELSE 2 END, title, chat_id",
    )
    .bind(bot_id)
    .fetch_all(db)
    .await?;
    let until = |g: &str| DateTime::parse_from_rfc3339(g).is_ok_and(|g| g.with_timezone(&Utc) > now);
    Ok(rows
        .into_iter()
        .map(|(chat_id, peer, title, username, is_forum, state, watched_at, left_at, gap_until)| ChatRow {
            chat_id,
            peer,
            title,
            username,
            is_forum,
            gap_warning: state == WATCHED && gap_until.as_deref().is_some_and(until),
            state,
            watched_at,
            left: left_at.is_some(),
        })
        .collect())
}

/// The bot's rows in all three tables (threads already added stay).
pub async fn delete_bot(db: &Db, id: &str) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    for sql in [
        "DELETE FROM telegram_bot_messages WHERE bot_id = ?",
        "DELETE FROM telegram_bot_chats WHERE bot_id = ?",
        "DELETE FROM telegram_bots WHERE id = ?",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await
}
