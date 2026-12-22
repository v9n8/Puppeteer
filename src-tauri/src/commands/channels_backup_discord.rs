//! The Discord bot in a settings backup: its id and name in the plain part, its token only in
//! the sealed part (a backup with a password). Server count, intent and errors stay on the
//! machine (the next Validate reads them again). Imported without its token, the bot shows
//! "No token"; a token of another bot left in the store is cleared, never reused.

use crate::commands::settings_backup::{Counts, ImportReport};
use crate::db::Db;
use crate::slack_threads::discord::link::snowflake;
use crate::slack_threads::discord::token::{parse_token, DiscordTokens, TOKEN_OP};
use crate::slack_threads::untrusted::one_line;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordBotEntry {
    pub id: String,
    pub name: String,
}

/// The bot row; with `with_secrets`, its token (OS store) into `token`.
pub async fn collect(
    db: &Db,
    with_secrets: bool,
    store: &dyn DiscordTokens,
    token: &mut Option<String>,
) -> Result<Option<DiscordBotEntry>, String> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT id, name FROM discord_bots ORDER BY added_at DESC LIMIT 1")
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some((id, name)) = row else {
        return Ok(None);
    };
    if with_secrets {
        // A store that cannot be read fails the export: a password backup silently without
        // the token would only show "No token" after its import.
        *token = store
            .get()
            .await
            .map_err(|_| format!("secret_store_unavailable: {}", crate::secrets::store_name()))?;
    }
    Ok(Some(DiscordBotEntry { id, name }))
}

/// Write the row (one bot per app) and, when the sealed part had one, the token. `Ok(true)`
/// when that bot was already here. Same order as `bot::set`: the store changes first, with no
/// DB transaction open (an OS store may wait on a Keychain / D-Bus prompt, and an open write
/// transaction would lock every other DB write meanwhile); a failed DB write puts the previous
/// token back.
pub async fn import(db: &Db, entry: &DiscordBotEntry, token: Option<&str>, store: &dyn DiscordTokens) -> Result<bool, String> {
    if snowflake(&entry.id).is_none() {
        return Err("not a bot id".into());
    }
    let token = match token {
        Some(t) => Some(parse_token(t).ok_or("not a bot token")?),
        None => None,
    };
    let _lock = TOKEN_OP.lock().await;
    let stored_id: Option<String> = sqlx::query_scalar("SELECT id FROM discord_bots LIMIT 1")
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let same = stored_id.as_deref() == Some(entry.id.as_str());
    // Another bot's token must not serve the imported one: cleared when none comes with it.
    let previous = match (&token, same) {
        (None, true) => None,
        _ => Some(store.get().await?),
    };
    match &token {
        Some(t) => store.set(t).await?,
        None if !same => store.clear().await?,
        None => {}
    }
    if let Err(e) = write_row(db, entry).await {
        if let Some(previous) = previous {
            let undo = match previous {
                Some(old) => store.set(&old).await,
                None => store.clear().await,
            };
            if undo.is_err() {
                tracing::warn!(event = "discord_backup_token_undo_failed");
            }
        }
        return Err(e.to_string());
    }
    Ok(same)
}

/// The one bot row, replacing any other, in one transaction.
async fn write_row(db: &Db, entry: &DiscordBotEntry) -> Result<(), sqlx::Error> {
    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM discord_bots WHERE id <> ?").bind(&entry.id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO discord_bots (id, name, added_at) VALUES (?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET name = excluded.name",
    )
    .bind(&entry.id)
    .bind(one_line(&entry.name, 64))
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// [`import`] for a backup that has a Discord bot, counted under `section`.
pub async fn import_into(
    db: &Db,
    entry: Option<&DiscordBotEntry>,
    token: Option<&str>,
    store: &dyn DiscordTokens,
    section: &str,
    report: &mut ImportReport,
) {
    let Some(entry) = entry else { return };
    match import(db, entry, token, store).await {
        Ok(existed) => {
            let c: &mut Counts = report.counts.entry(section.to_string()).or_default();
            if existed {
                c.updated += 1;
            } else {
                c.created += 1;
            }
        }
        Err(e) => report.warnings.push(format!("{section} '{}': {e}", one_line(&entry.name, 64))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slack_threads::discord::token::FakeToken;
    use crate::slack_threads::tests::memory_db;

    const TOKEN: &str = "TEST.TEST.backup-token";
    const BOT: &str = "900000000000000001";

    async fn seeded() -> (Db, FakeToken) {
        let db = memory_db().await;
        sqlx::query("INSERT INTO discord_bots (id, name, guild_count, intent_on, added_at) VALUES (?, 'Reader', 3, 1, 'x')")
            .bind(BOT)
            .execute(&db)
            .await
            .unwrap();
        (db, FakeToken::with(TOKEN))
    }

    #[tokio::test]
    async fn collect_without_secrets_has_the_bot_but_no_token() {
        let (db, store) = seeded().await;
        let mut token = None;
        let entry = collect(&db, false, &store, &mut token).await.unwrap();
        assert_eq!(token, None);
        assert_eq!(entry, Some(DiscordBotEntry { id: BOT.into(), name: "Reader".into() }));
        let text = serde_json::to_string(&entry).unwrap();
        assert!(!text.contains("backup-token"), "{text}");
        assert_eq!(store.gets.load(std::sync::atomic::Ordering::SeqCst), 0, "the store is not even read");
    }

    #[tokio::test]
    async fn collect_with_secrets_fails_when_the_store_cannot_be_read() {
        let (db, store) = seeded().await;
        store.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut token = None;
        let e = collect(&db, true, &store, &mut token).await.unwrap_err();
        assert_eq!(e, format!("secret_store_unavailable: {}", crate::secrets::store_name()));
        // Without a password the store is not read, so the export goes on.
        assert!(collect(&db, false, &store, &mut token).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_db_failure_leaves_the_store_as_it_was() {
        let other = memory_db().await;
        // The row write fails (like `database is locked`) after the bot lookup succeeded.
        sqlx::query("CREATE TRIGGER no_bot BEFORE INSERT ON discord_bots BEGIN SELECT RAISE(ABORT, 'locked'); END")
            .execute(&other)
            .await
            .unwrap();
        let target = FakeToken::with("TEST.TEST.other-bot");
        let entry = DiscordBotEntry { id: BOT.into(), name: "Reader".into() };
        // With a token (would replace) and without one (would clear): neither touches the store.
        assert!(import(&other, &entry, Some(TOKEN), &target).await.is_err());
        assert!(import(&other, &entry, None, &target).await.is_err());
        assert_eq!(target.stored().as_deref(), Some("TEST.TEST.other-bot"));
    }

    /// A token store that, on every call, checks the DB still takes a write (no transaction of
    /// the import is open on the one-connection test pool).
    struct ProbeStore {
        inner: FakeToken,
        db: Db,
        blocked: std::sync::atomic::AtomicUsize,
    }

    impl ProbeStore {
        async fn probe(&self) {
            let write = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('probe', 'x')").execute(&self.db);
            if !matches!(tokio::time::timeout(std::time::Duration::from_secs(2), write).await, Ok(Ok(_))) {
                self.blocked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }

    #[async_trait::async_trait]
    impl DiscordTokens for ProbeStore {
        async fn get(&self) -> Result<Option<String>, String> {
            self.probe().await;
            self.inner.get().await
        }
        async fn set(&self, token: &str) -> Result<(), String> {
            self.probe().await;
            self.inner.set(token).await
        }
        async fn clear(&self) -> Result<(), String> {
            self.probe().await;
            self.inner.clear().await
        }
    }

    #[tokio::test]
    async fn the_store_is_never_called_inside_a_db_transaction() {
        let db = memory_db().await;
        sqlx::query("INSERT INTO discord_bots (id, name, added_at) VALUES ('900000000000000009', 'Old', 'x')")
            .execute(&db)
            .await
            .unwrap();
        let store = ProbeStore { inner: FakeToken::with("TEST.TEST.other-bot"), db: db.clone(), blocked: Default::default() };
        let entry = DiscordBotEntry { id: BOT.into(), name: "Reader".into() };
        import(&db, &entry, Some(TOKEN), &store).await.unwrap();
        // A failed row write: the undo also runs with no transaction open.
        sqlx::query("CREATE TRIGGER no_bot BEFORE INSERT ON discord_bots BEGIN SELECT RAISE(ABORT, 'locked'); END")
            .execute(&db)
            .await
            .unwrap();
        let other = DiscordBotEntry { id: "900000000000000008".into(), name: "Other".into() };
        assert!(import(&db, &other, None, &store).await.is_err());
        assert_eq!(store.inner.stored().as_deref(), Some(TOKEN), "the undo put the token back");
        assert_eq!(store.blocked.load(std::sync::atomic::Ordering::SeqCst), 0, "a store call found the DB locked");
    }

    #[tokio::test]
    async fn import_with_token_restores_it() {
        let (db, store) = seeded().await;
        let mut token = None;
        let entry = collect(&db, true, &store, &mut token).await.unwrap().unwrap();
        assert_eq!(token.as_deref(), Some(TOKEN));
        let other = memory_db().await;
        let target = FakeToken::default();
        let mut report = ImportReport::default();
        import_into(&other, Some(&entry), token.as_deref(), &target, "channelBots", &mut report).await;
        assert_eq!(target.stored().as_deref(), Some(TOKEN));
        let name: String = sqlx::query_scalar("SELECT name FROM discord_bots WHERE id = ?").bind(BOT).fetch_one(&other).await.unwrap();
        assert_eq!(name, "Reader");
        assert_eq!(report.counts["channelBots"].created, 1);
    }

    #[tokio::test]
    async fn import_without_token_gives_a_no_token_row() {
        let other = memory_db().await;
        // Another bot's token is in this machine's store: it must not serve the imported bot.
        let target = FakeToken::with("TEST.TEST.other-bot");
        sqlx::query("INSERT INTO discord_bots (id, name, added_at) VALUES ('900000000000000009', 'Old', 'x')")
            .execute(&other)
            .await
            .unwrap();
        let entry = DiscordBotEntry { id: BOT.into(), name: "Reader\nX".into() };
        let mut report = ImportReport::default();
        import_into(&other, Some(&entry), None, &target, "channelBots", &mut report).await;
        assert_eq!(target.stored(), None, "no token: the row shows \"No token\"");
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, name FROM discord_bots").fetch_all(&other).await.unwrap();
        assert_eq!(rows, vec![(BOT.to_string(), "Reader X".to_string())], "one bot per app, name on one line");
        // A bad id or token is a warning, not a row.
        let bad = DiscordBotEntry { id: "12".into(), name: "x".into() };
        import_into(&other, Some(&bad), None, &target, "channelBots", &mut report).await;
        import_into(&other, Some(&entry), Some("not a token"), &target, "channelBots", &mut report).await;
        assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
    }
}
