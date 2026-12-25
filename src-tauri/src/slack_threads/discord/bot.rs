//! The one Discord bot (set / validate / delete / list) and adding a thread by link, behind the
//! commands. The token never comes back from here.
//!
//! Set: the token's shape is checked first (a malformed one sends nothing), then `/users/@me`,
//! `/applications/@me` and `/users/@me/guilds`; only then does the token go to the OS store and
//! the row to the DB. A store that refuses the token writes no row; a DB failure after it puts
//! the previous token back (or clears it), so the bot is never half saved. Add: the link is
//! resolved to its thread with GETs before anything is written.

use super::api::{App, Channel, DiscordApi, DiscordError, Endpoint, Guild, Me, ANNOUNCEMENT, FORUM, MEDIA, TEXT};
use super::link::{self, DiscordLink};
use super::token::{parse_token, TOKEN_OP};
use super::{channel_key, snowflake_ts, DiscordDeps};
use super::{INTENT_OFF, INVALID_LINK, INVALID_TOKEN, NOT_A_THREAD, NOT_IN_GUILD, NO_TOKEN, SECRET_STORE_UNAVAILABLE};
use crate::db::Db;
use crate::slack_threads::link::ThreadLink;
use crate::slack_threads::store::{self, AddSlackThreadResult};
use crate::slack_threads::untrusted::one_line;
use crate::slack_threads::{CodedError, SlackThreadsState};
use serde::Serialize;

/// Servers listed per check; a full page reads "200+".
pub const GUILD_PAGE: u32 = 200;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscordBotInfo {
    pub id: String,
    pub name: String,
    pub guild_count: u32,
    pub guilds_more: bool,
    pub intent_on: bool,
}

/// One row of Settings › Channels (no token, ever).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordBotSource {
    pub id: String,
    pub name: String,
    pub has_token: bool,
    /// The OS store could not be read: not "no token"; Validate stays available.
    pub token_unreadable: bool,
    /// The store's name per OS, the `{detail}` of store errors.
    pub store_name: &'static str,
    pub guild_count: Option<i64>,
    pub guilds_more: bool,
    pub intent_on: Option<bool>,
    pub last_error: Option<String>,
    pub checked_at: Option<String>,
}

pub fn store_unavailable() -> CodedError {
    CodedError::new(SECRET_STORE_UNAVAILABLE, crate::secrets::store_name())
}

pub fn no_token() -> CodedError {
    CodedError::new(NO_TOKEN, "no Discord bot token is stored")
}

pub fn intent_off() -> CodedError {
    CodedError::new(INTENT_OFF, "the bot's Message Content intent is off")
}

fn invalid_token() -> CodedError {
    DiscordError::InvalidToken.coded()
}

/// A guild lookup: 403 / 404 mean the bot is not a member.
pub fn guild_error(e: DiscordError) -> CodedError {
    match e {
        DiscordError::NoAccess(_) | DiscordError::NotFound(_) => {
            CodedError::new(NOT_IN_GUILD, "the bot is not in this server")
        }
        e => e.coded(),
    }
}

/// The row key and canonical link of a thread.
pub fn thread_link(guild: u64, thread: u64) -> ThreadLink {
    ThreadLink {
        host: "discord.com".into(),
        channel_id: channel_key(thread),
        message_ts: snowflake_ts(thread),
        thread_ts: snowflake_ts(thread),
        canonical_url: link::canonical(guild, thread),
    }
}

/// The bot behind `token`: its user, its intent flag and its servers (one page).
async fn check(deps: &DiscordDeps, token: &str) -> Result<DiscordBotInfo, DiscordError> {
    let mut api = DiscordApi::new(deps, token);
    let me: Me = api.get_json(Endpoint::Me).await?;
    if !me.bot {
        return Err(DiscordError::InvalidToken);
    }
    let app: App = api.get_json(Endpoint::App).await?;
    let guilds: Vec<serde::de::IgnoredAny> = api.get_json(Endpoint::MyGuilds).await?;
    let name = me.global_name.filter(|n| !n.trim().is_empty()).unwrap_or(me.username);
    let count = guilds.len().min(GUILD_PAGE as usize) as u32;
    Ok(DiscordBotInfo {
        id: me.id.to_string(),
        name: one_line(&name, 64),
        guild_count: count,
        guilds_more: count >= GUILD_PAGE,
        intent_on: app.content_intent(),
    })
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Replace every row by this bot (one bot per app), in one transaction.
async fn save_row(db: &Db, info: &DiscordBotInfo) -> Result<(), sqlx::Error> {
    let at = now();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM discord_bots").execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO discord_bots (id, name, guild_count, intent_on, last_error, checked_at, added_at) \
         VALUES (?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(&info.id)
    .bind(&info.name)
    .bind(info.guild_count as i64)
    .bind(info.intent_on)
    .bind(&at)
    .bind(&at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Save the bot behind `raw`. Its intent being off is saved (a warning on the row).
pub async fn set(db: &Db, deps: &DiscordDeps, raw: &str) -> Result<DiscordBotInfo, CodedError> {
    let token = parse_token(raw).ok_or_else(invalid_token)?;
    let _lock = TOKEN_OP.lock().await;
    let info = check(deps, &token).await.map_err(|e| e.coded())?;
    let previous = deps.tokens.get().await.map_err(|_| store_unavailable())?;
    deps.tokens.set(&token).await.map_err(|_| store_unavailable())?;
    if let Err(e) = save_row(db, &info).await {
        let undo = match &previous {
            Some(old) => deps.tokens.set(old).await,
            None => deps.tokens.clear().await,
        };
        if undo.is_err() {
            tracing::warn!(event = "discord_bot_token_undo_failed");
        }
        return Err(store::internal(e));
    }
    Ok(info)
}

/// Check the stored token again; the row takes the new name, server count and intent. No
/// token → `discord_no_token` without any request; intent off → `content_intent_off`.
pub async fn validate(db: &Db, deps: &DiscordDeps, id: &str) -> Result<String, CodedError> {
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM discord_bots WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(store::internal)?;
    if exists == 0 {
        return Err(store::not_found(id));
    }
    let _lock = TOKEN_OP.lock().await;
    let token = deps.tokens.get().await.map_err(|_| store_unavailable())?.ok_or_else(no_token)?;
    let checked = check(deps, &token).await;
    let (error, result) = match checked {
        Ok(info) if info.id != id => (Some(INVALID_TOKEN), Err(invalid_token())),
        Ok(info) => {
            sqlx::query("UPDATE discord_bots SET name = ?, guild_count = ?, intent_on = ? WHERE id = ?")
                .bind(&info.name)
                .bind(info.guild_count as i64)
                .bind(info.intent_on)
                .bind(id)
                .execute(db)
                .await
                .map_err(store::internal)?;
            if info.intent_on {
                (None, Ok(info.name))
            } else {
                (Some(INTENT_OFF), Err(intent_off()))
            }
        }
        Err(e) => (Some(e.code()), Err(e.coded())),
    };
    sqlx::query("UPDATE discord_bots SET last_error = ?, checked_at = ? WHERE id = ?")
        .bind(error)
        .bind(now())
        .bind(id)
        .execute(db)
        .await
        .map_err(store::internal)?;
    result
}

/// Clear the token, then the row; threads already added stay (a refresh then says no token).
/// Only the stored bot's own row clears the token: a stale id (another bot replaced it
/// meanwhile) is `not_found` and leaves that bot's token alone.
pub async fn delete(db: &Db, deps: &DiscordDeps, id: &str) -> Result<(), CodedError> {
    let _lock = TOKEN_OP.lock().await;
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM discord_bots WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(store::internal)?;
    if exists == 0 {
        return Err(store::not_found(id));
    }
    deps.tokens.clear().await.map_err(|_| store_unavailable())?;
    sqlx::query("DELETE FROM discord_bots WHERE id = ?").bind(id).execute(db).await.map_err(store::internal)?;
    Ok(())
}

pub async fn list(db: &Db, deps: &DiscordDeps) -> Result<Vec<DiscordBotSource>, CodedError> {
    type Row = (String, String, Option<i64>, Option<bool>, Option<String>, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, guild_count, intent_on, last_error, checked_at FROM discord_bots ORDER BY added_at, id",
    )
    .fetch_all(db)
    .await
    .map_err(store::internal)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let token = deps.tokens.get().await;
    Ok(rows
        .into_iter()
        .map(|(id, name, guild_count, intent_on, last_error, checked_at)| DiscordBotSource {
            id,
            name,
            has_token: matches!(token, Ok(Some(_))),
            token_unreadable: token.is_err(),
            store_name: crate::secrets::store_name(),
            guilds_more: guild_count.is_some_and(|n| n >= GUILD_PAGE as i64),
            guild_count,
            intent_on,
            last_error,
            checked_at,
        })
        .collect())
}

fn link_error(e: link::LinkError) -> CodedError {
    let detail = match e {
        link::LinkError::Invalid => "expected https://discord.com/channels/<server>/<channel>[/<message>]",
        link::LinkError::Dm => "Discord direct messages are not supported",
    };
    CodedError::new(e.code(), detail)
}

fn not_a_thread() -> CodedError {
    CodedError::new(NOT_A_THREAD, "the link is not a thread and its message has no thread")
}

/// The thread a link points at: the channel itself when it is a thread (a message part is
/// then ignored), else the thread started from the linked message in that channel.
async fn resolve(api: &mut DiscordApi, l: &DiscordLink) -> Result<u64, CodedError> {
    api.get_json::<Guild>(Endpoint::Guild(l.guild)).await.map_err(guild_error)?;
    let c: Channel = api.get_json(Endpoint::Channel(l.channel)).await.map_err(|e| e.coded())?;
    if c.guild_id != Some(l.guild) {
        return Err(CodedError::new(INVALID_LINK, "the channel is not in the link's server"));
    }
    if c.is_thread() {
        return Ok(c.id);
    }
    let Some(m) = l.message.filter(|_| [TEXT, ANNOUNCEMENT, FORUM, MEDIA].contains(&c.kind)) else {
        return Err(not_a_thread());
    };
    // A thread started from a message has the message's id.
    match api.get_json::<Channel>(Endpoint::Channel(m)).await {
        Ok(t) if t.is_thread() && t.parent_id == Some(c.id) => Ok(t.id),
        Ok(_) | Err(DiscordError::NotFound(_)) => Err(not_a_thread()),
        Err(e) => Err(e.coded()),
    }
}

/// Add (or re-add) the thread a link points at. Nothing is written before it is resolved.
pub async fn add_thread(state: &SlackThreadsState, url: &str, project_id: Option<&str>) -> Result<AddSlackThreadResult, CodedError> {
    let ctx = state.ctx();
    let l = link::parse(url).map_err(link_error)?;
    let project_id = project_id.map(str::trim).filter(|p| !p.is_empty());
    if let Some(pid) = project_id {
        store::check_project(&ctx.db, pid).await?;
    }
    let deps = &ctx.discord;
    let token = deps.tokens.get().await.map_err(|_| store_unavailable())?.ok_or_else(no_token)?;
    let mut api = DiscordApi::new(deps, &token);
    let thread = resolve(&mut api, &l).await?;
    let key = thread_link(l.guild, thread);
    let is_running = |id: &str| state.is_running(id);
    let out = store::add_or_requeue(&ctx.db, "discord", &key, project_id, None, None, &is_running).await?;
    if out.enqueue {
        state.enqueue(&out.result.id, false);
    }
    ctx.emit_changed(&out.result.id, if out.result.status == "created" { "created" } else { "updated" });
    if out.result.revived {
        ctx.events.trash_changed();
    }
    Ok(out.result)
}
