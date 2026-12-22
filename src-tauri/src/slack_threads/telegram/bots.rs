//! Add / validate / remove a bot and watch / ignore its chats, behind the Tauri commands.
//!
//! Add: the token's shape is checked first (a malformed one sends nothing), then `getMe`, then
//! the token goes to the OS store and the row to the DB. A store that refuses the token writes
//! no row; a DB failure after the token was stored puts the previous token back (or deletes the
//! new one), so a bot is never half saved. The token never comes back from here.

use super::bot_api::{parse_token, ApiError};
use super::bot_poll::TelegramBotsState;
use super::bot_store::{self, WATCHED};
use super::bot_tokens::TOKEN_LOCK;
use super::{NO_TOKEN, SECRET_STORE_UNAVAILABLE, TELEGRAM_INVALID_TOKEN};
use crate::slack_threads::store;
use crate::slack_threads::{CodedError, SlackThreadsState};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddedBot {
    pub id: String,
    pub username: String,
}

fn invalid_token() -> CodedError {
    ApiError::InvalidToken.coded()
}

/// The store refused or could not be read: the detail is its name (per OS), nothing else.
fn store_unavailable() -> CodedError {
    CodedError::new(SECRET_STORE_UNAVAILABLE, crate::secrets::store_name())
}

fn no_token() -> CodedError {
    CodedError::new(NO_TOKEN, "no token is stored for this bot")
}

/// The bot behind `token`, checked: its id is the token's, and it is a bot.
async fn check(bots: &TelegramBotsState, bot_id: &str, token: &str) -> Result<String, CodedError> {
    let me = bots.api().get_me(token).await.map_err(|e| e.coded())?;
    if me.id.to_string() != bot_id || !me.is_bot {
        return Err(invalid_token());
    }
    Ok(super::super::untrusted::one_line(me.username.as_deref().unwrap_or(bot_id), 64))
}

pub async fn add(threads: &SlackThreadsState, bots: &TelegramBotsState, raw: &str) -> Result<AddedBot, CodedError> {
    let token = raw.trim();
    let bot_id = parse_token(token).ok_or_else(invalid_token)?;
    let _lock = TOKEN_LOCK.lock().await;
    let username = check(bots, &bot_id, token).await?;
    let tokens = bots.tokens();
    let previous = tokens.get(&bot_id).await.map_err(|_| store_unavailable())?;
    tokens.set(&bot_id, token).await.map_err(|_| store_unavailable())?;
    if let Err(e) = bot_store::upsert_bot(&threads.ctx().db, &bot_id, &username, chrono::Utc::now()).await {
        let undo = match &previous {
            Some(old) => tokens.set(&bot_id, old).await,
            None => tokens.delete(&bot_id).await,
        };
        if undo.is_err() {
            tracing::warn!(event = "telegram_bot_token_undo_failed", bot_id = %bot_id);
        }
        return Err(store::internal(e));
    }
    drop(_lock);
    bots.restart(threads, &bot_id).await;
    Ok(AddedBot { id: bot_id, username })
}

/// `getMe` with the stored token: `@username` on success (the row polls again); no token →
/// `telegram_no_token` without any request; a refused token stops the row's loop.
pub async fn validate(threads: &SlackThreadsState, bots: &TelegramBotsState, id: &str) -> Result<String, CodedError> {
    let db = &threads.ctx().db;
    if !bot_store::bot_exists(db, id).await.map_err(store::internal)? {
        return Err(store::not_found(id));
    }
    let lock = TOKEN_LOCK.lock().await;
    let token = bots.tokens().get(id).await.map_err(|_| store_unavailable())?.ok_or_else(no_token)?;
    match check(bots, id, &token).await {
        Ok(username) => {
            bot_store::upsert_bot(db, id, &username, chrono::Utc::now()).await.map_err(store::internal)?;
            drop(lock);
            bots.restart(threads, id).await;
            Ok(format!("@{username}"))
        }
        Err(e) => {
            if e.code == TELEGRAM_INVALID_TOKEN {
                bots.stop(id);
                bot_store::set_error(db, id, Some(TELEGRAM_INVALID_TOKEN), true).await.map_err(store::internal)?;
            }
            Err(e)
        }
    }
}

/// Stop polling, delete the token, then the bot's rows; threads already added stay. No reconcile
/// runs meanwhile (one would see the row and start a loop again).
pub async fn remove(threads: &SlackThreadsState, bots: &TelegramBotsState, id: &str) -> Result<(), CodedError> {
    let db = &threads.ctx().db;
    let _no_reconcile = bots.hold_reconcile().await;
    bots.stop(id);
    let _lock = TOKEN_LOCK.lock().await;
    bots.tokens().delete(id).await.map_err(|_| store_unavailable())?;
    bot_store::delete_bot(db, id).await.map_err(store::internal)?;
    Ok(())
}

/// Watch or ignore one chat (`watched` | `ignored`).
pub async fn set_chat_state(db: &crate::db::Db, bot_id: &str, chat_id: i64, state: &str) -> Result<(), CodedError> {
    if state != WATCHED && state != bot_store::IGNORED {
        return Err(CodedError::new("invalid_state", "state must be watched or ignored"));
    }
    match bot_store::set_chat_state(db, bot_id, chat_id, state, chrono::Utc::now()).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(store::not_found(&chat_id.to_string())),
        Err(e) => Err(store::internal(e)),
    }
}
