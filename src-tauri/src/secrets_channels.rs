//! Chat bot tokens (Telegram, Discord) in the consolidated OS store item, like every other secret:
//! no extra prompt, and on Windows the item is split into chunks by the shared writer. Strict
//! reads: a store that cannot be read is an error naming it (Linux without a Secret Service
//! included), never an empty stand-in, and a failed write leaves the cache as it was. There is
//! no file fallback.

use super::auto_backup::named;
use super::{loaded_strict, persist, CACHE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One field of the store: bot id → token, per chat service.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct ChannelSecrets {
    #[serde(default)]
    pub(super) telegram_bots: BTreeMap<String, String>,
    /// The one Discord bot's token (one bot per app).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) discord_bot: Option<String>,
}

/// Change the chat tokens with `f`; persisted only when `f` changed something.
fn edit(f: impl FnOnce(&mut ChannelSecrets)) -> Result<(), String> {
    let mut guard = CACHE.lock().map_err(|_| named("secret cache poisoned"))?;
    let store = loaded_strict(&mut guard).map_err(named)?;
    let previous = store.channels.clone();
    f(&mut store.channels);
    if store.channels == previous {
        return Ok(());
    }
    if let Err(e) = persist(store) {
        store.channels = previous;
        return Err(named(e));
    }
    Ok(())
}

pub fn set_telegram_bot_token(bot_id: &str, token: &str) -> Result<(), String> {
    edit(|c| {
        c.telegram_bots.insert(bot_id.to_string(), token.to_string());
    })
}

/// No-op when the bot has no token.
pub fn delete_telegram_bot_token(bot_id: &str) -> Result<(), String> {
    edit(|c| {
        c.telegram_bots.remove(bot_id);
    })
}

/// The bot's token, or `None` when none is stored. Fails when the store cannot be read.
pub fn get_telegram_bot_token(bot_id: &str) -> Result<Option<String>, String> {
    let mut guard = CACHE.lock().map_err(|_| named("secret cache poisoned"))?;
    let store = loaded_strict(&mut guard).map_err(named)?;
    Ok(store.channels.telegram_bots.get(bot_id).filter(|t| !t.is_empty()).cloned())
}

pub fn set_discord_bot_token(token: &str) -> Result<(), String> {
    edit(|c| c.discord_bot = Some(token.to_string()))
}

/// No-op when no token is stored.
pub fn delete_discord_bot_token() -> Result<(), String> {
    edit(|c| c.discord_bot = None)
}

/// The Discord bot's token, or `None`. Fails when the store cannot be read.
pub fn get_discord_bot_token() -> Result<Option<String>, String> {
    let mut guard = CACHE.lock().map_err(|_| named("secret cache poisoned"))?;
    let store = loaded_strict(&mut guard).map_err(named)?;
    Ok(store.channels.discord_bot.clone().filter(|t| !t.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{mem, Items};
    use super::super::{read_store, write_raw, SecretStore, STORE_NAME};
    use super::*;

    const TOKENS: [(&str, &str); 3] =
        [("111", "111:TEST-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), ("222", "222:TEST-bbbb"), ("333", "333:TEST-c_c-c")];

    #[test]
    fn three_bot_tokens_round_trip_through_a_2560_byte_store() {
        // Other secrets push the store well over one Windows item, so it is split into chunks.
        let mut store = SecretStore::default();
        for i in 0..40 {
            store.github.insert(format!("acc-{i}"), format!("ghp_é{i:0>80}"));
        }
        for (id, token) in TOKENS {
            store.channels.telegram_bots.insert(id.into(), token.into());
        }
        let json = serde_json::to_string(&store).unwrap();
        assert!(json.len() > 2560);
        let items = Items::default();
        let layout = write_raw(&mem(&items, 2560, None), &json, None, Some(2560)).unwrap();
        assert!(layout.is_some_and(|c| c.count > 1), "split into chunks");
        let back = read_store(&mem(&items, 2560, None)).unwrap();
        for (id, token) in TOKENS {
            assert_eq!(back.channels.telegram_bots.get(id).map(String::as_str), Some(token));
        }
        assert_eq!(back.github.len(), 40, "the other secrets are kept");
    }

    #[test]
    fn discord_token_round_trips_through_a_2560_byte_store_beside_telegram_tokens() {
        let mut store = SecretStore::default();
        for i in 0..40 {
            store.github.insert(format!("acc-{i}"), format!("ghp_é{i:0>80}"));
        }
        for (id, token) in TOKENS {
            store.channels.telegram_bots.insert(id.into(), token.into());
        }
        store.channels.discord_bot = Some("TEST.TEST.discord-1".into());
        let json = serde_json::to_string(&store).unwrap();
        let items = Items::default();
        let layout = write_raw(&mem(&items, 2560, None), &json, None, Some(2560)).unwrap();
        assert!(layout.is_some_and(|c| c.count > 1), "split into chunks");
        let mut back = read_store(&mem(&items, 2560, None)).unwrap();
        assert_eq!(back.channels.discord_bot.as_deref(), Some("TEST.TEST.discord-1"));
        assert_eq!(back.channels.telegram_bots.len(), 3, "Telegram tokens are kept");
        // Deleted: the field is gone, the rest stays.
        back.channels.discord_bot = None;
        let json = serde_json::to_string(&back).unwrap();
        assert!(!json.contains("discord"), "{json}");
        write_raw(&mem(&items, 2560, None), &json, None, Some(2560)).unwrap();
        let again = read_store(&mem(&items, 2560, None)).unwrap();
        assert_eq!(again.channels.discord_bot, None);
        assert_eq!((again.channels.telegram_bots.len(), again.github.len()), (3, 40));
    }

    #[test]
    fn discord_token_absent_reads_none() {
        let old: SecretStore = serde_json::from_str("{}").unwrap();
        assert_eq!(old.channels.discord_bot, None);
    }

    #[test]
    fn an_unreachable_store_names_it() {
        let items = Items::default();
        let err = read_store(&mem(&items, usize::MAX, Some("*".into()))).err().expect("unreachable");
        assert!(named(err).starts_with(STORE_NAME));
    }

    #[test]
    fn store_without_the_field_reads_as_no_bots() {
        let old: SecretStore = serde_json::from_str("{}").unwrap();
        assert!(old.channels.telegram_bots.is_empty());
    }

    #[test]
    fn set_get_delete_round_trip() {
        let id = format!("9{}", std::process::id());
        assert_eq!(get_telegram_bot_token(&id).unwrap(), None);
        set_telegram_bot_token(&id, "1:TEST-one").unwrap();
        set_telegram_bot_token(&id, "1:TEST-two").unwrap();
        assert_eq!(get_telegram_bot_token(&id).unwrap().as_deref(), Some("1:TEST-two"));
        delete_telegram_bot_token(&id).unwrap();
        assert_eq!(get_telegram_bot_token(&id).unwrap(), None);
        // Deleting what is not there changes nothing.
        delete_telegram_bot_token(&id).unwrap();
    }
}
