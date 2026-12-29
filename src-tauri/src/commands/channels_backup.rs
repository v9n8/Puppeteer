//! Chat bots in a settings backup (Telegram here; the Discord bot in `channels_backup_discord.rs`):
//! each bot (id, username) and the state of its chats travel in the plain part; tokens only in
//! the sealed part (a backup with a password). The message buffer, the poll offset and errors stay on the machine.
//!
//! Import writes the rows and, when the sealed part has a token, stores it; it never starts a
//! loop itself (the next reconcile does: app start, the prop switch, Validate). A bot imported
//! without its token shows "No token" and is never polled.

use crate::commands::channels_backup_discord as discord;
use crate::commands::settings_backup::{Counts, ImportReport};
use crate::db::Db;
use crate::slack_threads::discord::token::KeyringToken;
use crate::slack_threads::telegram::bot_api::parse_token;
use crate::slack_threads::telegram::bot_store::{IGNORED, PENDING, WATCHED};
use crate::slack_threads::telegram::bot_tokens::{BotTokens, KeyringTokens, TOKEN_LOCK};
use crate::slack_threads::untrusted::{one_line, NAME_MAX_CHARS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The report section (`settings.backup.sections.channelBots`).
pub const SECTION: &str = "channelBots";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    #[serde(default)]
    pub telegram_bots: Vec<TelegramBotEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_bot: Option<discord::DiscordBotEntry>,
}

impl Backup {
    /// Bots in the backup (the Discord one counts once), for the import dialog's counts.
    pub fn count(&self) -> usize {
        self.telegram_bots.len() + usize::from(self.discord_bot.is_some())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramBotEntry {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub chats: Vec<TelegramChatEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramChatEntry {
    pub chat_id: i64,
    pub peer: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub is_forum: bool,
    pub state: String,
    #[serde(default)]
    pub watched_at: Option<i64>,
}

/// Tokens for the sealed part, by bot id. No `Debug`: it holds secrets.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    #[serde(default)]
    pub telegram_bots: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_bot: Option<String>,
}

/// Every bot and its chats; with `with_secrets`, its token (OS store) into `tokens` too.
pub async fn collect(db: &Db, with_secrets: bool, tokens: &mut Tokens) -> Result<Backup, String> {
    let mut out = collect_with(db, with_secrets, &KeyringTokens, tokens).await?;
    out.discord_bot = discord::collect(db, with_secrets, &KeyringToken, &mut tokens.discord_bot).await?;
    Ok(out)
}

/// [`collect`] over any token store (tests use a fake one).
pub async fn collect_with(
    db: &Db,
    with_secrets: bool,
    store: &dyn BotTokens,
    tokens: &mut Tokens,
) -> Result<Backup, String> {
    let err = |e: sqlx::Error| e.to_string();
    let bots: Vec<(String, String)> =
        sqlx::query_as("SELECT id, username FROM telegram_bots ORDER BY added_at, id").fetch_all(db).await.map_err(err)?;
    let mut out = Backup::default();
    for (id, username) in bots {
        type Row = (i64, String, String, Option<String>, bool, String, Option<i64>);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT chat_id, peer, title, username, is_forum, state, watched_at FROM telegram_bot_chats \
             WHERE bot_id = ? ORDER BY chat_id",
        )
        .bind(&id)
        .fetch_all(db)
        .await
        .map_err(err)?;
        if with_secrets {
            if let Ok(Some(token)) = store.get(&id).await {
                tokens.telegram_bots.insert(id.clone(), token);
            }
        }
        let chats = rows
            .into_iter()
            .map(|(chat_id, peer, title, username, is_forum, state, watched_at)| TelegramChatEntry {
                chat_id,
                peer,
                title,
                username,
                is_forum,
                state,
                watched_at,
            })
            .collect();
        out.telegram_bots.push(TelegramBotEntry { id, username, chats });
    }
    Ok(out)
}

/// A bot id or a chat peer: digits only (both become keys).
fn digits(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

async fn import_bot(
    db: &Db,
    entry: &TelegramBotEntry,
    token: Option<&String>,
    store: &dyn BotTokens,
) -> Result<bool, String> {
    if !digits(&entry.id) {
        return Err("not a bot id".into());
    }
    // The token names its bot (`<id>:…`): one stored under another bot would poll the wrong bot.
    if token.is_some_and(|t| parse_token(t).as_deref() != Some(entry.id.as_str())) {
        return Err("the token belongs to another bot".into());
    }
    let err = |e: sqlx::Error| e.to_string();
    let existed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM telegram_bots WHERE id = ?").bind(&entry.id).fetch_one(db).await.map_err(err)?;
    sqlx::query(
        "INSERT INTO telegram_bots (id, username, added_at) VALUES (?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET username = excluded.username",
    )
    .bind(&entry.id)
    .bind(one_line(&entry.username, 64))
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(db)
    .await
    .map_err(err)?;
    for chat in &entry.chats {
        if !digits(&chat.peer) || ![PENDING, WATCHED, IGNORED].contains(&chat.state.as_str()) {
            continue;
        }
        // A `watched` entry without its start (older or hand-edited file) starts now, or it
        // would keep no message.
        let watched_at = (chat.state == WATCHED).then(|| chat.watched_at.unwrap_or_else(|| chrono::Utc::now().timestamp()));
        sqlx::query(
            "INSERT INTO telegram_bot_chats (bot_id, chat_id, peer, title, username, is_forum, state, watched_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(bot_id, chat_id) DO UPDATE SET \
             peer = excluded.peer, title = excluded.title, username = excluded.username, \
             is_forum = excluded.is_forum, state = excluded.state, watched_at = excluded.watched_at",
        )
        .bind(&entry.id)
        .bind(chat.chat_id)
        .bind(&chat.peer)
        .bind(one_line(&chat.title, NAME_MAX_CHARS))
        .bind(chat.username.as_deref().filter(|u| u.len() <= 32 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
        .bind(chat.is_forum)
        .bind(&chat.state)
        .bind(watched_at)
        .execute(db)
        .await
        .map_err(err)?;
    }
    if let Some(token) = token {
        let _lock = TOKEN_LOCK.lock().await;
        store.set(&entry.id, token).await?;
        // A restored token is worth polling again (a revoked one had stopped the bot).
        sqlx::query("UPDATE telegram_bots SET stopped = 0, last_error = NULL WHERE id = ?")
            .bind(&entry.id)
            .execute(db)
            .await
            .map_err(err)?;
    }
    Ok(existed > 0)
}

/// Merge the backup's bots; a token goes to the OS store only when the sealed part had one.
pub async fn import(db: &Db, backup: &Backup, tokens: &Tokens, report: &mut ImportReport) {
    import_with(db, backup, tokens, &KeyringTokens, report).await;
    let token = tokens.discord_bot.as_deref();
    discord::import_into(db, backup.discord_bot.as_ref(), token, &KeyringToken, SECTION, report).await;
}

/// [`import`] over any token store (tests use a fake one).
pub async fn import_with(
    db: &Db,
    backup: &Backup,
    tokens: &Tokens,
    store: &dyn BotTokens,
    report: &mut ImportReport,
) {
    for entry in &backup.telegram_bots {
        match import_bot(db, entry, tokens.telegram_bots.get(&entry.id), store).await {
            Ok(existed) => {
                let c: &mut Counts = report.counts.entry(SECTION.to_string()).or_default();
                if existed {
                    c.updated += 1;
                } else {
                    c.created += 1;
                }
            }
            Err(e) => report.warnings.push(format!("{SECTION} '@{}': {e}", one_line(&entry.username, 64))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slack_threads::telegram::bot_store;
    use crate::slack_threads::telegram::bot_tokens::FakeTokens;
    use crate::slack_threads::tests::memory_db;
    use serde_json::json;

    const TOKEN: &str = "123456:TEST-token-one";

    /// A bot with its token, a watched chat with one buffered message and a poll offset.
    async fn seeded() -> (Db, FakeTokens) {
        let db = memory_db().await;
        let now = chrono::Utc::now();
        bot_store::upsert_bot(&db, "123456", "test_bot", now).await.unwrap();
        let chat = json!({ "id": -1001234567890i64, "type": "supergroup", "title": "Test group", "username": "test_group" });
        let updates = [
            json!({ "update_id": 1, "my_chat_member": { "chat": chat, "new_chat_member": { "status": "member" } } }),
        ];
        bot_store::apply_batch(&db, "123456", &updates, now).await.unwrap();
        bot_store::set_chat_state(&db, "123456", -1001234567890, WATCHED, now).await.unwrap();
        let msg = json!({ "update_id": 2, "message": { "message_id": 5, "date": now.timestamp() + 1, "text": "hi", "chat": chat } });
        bot_store::apply_batch(&db, "123456", &[msg], now).await.unwrap();
        let tokens = FakeTokens::default();
        tokens.map.lock().unwrap().insert("123456".into(), TOKEN.into());
        (db, tokens)
    }

    #[tokio::test]
    async fn export_without_password_has_bots_and_chats_but_no_token_or_buffer() {
        let (db, store) = seeded().await;
        let mut tokens = Tokens::default();
        let backup = collect_with(&db, false, &store, &mut tokens).await.unwrap();
        assert!(tokens.telegram_bots.is_empty());
        let text = serde_json::to_string(&backup).unwrap();
        assert!(!text.contains("TEST-token-one"), "{text}");
        assert!(!text.contains("\"hi\"") && !text.contains("nextOffset"), "no buffer, no offset: {text}");
        let bot = &backup.telegram_bots[0];
        assert_eq!((bot.id.as_str(), bot.username.as_str()), ("123456", "test_bot"));
        let chat = &bot.chats[0];
        assert_eq!((chat.peer.as_str(), chat.state.as_str(), chat.username.as_deref()), ("1234567890", WATCHED, Some("test_group")));
        assert!(chat.watched_at.is_some());
    }

    #[tokio::test]
    async fn sealed_export_restores_tokens() {
        let (db, store) = seeded().await;
        let mut tokens = Tokens::default();
        let backup = collect_with(&db, true, &store, &mut tokens).await.unwrap();
        assert_eq!(tokens.telegram_bots.get("123456").map(String::as_str), Some(TOKEN));
        // Another machine: the rows and the token come back; nothing is buffered.
        let other = memory_db().await;
        let target = FakeTokens::default();
        let mut report = ImportReport::default();
        import_with(&other, &backup, &tokens, &target, &mut report).await;
        assert_eq!(report.counts[SECTION].created, 1, "{:?}", report.warnings);
        assert_eq!(target.token("123456").as_deref(), Some(TOKEN));
        let chats = bot_store::list_chats(&other, "123456", chrono::Utc::now()).await.unwrap();
        assert_eq!((chats.len(), chats[0].state.as_str()), (1, WATCHED));
        let buffered: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM telegram_bot_messages").fetch_one(&other).await.unwrap();
        assert_eq!(buffered, 0);
        // Again: updated, still one row.
        let mut report = ImportReport::default();
        import_with(&other, &backup, &tokens, &target, &mut report).await;
        assert_eq!(report.counts[SECTION].updated, 1);
        assert_eq!(bot_store::list_bots(&other).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn import_without_password_gives_no_token_and_no_poll() {
        let (db, store) = seeded().await;
        let backup = collect_with(&db, false, &store, &mut Tokens::default()).await.unwrap();
        let other = memory_db().await;
        let target = FakeTokens::default();
        let mut report = ImportReport::default();
        import_with(&other, &backup, &Tokens::default(), &target, &mut report).await;
        assert_eq!(target.token("123456"), None);
        assert_eq!(bot_store::list_bots(&other).await.unwrap().len(), 1);
        // Polling only starts from a reconcile, and a bot without a token never polls
        // (`bot_tests::a_bot_without_token_never_polls`).
        let polled: Option<String> =
            sqlx::query_scalar("SELECT last_ok_poll_at FROM telegram_bots").fetch_one(&other).await.unwrap();
        assert_eq!(polled, None);
    }

    #[tokio::test]
    async fn a_watched_chat_without_start_starts_now_and_a_restored_token_polls_again() {
        let other = memory_db().await;
        bot_store::upsert_bot(&other, "123456", "test_bot", chrono::Utc::now()).await.unwrap();
        bot_store::set_error(&other, "123456", Some("telegram_invalid_token"), true).await.unwrap();
        let backup: Backup = serde_json::from_value(json!({ "telegramBots": [{ "id": "123456", "username": "test_bot",
            "chats": [{ "chatId": -1001, "peer": "1", "state": "watched" }] }] }))
        .unwrap();
        let mut tokens = Tokens::default();
        tokens.telegram_bots.insert("123456".into(), TOKEN.into());
        let before = chrono::Utc::now().timestamp();
        import_with(&other, &backup, &tokens, &FakeTokens::default(), &mut ImportReport::default()).await;
        let start = bot_store::list_chats(&other, "123456", chrono::Utc::now()).await.unwrap()[0].watched_at;
        assert!(start.is_some_and(|s| s >= before), "{start:?}");
        assert_eq!(bot_store::bots_to_poll(&other).await.unwrap(), ["123456"], "no longer stopped");
    }

    #[tokio::test]
    async fn restoring_a_token_waits_for_the_token_lock() {
        let (db, store) = seeded().await;
        let mut tokens = Tokens::default();
        let backup = collect_with(&db, true, &store, &mut tokens).await.unwrap();
        let other = memory_db().await;
        let target = std::sync::Arc::new(FakeTokens::default());
        let held = TOKEN_LOCK.lock().await;
        let (t2, b2) = (target.clone(), backup.clone());
        let task = tokio::spawn(async move { import_with(&other, &b2, &tokens, t2.as_ref(), &mut ImportReport::default()).await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(target.token("123456"), None, "an add / validate / remove in progress keeps the store");
        drop(held);
        task.await.unwrap();
        assert_eq!(target.token("123456").as_deref(), Some(TOKEN));
    }

    #[tokio::test]
    async fn a_token_of_another_bot_skips_the_entry() {
        let (db, store) = seeded().await;
        let backup = collect_with(&db, false, &store, &mut Tokens::default()).await.unwrap();
        let mut tokens = Tokens::default();
        tokens.telegram_bots.insert("123456".into(), "999:TEST-other-bot".into());
        let other = memory_db().await;
        let target = FakeTokens::default();
        let mut report = ImportReport::default();
        import_with(&other, &backup, &tokens, &target, &mut report).await;
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert!(report.warnings[0].contains("another bot"));
        assert!(!report.warnings[0].contains("TEST-other-bot"), "the warning never holds the token");
        assert_eq!(target.token("123456"), None);
        assert!(bot_store::list_bots(&other).await.unwrap().is_empty(), "nothing of the entry is written");
    }

    #[tokio::test]
    async fn hostile_entries_are_skipped_or_cleaned() {
        let other = memory_db().await;
        let backup: Backup = serde_json::from_value(json!({ "telegramBots": [
            { "id": "../x", "username": "a" },
            { "id": "777", "username": "line\nbreak", "chats": [
                { "chatId": 1, "peer": "1 OR 1", "state": "watched" },
                { "chatId": 2, "peer": "2", "state": "owner" },
                { "chatId": 3, "peer": "3", "title": "T\u{7}", "username": "bad name", "state": "ignored", "watchedAt": 9 }
            ] }
        ] }))
        .unwrap();
        let mut report = ImportReport::default();
        import_with(&other, &backup, &Tokens::default(), &FakeTokens::default(), &mut report).await;
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        let bots = bot_store::list_bots(&other).await.unwrap();
        assert_eq!((bots.len(), bots[0].username.as_str()), (1, "line break"));
        let chats = bot_store::list_chats(&other, "777", chrono::Utc::now()).await.unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!((chats[0].title.as_str(), chats[0].username.as_deref(), chats[0].watched_at), ("T", None, None));
    }
}
