//! Inspect an export (chats, topics, chains; nothing written), import chosen
//! chains or a whole topic, and list imported chats for Settings › Channels.
//!
//! An import checks everything first (file, chat, every picked root): a file
//! that changed since it was inspected fails as a whole and writes nothing.
//! Then each thread gets its row (found by key, or created) and its fetched
//! messages go to the job through `SlackCtx.imports`; the job writes them like
//! any fetch. Re-importing keeps messages missing from the newer file
//! (`keep_missing`): an export may be cut by date or media settings.

use super::export::{self, Chat, Export, Msg};
use super::markdown::{self, DELETED_ACCOUNT};
use super::threads::{self, Node};
use super::{channel_key, chat_key, TELEGRAM_FILE_CHANGED};
use crate::db::Db;
use crate::slack_threads::fetched::{FetchedMessage, FetchedThread, FetchedUser};
use crate::slack_threads::link::ThreadLink;
use crate::slack_threads::slack_fetch::MAX_MESSAGES;
use crate::slack_threads::store::{self, AddSlackThreadResult, DEFAULT_TITLE};
use crate::slack_threads::untrusted::{self, NAME_MAX_CHARS};
use crate::slack_threads::{sources, CodedError, SlackThreadsState};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use uuid::Uuid;

/// Longest root preview sent to the dialog (it shows the first line, ≤ 120).
const ROOT_TEXT_MAX_CHARS: usize = 500;

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramExport {
    pub chats: Vec<TelegramChat>,
    /// Messages that could not be read, in every chat.
    pub skipped: u32,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramChat {
    pub peer: String,
    /// `tg:<peer>`, as the Channels list names the chat.
    pub key: String,
    pub name: String,
    pub kind: String,
    pub skipped: u32,
    pub topics: Vec<TelegramTopic>,
    /// Roots with at least one reply.
    pub chains: Vec<TelegramChain>,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramTopic {
    pub id: i64,
    pub name: String,
    pub messages: u32,
    /// Latest activity (unix seconds).
    pub date: i64,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramChain {
    pub root_id: i64,
    pub topic_id: Option<i64>,
    /// Plain text (not escaped), at most 500 characters.
    pub root_text: String,
    pub replies: u32,
    pub root_date: i64,
    pub last_date: i64,
}

/// One imported chat in Settings › Channels.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TelegramImportChat {
    pub key: String,
    pub name: String,
    pub thread_count: u32,
    pub last_import_at: Option<String>,
}

/// What to import from one chat.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportArgs {
    pub peer: String,
    pub topic_id: Option<i64>,
    pub roots: Vec<i64>,
    pub whole_topic: bool,
}

/// One thread to write: its key and what the job will store.
#[derive(Debug)]
pub(in crate::slack_threads) struct Planned {
    pub channel_id: String,
    pub thread_ts: String,
    pub fetched: FetchedThread,
}

fn file_changed() -> CodedError {
    CodedError::new(
        TELEGRAM_FILE_CHANGED,
        "the export changed since it was opened",
    )
}

fn nodes(chat: &Chat) -> Vec<Node> {
    chat.messages
        .iter()
        .map(|m| Node {
            id: m.id,
            reply_to: m.reply_to,
            date: m.date,
            service: m.service,
            topic_start: m.service && m.action.as_deref() == Some("topic_created"),
        })
        .collect()
}

/// Plain preview of a message: media placeholder and text, unescaped.
fn preview(m: &Msg) -> String {
    let media = m.media.as_ref().map(markdown::media_line).map(|l| decode(&l));
    let text = markdown::plain(&m.parts);
    let joined = [media, (!text.trim().is_empty()).then_some(text)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    joined.chars().take(ROOT_TEXT_MAX_CHARS).collect()
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The dialog's view of an export: no message bodies, no phone numbers.
pub fn inspect(export: &Export) -> TelegramExport {
    let chats = export
        .chats
        .iter()
        .map(|chat| {
            let by_id: HashMap<i64, &Msg> = chat.messages.iter().map(|m| (m.id, m)).collect();
            let date = |id: &i64| by_id.get(id).map_or(0, |m| m.date);
            let all = threads::chains(&nodes(chat));
            let mut per_topic: HashMap<i64, (u32, i64)> = HashMap::new();
            for c in &all {
                if let Some(t) = c.topic {
                    let e = per_topic.entry(t).or_default();
                    e.0 += c.ids.len() as u32;
                    e.1 = e.1.max(c.ids.iter().map(date).max().unwrap_or(0));
                }
            }
            let topics = threads::topics(&nodes(chat))
                .into_iter()
                .filter_map(|id| by_id.get(&id))
                .map(|m| {
                    let (messages, last) = per_topic.get(&m.id).copied().unwrap_or((0, m.date));
                    TelegramTopic {
                        id: m.id,
                        name: name(m.title.as_deref().unwrap_or("")),
                        messages,
                        date: last,
                    }
                })
                .collect();
            let chains = all
                .iter()
                .filter(|c| c.ids.len() > 1)
                .filter_map(|c| {
                    let root = by_id.get(&c.root)?;
                    Some(TelegramChain {
                        root_id: c.root,
                        topic_id: c.topic,
                        root_text: preview(root),
                        replies: (c.ids.len() - 1) as u32,
                        root_date: root.date,
                        last_date: c.ids.iter().map(date).max().unwrap_or(root.date),
                    })
                })
                .collect();
            TelegramChat {
                peer: chat.peer.clone(),
                key: channel_key(&chat.peer, None),
                name: name(&chat.name),
                kind: chat.kind.clone(),
                skipped: chat.skipped,
                topics,
                chains,
            }
        })
        .collect();
    TelegramExport {
        chats,
        skipped: export.skipped,
    }
}

/// A chat, topic or author name of the file, safe on a line of its own.
fn name(s: &str) -> String {
    untrusted::one_line(s, NAME_MAX_CHARS)
}

fn fetched_message(m: &Msg) -> FetchedMessage {
    FetchedMessage {
        ts: threads::ts_of(m.date, m.id),
        user_id: m.from_id.as_deref().map(name),
        bot_id: None,
        author_name: Some(name(m.from.as_deref().unwrap_or(DELETED_ACCOUNT))),
        author_icon_url: None,
        subtype: None,
        text: untrusted::text(&markdown::message(m.forwarded_from.as_deref(), m.media.as_ref(), &m.parts)),
        edited_ts: m.edited.map(|e| threads::ts_of(e, m.id)),
        reactions: Vec::new(),
        files: Vec::new(),
    }
}

/// One thread of `chat`: `ids` in order, cut at `MAX_MESSAGES`.
fn plan_thread(chat: &Chat, topic: Option<(i64, &str)>, root: &Msg, ids: &[i64]) -> Planned {
    let by_id: HashMap<i64, &Msg> = chat.messages.iter().map(|m| (m.id, m)).collect();
    let messages: Vec<FetchedMessage> = ids
        .iter()
        .take(MAX_MESSAGES)
        .filter_map(|id| by_id.get(id))
        .map(|m| fetched_message(m))
        .collect();
    let mut users: Vec<FetchedUser> = Vec::new();
    let mut seen = HashSet::new();
    for m in ids.iter().take(MAX_MESSAGES).filter_map(|id| by_id.get(id)) {
        if let (Some(uid), Some(from)) = (&m.from_id, &m.from) {
            let uid = name(uid);
            if seen.insert(uid.clone()) {
                users.push(FetchedUser {
                    user_id: uid,
                    display_name: Some(name(from)),
                    real_name: None,
                    avatar_url: None,
                    is_bot: false,
                });
            }
        }
    }
    let channel_id = channel_key(&chat.peer, topic.map(|t| t.0));
    let thread_ts = threads::ts_of(root.date, root.id);
    Planned {
        fetched: FetchedThread {
            team_id: "telegram".into(),
            team_name: name(&chat.name),
            // Empty, not `None`: the job would otherwise show the key as the channel.
            channel_name: Some(topic.map_or(String::new(), |t| name(t.1))),
            link: ThreadLink {
                host: String::new(),
                channel_id: channel_id.clone(),
                message_ts: thread_ts.clone(),
                thread_ts: thread_ts.clone(),
                canonical_url: String::new(),
            },
            messages,
            users,
            users_always: true,
            files_ok: false,
            truncated: ids.len() > MAX_MESSAGES,
            keep_missing: true,
        },
        channel_id,
        thread_ts,
    }
}

/// Every thread `args` asks for, or `telegram_file_changed` when the chat, the
/// topic or a picked root is no longer in the file.
pub(in crate::slack_threads) fn plan_import(
    export: &Export,
    args: &ImportArgs,
) -> Result<Vec<Planned>, CodedError> {
    let chat = export
        .chats
        .iter()
        .find(|c| c.peer == args.peer)
        .ok_or_else(file_changed)?;
    let by_id: HashMap<i64, &Msg> = chat.messages.iter().map(|m| (m.id, m)).collect();
    let nodes = nodes(chat);
    let topic_name = |id: i64| -> Option<&str> {
        by_id
            .get(&id)
            .filter(|m| m.service && m.action.as_deref() == Some("topic_created"))
            .map(|m| m.title.as_deref().unwrap_or(""))
    };
    let mut out = Vec::new();
    if args.whole_topic {
        let topic = args.topic_id.ok_or_else(file_changed)?;
        let name = topic_name(topic).ok_or_else(file_changed)?;
        let ids = threads::whole_topic(&nodes, topic);
        if !ids.is_empty() {
            out.push(plan_thread(chat, Some((topic, name)), by_id[&topic], &ids));
        }
    }
    let chains: HashMap<i64, threads::Chain> =
        threads::chains(&nodes).into_iter().map(|c| (c.root, c)).collect();
    let mut picked = HashSet::new();
    for root in args.roots.iter().filter(|r| picked.insert(**r)) {
        let chain = chains.get(root).ok_or_else(file_changed)?;
        let topic = chain.topic.and_then(|t| topic_name(t).map(|n| (t, n)));
        out.push(plan_thread(chat, topic, by_id[root], &chain.ids));
    }
    Ok(out)
}

/// The row of `(channel_id, thread_ts)`: an existing one (a live one, else one
/// taken out of the Trash) gains `project_id` when
/// it has none and goes back to `pending` (unless a job runs for it); its
/// title, custom or not, is left to the job. A new one is created `pending`.
/// Either way `fetched_at` is empty until a job stores this import
/// (`source::STORED`), so a lost hand-over ends `reimport_required`.
pub async fn upsert_row(
    db: &Db,
    channel_id: &str,
    thread_ts: &str,
    project_id: Option<&str>,
    is_running: &(dyn Fn(&str) -> bool + Send + Sync),
) -> Result<AddSlackThreadResult, CodedError> {
    // Two imports of one chain at once (a double click) find the same row.
    static IMPORT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = IMPORT_LOCK.lock().await;
    let now = chrono::Utc::now().to_rfc3339();
    let mut existing = store::find_by_key(db, channel_id, thread_ts, None)
        .await
        .map_err(store::internal)?;
    let mut revived = false;
    if existing.is_none() {
        existing = store::revive_by_key(db, channel_id, thread_ts)
            .await
            .map_err(store::internal)?;
        revived = existing.is_some();
    }
    if let Some(id) = existing {
        sqlx::query(
            "UPDATE slack_threads SET project_id = COALESCE(project_id, ?), updated_at = ?, \
             fetched_at = NULL WHERE id = ?",
        )
        .bind(project_id)
        .bind(&now)
        .bind(&id)
        .execute(db)
        .await
        .map_err(store::internal)?;
        if !is_running(&id) {
            store::set_requested_status(db, &id, "pending", None)
                .await
                .map_err(store::internal)?;
        }
        return Ok(AddSlackThreadResult {
            id,
            status: "existing",
            fetch_status: "pending".into(),
            error_code: None,
            revived,
        });
    }
    let id = Uuid::new_v4().to_string();
    let min_pos: Option<i64> = sqlx::query_scalar("SELECT MIN(position) FROM slack_threads")
        .fetch_one(db)
        .await
        .map_err(store::internal)?;
    let translate = sources::translate_default(db, "telegram").await;
    sqlx::query(
        "INSERT INTO slack_threads (id, title, title_custom, project_id, position, created_at, \
         updated_at, channel_id, thread_ts, fetch_status, source, translate) \
         VALUES (?, ?, 0, ?, ?, ?, ?, ?, ?, 'pending', 'telegram', ?)",
    )
    .bind(&id)
    .bind(DEFAULT_TITLE)
    .bind(project_id)
    .bind(min_pos.unwrap_or(0) - 1)
    .bind(&now)
    .bind(&now)
    .bind(channel_id)
    .bind(thread_ts)
    .bind(translate)
    .execute(db)
    .await
    .map_err(store::internal)?;
    Ok(AddSlackThreadResult {
        id,
        status: "created",
        fetch_status: "pending".into(),
        error_code: None,
        revived: false,
    })
}

/// Read the file off the async runtime.
pub async fn read(path: PathBuf) -> Result<Export, CodedError> {
    tokio::task::spawn_blocking(move || export::read_export(&path))
        .await
        .map_err(store::internal)?
}

/// Import what `args` picks from the file at `path` into `project_id`.
pub async fn import(
    state: &SlackThreadsState,
    path: PathBuf,
    args: &ImportArgs,
    project_id: Option<&str>,
) -> Result<Vec<AddSlackThreadResult>, CodedError> {
    let ctx = state.ctx();
    let project_id = project_id.map(str::trim).filter(|p| !p.is_empty());
    if let Some(pid) = project_id {
        store::check_project(&ctx.db, pid).await?;
    }
    let planned = plan_import(&read(path).await?, args)?;
    import_planned(state, planned, project_id).await
}

/// Write the rows of checked threads and hand each one to the job.
pub(in crate::slack_threads) async fn import_planned(
    state: &SlackThreadsState,
    planned: Vec<Planned>,
    project_id: Option<&str>,
) -> Result<Vec<AddSlackThreadResult>, CodedError> {
    let ctx = state.ctx();
    let is_running = |id: &str| state.is_running(id);
    let mut out = Vec::with_capacity(planned.len());
    for p in planned {
        let res = upsert_row(&ctx.db, &p.channel_id, &p.thread_ts, project_id, &is_running).await?;
        // Clear the stored mark (`upsert_row`) before `put`, not after: after,
        // a job could store this payload and the clear would then read "lost".
        // Known gap, accepted (CR round 2): a job ending between the clear and
        // `put`, then a restart before the re-run, loses this import silently.
        // A second import before the job takes the payload replaces it (the
        // job stores the newer one, its re-run then only translates); after the
        // take, the queued re-run takes the newer one (`source::fetch`).
        ctx.imports.put(&res.id, p.fetched);
        state.enqueue(&res.id, false);
        ctx.emit_changed(&res.id, if res.status == "created" { "created" } else { "updated" });
        if res.revived {
            ctx.events.trash_changed();
        }
        out.push(res);
    }
    Ok(out)
}

/// Imported chats: Telegram threads grouped by chat, newest import first. A
/// thread a bot feeds (`thread_url` set) is listed under its bot instead.
pub async fn list_chats(db: &Db) -> Result<Vec<TelegramImportChat>, CodedError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT channel_id, workspace, fetched_at FROM slack_threads \
         WHERE source = 'telegram' AND thread_url IS NULL AND deleted_at IS NULL \
         ORDER BY updated_at ASC",
    )
    .fetch_all(db)
    .await
    .map_err(store::internal)?;
    let mut chats: BTreeMap<String, TelegramImportChat> = BTreeMap::new();
    for (channel_id, workspace, fetched_at) in rows {
        let Some(key) = channel_id.as_deref().and_then(chat_key) else {
            continue;
        };
        let chat = chats.entry(key.clone()).or_insert_with(|| TelegramImportChat {
            name: key.clone(),
            key,
            thread_count: 0,
            last_import_at: None,
        });
        chat.thread_count += 1;
        if let Some(name) = workspace.filter(|w| !w.trim().is_empty()) {
            chat.name = name;
        }
        if fetched_at > chat.last_import_at {
            chat.last_import_at = fetched_at;
        }
    }
    let mut out: Vec<TelegramImportChat> = chats.into_values().collect();
    out.sort_by(|a, b| b.last_import_at.cmp(&a.last_import_at).then(a.name.cmp(&b.name)));
    Ok(out)
}
