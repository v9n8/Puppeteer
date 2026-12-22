//! Where bot tokens live: the OS secret store through `crate::secrets` (never the OS store crate here,
//! so Windows chunking and the strict "name the store" errors apply). Store calls can block
//! (a Keychain prompt, D-Bus), so they run in `spawn_blocking`. The trait lets the commands,
//! the poller and the backup be tested with a store that fails, without the machine's store.

use async_trait::async_trait;

/// Serialises add / validate / remove, so two token writes for one bot never interleave.
pub static TOKEN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[async_trait]
pub trait BotTokens: Send + Sync {
    async fn set(&self, bot_id: &str, token: &str) -> Result<(), String>;
    /// `None`: no token stored. An error: the store could not be read.
    async fn get(&self, bot_id: &str) -> Result<Option<String>, String>;
    async fn delete(&self, bot_id: &str) -> Result<(), String>;
}

/// The real store.
pub struct KeyringTokens;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|_| "secret store task failed".to_string())?
}

#[async_trait]
impl BotTokens for KeyringTokens {
    async fn set(&self, bot_id: &str, token: &str) -> Result<(), String> {
        let (id, token) = (bot_id.to_string(), token.to_string());
        blocking(move || crate::secrets::channels::set_telegram_bot_token(&id, &token)).await
    }

    async fn get(&self, bot_id: &str) -> Result<Option<String>, String> {
        let id = bot_id.to_string();
        blocking(move || crate::secrets::channels::get_telegram_bot_token(&id)).await
    }

    async fn delete(&self, bot_id: &str) -> Result<(), String> {
        let id = bot_id.to_string();
        blocking(move || crate::secrets::channels::delete_telegram_bot_token(&id)).await
    }
}

/// An in-memory store for tests; `fail` makes every call fail like an unreachable OS store.
#[cfg(test)]
#[derive(Default)]
pub struct FakeTokens {
    pub map: std::sync::Mutex<std::collections::HashMap<String, String>>,
    pub fail: std::sync::atomic::AtomicBool,
    pub gets: std::sync::atomic::AtomicUsize,
    /// A slow store: `delete` waits this long first.
    pub delete_delay_ms: std::sync::atomic::AtomicU64,
}

#[cfg(test)]
impl FakeTokens {
    fn check(&self) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            Err(format!("{} unavailable: no D-Bus session", crate::secrets::store_name()))
        } else {
            Ok(())
        }
    }

    pub fn token(&self, bot_id: &str) -> Option<String> {
        self.map.lock().unwrap().get(bot_id).cloned()
    }
}

#[cfg(test)]
#[async_trait]
impl BotTokens for FakeTokens {
    async fn set(&self, bot_id: &str, token: &str) -> Result<(), String> {
        self.check()?;
        self.map.lock().unwrap().insert(bot_id.into(), token.into());
        Ok(())
    }

    async fn get(&self, bot_id: &str) -> Result<Option<String>, String> {
        self.gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.check()?;
        Ok(self.token(bot_id))
    }

    async fn delete(&self, bot_id: &str) -> Result<(), String> {
        let delay = self.delete_delay_ms.load(std::sync::atomic::Ordering::SeqCst);
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        self.check()?;
        self.map.lock().unwrap().remove(bot_id);
        Ok(())
    }
}
