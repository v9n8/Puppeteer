//! Threads from a bot's buffer. A thread a bot feeds is a `source='telegram'` row with DV-92's
//! key (`tg:<peer>[:<topic>]` + `<root date>.<root id:010>`) and a `t.me` link in `thread_url`
//! (the "bot-fed" mark). The job builds its [`FetchedThread`] here, from the stored messages
//! plus every buffered reply to them, and keeps what the buffer lacks (`keep_missing`).
//!
//! - Add: by a `t.me` link or a pick from the recent chains; any message of a chain yields the
//!   chain from its earliest known ancestor; a topic id (or "whole topic") yields the topic.
//! - After a batch, the rows holding a changed message (or its parent) are queued again.

use super::bot_link;
use super::import::{upsert_row, TelegramChain, TelegramTopic};
use super::threads::{self, Node};
use super::{channel_key, TELEGRAM_CHAT_NOT_WATCHED, TELEGRAM_INVALID_LINK, TELEGRAM_MESSAGE_NOT_FOUND};
use crate::db::Db;
use crate::slack_threads::fetched::{FetchedMessage, FetchedThread, FetchedUser};
use crate::slack_threads::link::ThreadLink;
use crate::slack_threads::slack_fetch::MAX_MESSAGES;
use crate::slack_threads::store::{self, AddSlackThreadResult};
use crate::slack_threads::{CodedError, SlackThreadsState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::bot_store::Changed;

/// Longest root preview sent to the dialog (it shows the first line, ≤ 120).
const ROOT_TEXT_MAX_CHARS: usize = 500;

#[derive(Debug, Clone, sqlx::FromRow)]
struct Buffered {
    message_id: i64,
    topic_id: Option<i64>,
    reply_to: Option<i64>,
    date: i64,
    edit_date: Option<i64>,
    from_id: Option<String>,
    from_name: Option<String>,
    text_mrkdwn: String,
    service: bool,
}

/// A watched chat: `(bot_id, chat_id, peer, title)`.
type Watched = (String, i64, String, String);

async fn load(db: &Db, bot_id: &str, chat_id: i64) -> sqlx::Result<Vec<Buffered>> {
    sqlx::query_as(
        "SELECT message_id, topic_id, reply_to, date, edit_date, from_id, from_name, text_mrkdwn, service \
         FROM telegram_bot_messages WHERE bot_id = ? AND chat_id = ? ORDER BY date, message_id",
    )
    .bind(bot_id)
    .bind(chat_id)
    .fetch_all(db)
    .await
}

/// The first watched chat of any bot for `peer`.
pub async fn watched_by_peer(db: &Db, peer: &str) -> sqlx::Result<Option<Watched>> {
    sqlx::query_as(
        "SELECT bot_id, chat_id, peer, title FROM telegram_bot_chats WHERE peer = ? AND state = 'watched' \
         ORDER BY watched_at, bot_id LIMIT 1",
    )
    .bind(peer)
    .fetch_optional(db)
    .await
}

async fn watched_by_username(db: &Db, username: &str) -> sqlx::Result<Option<Watched>> {
    sqlx::query_as(
        "SELECT bot_id, chat_id, peer, title FROM telegram_bot_chats \
         WHERE lower(username) = lower(?) AND state = 'watched' ORDER BY watched_at, bot_id LIMIT 1",
    )
    .bind(username)
    .fetch_optional(db)
    .await
}

async fn watched_chat(db: &Db, bot_id: &str, chat_id: i64) -> sqlx::Result<Option<Watched>> {
    sqlx::query_as(
        "SELECT bot_id, chat_id, peer, title FROM telegram_bot_chats \
         WHERE bot_id = ? AND chat_id = ? AND state = 'watched'",
    )
    .bind(bot_id)
    .bind(chat_id)
    .fetch_optional(db)
    .await
}

/// `tg:<peer>[:<topic>]` → `(peer, topic)`.
pub fn split_key(channel_id: &str) -> Option<(String, Option<i64>)> {
    let rest = channel_id.strip_prefix("tg:")?;
    let mut it = rest.splitn(2, ':');
    let peer = it.next().filter(|p| !p.is_empty())?.to_string();
    let topic = match it.next() {
        Some(t) => Some(t.parse().ok()?),
        None => None,
    };
    Some((peer, topic))
}

/// The message id a `ts` (`<date>.<id:010>`) ends with.
fn id_of_ts(ts: &str) -> Option<i64> {
    ts.rsplit_once('.').and_then(|(_, id)| id.parse().ok())
}

/// The `thread_url` mark of a bot-fed thread.
pub fn canonical_url(peer: &str, topic: Option<i64>, root: i64) -> String {
    match topic {
        Some(t) if t != root => format!("https://t.me/c/{peer}/{t}/{root}"),
        _ => format!("https://t.me/c/{peer}/{root}"),
    }
}

fn nodes(buf: &[Buffered]) -> Vec<Node> {
    buf.iter()
        .filter(|b| !b.service)
        .map(|b| Node { id: b.message_id, reply_to: b.reply_to, date: b.date, service: false, topic_start: false })
        .collect()
}

fn topic_name(buf: &[Buffered], topic: i64) -> Option<String> {
    buf.iter()
        .find(|b| b.service && b.message_id == topic)
        .map(|b| b.text_mrkdwn.clone())
        .filter(|n| !n.trim().is_empty())
}

/// Messages of a chain: `seed` plus every buffered reply to a member, until nothing is added.
fn chain_members(buf: &[Buffered], seed: HashSet<i64>) -> HashSet<i64> {
    let mut set = seed;
    loop {
        let before = set.len();
        for b in buf.iter().filter(|b| !b.service) {
            if b.reply_to.is_some_and(|r| set.contains(&r)) {
                set.insert(b.message_id);
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

/// The thread of a bot-fed row from the buffer, or `None` when no bot watches its chat.
pub(in crate::slack_threads) async fn from_buffer(
    db: &Db,
    thread_id: &str,
    channel_id: &str,
    thread_ts: &str,
) -> sqlx::Result<Option<FetchedThread>> {
    let (Some((peer, topic)), Some(root)) = (split_key(channel_id), id_of_ts(thread_ts)) else {
        return Ok(None);
    };
    let Some((bot_id, chat_id, _, title)) = watched_by_peer(db, &peer).await? else {
        return Ok(None);
    };
    let buf = load(db, &bot_id, chat_id).await?;
    let ids: HashSet<i64> = if topic == Some(root) {
        buf.iter().filter(|b| !b.service && b.topic_id == topic).map(|b| b.message_id).collect()
    } else {
        let stored: Vec<String> = sqlx::query_scalar("SELECT ts FROM slack_messages WHERE thread_id = ?")
            .bind(thread_id)
            .fetch_all(db)
            .await?;
        let mut seed: HashSet<i64> = stored.iter().filter_map(|ts| id_of_ts(ts)).collect();
        seed.insert(root);
        chain_members(&buf, seed)
    };
    let picked: Vec<&Buffered> = buf.iter().filter(|b| !b.service && ids.contains(&b.message_id)).collect();
    let truncated = picked.len() > MAX_MESSAGES;
    let mut users: BTreeMap<String, String> = BTreeMap::new();
    let messages: Vec<FetchedMessage> = picked
        .iter()
        .take(MAX_MESSAGES)
        .map(|b| {
            if let (Some(uid), Some(name)) = (&b.from_id, &b.from_name) {
                users.entry(uid.clone()).or_insert_with(|| name.clone());
            }
            FetchedMessage {
                ts: threads::ts_of(b.date, b.message_id),
                user_id: b.from_id.clone(),
                bot_id: None,
                author_name: b.from_name.clone(),
                author_icon_url: None,
                subtype: None,
                text: b.text_mrkdwn.clone(),
                edited_ts: b.edit_date.map(|e| threads::ts_of(e, b.message_id)),
                reactions: Vec::new(),
                files: Vec::new(),
            }
        })
        .collect();
    // A topic whose name is unknown keeps the row's name; an empty one, not the key.
    let row_channel: Option<Option<String>> = sqlx::query_scalar("SELECT channel FROM slack_threads WHERE id = ?")
        .bind(thread_id)
        .fetch_optional(db)
        .await?;
    let channel_name = match topic.and_then(|t| topic_name(&buf, t)) {
        Some(name) => Some(name),
        None if row_channel.flatten().is_none() => Some(String::new()),
        None => None,
    };
    Ok(Some(FetchedThread {
        team_id: "telegram".into(),
        team_name: title,
        channel_name,
        link: ThreadLink {
            host: "t.me".into(),
            channel_id: channel_id.to_string(),
            message_ts: thread_ts.to_string(),
            thread_ts: thread_ts.to_string(),
            canonical_url: canonical_url(&peer, topic, root),
        },
        messages,
        users: users
            .into_iter()
            .map(|(user_id, name)| FetchedUser {
                user_id,
                display_name: Some(name),
                real_name: None,
                avatar_url: None,
                is_bot: false,
            })
            .collect(),
        users_always: true,
        files_ok: false,
        truncated,
        keep_missing: true,
    }))
}

/// Longest reply path walked up the buffer for one changed message.
const MAX_ANCESTORS: usize = 200;

/// `message` and its ancestors in the buffer (parent, grandparent, …), cycle-safe.
async fn buffered_ancestors(db: &Db, c: &Changed) -> sqlx::Result<Vec<i64>> {
    let mut out = vec![c.message_id];
    let mut next = c.reply_to;
    while let Some(id) = next.filter(|id| !out.contains(id) && out.len() < MAX_ANCESTORS) {
        out.push(id);
        next = sqlx::query_scalar::<_, Option<i64>>(
            "SELECT reply_to FROM telegram_bot_messages WHERE bot_id = ? AND chat_id = ? AND message_id = ?",
        )
        .bind(&c.bot_id)
        .bind(c.chat_id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .flatten();
    }
    Ok(out)
}

/// Bot-fed rows holding a changed message (an edit) or any of its ancestors in the buffer (a new
/// reply), and whole-topic rows of its topic. Matched by stored membership, so a purged root
/// still routes; walking the buffer (not only the thread's rows) keeps a reply to a message the
/// thread's job has not written yet.
pub async fn rows_to_refresh(db: &Db, changed: &[Changed]) -> sqlx::Result<Vec<String>> {
    // One set of message ids per (chat, topic) for the whole batch, matched in one query against
    // the `<id:010>` part of `ts`: a deep reply chain costs set lookups, not one LIKE scan per id.
    let mut groups: Vec<((String, String), BTreeSet<String>)> = Vec::new();
    let mut topics: Vec<(String, i64)> = Vec::new();
    for c in changed {
        let key = (channel_key(&c.peer, None), channel_key(&c.peer, c.topic_id));
        let at = match groups.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                groups.push((key.clone(), BTreeSet::new()));
                groups.len() - 1
            }
        };
        for id in buffered_ancestors(db, c).await? {
            groups[at].1.insert(format!("{id:010}"));
        }
        if let Some(t) = c.topic_id.filter(|t| !topics.contains(&(key.1.clone(), *t))) {
            topics.push((key.1, t));
        }
    }
    let mut out: Vec<String> = Vec::new();
    for ((chat, in_topic), ids) in &groups {
        let set = serde_json::Value::from(ids.iter().cloned().collect::<Vec<_>>()).to_string();
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT t.id FROM slack_threads t JOIN slack_messages m ON m.thread_id = t.id \
             WHERE t.source = 'telegram' AND t.thread_url IS NOT NULL AND t.deleted_at IS NULL \
             AND t.channel_id IN (?, ?) \
             AND substr(m.ts, instr(m.ts, '.') + 1) IN (SELECT value FROM json_each(?))",
        )
        .bind(chat)
        .bind(in_topic)
        .bind(set)
        .fetch_all(db)
        .await?;
        push_new(&mut out, rows);
    }
    for (in_topic, t) in &topics {
        let whole: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM slack_threads WHERE source = 'telegram' AND thread_url IS NOT NULL \
             AND deleted_at IS NULL AND channel_id = ? AND substr(thread_ts, instr(thread_ts, '.') + 1) = ?",
        )
        .bind(in_topic)
        .bind(format!("{t:010}"))
        .fetch_all(db)
        .await?;
        push_new(&mut out, whole);
    }
    Ok(out)
}

fn push_new(out: &mut Vec<String>, ids: Vec<String>) {
    for id in ids {
        if !out.contains(&id) {
            out.push(id);
        }
    }
}

/// What to add: a link, or a pick from the recent chains / topics of a watched chat.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub bot_id: String,
    pub chat_id: i64,
    pub root_id: i64,
    #[serde(default)]
    pub topic_id: Option<i64>,
    #[serde(default)]
    pub whole_topic: bool,
}

pub enum Target {
    Link(String),
    Pick(Pick),
}

fn not_watched() -> CodedError {
    CodedError::new(TELEGRAM_CHAT_NOT_WATCHED, "no bot watches this chat")
}

fn not_found() -> CodedError {
    CodedError::new(TELEGRAM_MESSAGE_NOT_FOUND, "the bot has not received this message")
}

/// `(channel_id, thread_ts)` of what `target` names, checked against the buffer.
async fn resolve(db: &Db, target: &Target) -> Result<(String, String, String), CodedError> {
    let (chat, message, whole) = match target {
        Target::Link(url) => {
            let link = bot_link::parse(url)
                .ok_or_else(|| CodedError::new(TELEGRAM_INVALID_LINK, "not a Telegram message link"))?;
            let chat = match (&link.chat_id, &link.username) {
                (Some(id), _) => watched_by_peer(db, &id.to_string()).await,
                (None, Some(name)) => watched_by_username(db, name).await,
                (None, None) => Ok(None),
            }
            .map_err(store::internal)?;
            (chat, link.message, link.topic == Some(link.message))
        }
        Target::Pick(p) => {
            let chat = watched_chat(db, &p.bot_id, p.chat_id).await.map_err(store::internal)?;
            let whole = p.whole_topic && p.topic_id.is_some();
            (chat, if whole { p.topic_id.unwrap_or(p.root_id) } else { p.root_id }, whole)
        }
    };
    let (bot_id, chat_id, peer, _) = chat.ok_or_else(not_watched)?;
    let buf = load(db, &bot_id, chat_id).await.map_err(store::internal)?;
    let by_id: HashMap<i64, &Buffered> = buf.iter().map(|b| (b.message_id, b)).collect();
    let plain = by_id.get(&message).filter(|b| !b.service);
    // A topic's own id (its "topic created" message, often older than the watch) names it.
    let is_topic = whole
        || by_id.get(&message).is_some_and(|b| b.service)
        || (plain.is_none() && buf.iter().any(|b| !b.service && b.topic_id == Some(message)));
    if is_topic {
        let members: Vec<&Buffered> = buf.iter().filter(|b| !b.service && b.topic_id == Some(message)).collect();
        let first = members.first().ok_or_else(not_found)?;
        let date = by_id.get(&message).filter(|b| b.service).map_or(first.date, |b| b.date);
        let key = channel_key(&peer, Some(message));
        return Ok((key, threads::ts_of(date, message), canonical_url(&peer, Some(message), message)));
    }
    plain.ok_or_else(not_found)?;
    let chain = threads::chains(&nodes(&buf))
        .into_iter()
        .find(|c| c.ids.contains(&message))
        .ok_or_else(not_found)?;
    let root = by_id[&chain.root];
    Ok((channel_key(&peer, root.topic_id), threads::ts_of(root.date, root.message_id), canonical_url(&peer, root.topic_id, root.message_id)))
}

/// Add (or find) the thread `target` names and queue it; nothing is written when the chat is
/// not watched or the message is not in the buffer.
pub async fn add(
    state: &SlackThreadsState,
    target: &Target,
    project_id: Option<&str>,
) -> Result<AddSlackThreadResult, CodedError> {
    let ctx = state.ctx();
    let project_id = project_id.map(str::trim).filter(|p| !p.is_empty());
    if let Some(pid) = project_id {
        store::check_project(&ctx.db, pid).await?;
    }
    let (channel_id, thread_ts, url) = resolve(&ctx.db, target).await?;
    let is_running = |id: &str| state.is_running(id);
    let res = upsert_row(&ctx.db, &channel_id, &thread_ts, project_id, &is_running).await?;
    sqlx::query("UPDATE slack_threads SET thread_url = ?, workspace_domain = 't.me' WHERE id = ?")
        .bind(&url)
        .bind(&res.id)
        .execute(&ctx.db)
        .await
        .map_err(store::internal)?;
    state.enqueue(&res.id, false);
    ctx.emit_changed(&res.id, if res.status == "created" { "created" } else { "updated" });
    if res.revived {
        ctx.events.trash_changed();
    }
    Ok(res)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecentChains {
    pub chains: Vec<TelegramChain>,
    pub topics: Vec<TelegramTopic>,
}

fn preview(text: &str) -> String {
    let plain = text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    plain.chars().take(ROOT_TEXT_MAX_CHARS).collect()
}

/// Chains with at least one reply and the topics of a watched chat's buffer (the dialog sorts
/// and caps them).
pub async fn recent(db: &Db, bot_id: &str, chat_id: i64) -> Result<RecentChains, CodedError> {
    watched_chat(db, bot_id, chat_id).await.map_err(store::internal)?.ok_or_else(not_watched)?;
    let buf = load(db, bot_id, chat_id).await.map_err(store::internal)?;
    let by_id: HashMap<i64, &Buffered> = buf.iter().map(|b| (b.message_id, b)).collect();
    let chains = threads::chains(&nodes(&buf))
        .into_iter()
        .filter(|c| c.ids.len() > 1)
        .map(|c| {
            let root = by_id[&c.root];
            TelegramChain {
                root_id: c.root,
                topic_id: root.topic_id,
                root_text: preview(&root.text_mrkdwn),
                replies: (c.ids.len() - 1) as u32,
                root_date: root.date,
                last_date: c.ids.iter().filter_map(|id| by_id.get(id)).map(|b| b.date).max().unwrap_or(root.date),
            }
        })
        .collect();
    let mut per_topic: BTreeMap<i64, (u32, i64)> = BTreeMap::new();
    for b in buf.iter().filter(|b| !b.service) {
        if let Some(t) = b.topic_id {
            let e = per_topic.entry(t).or_default();
            e.0 += 1;
            e.1 = e.1.max(b.date);
        }
    }
    let topics = per_topic
        .into_iter()
        .map(|(id, (messages, date))| TelegramTopic { id, name: topic_name(&buf, id).unwrap_or_default(), messages, date })
        .collect();
    Ok(RecentChains { chains, topics })
}
