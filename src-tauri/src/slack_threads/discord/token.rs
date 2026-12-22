//! The Discord bot token: its shape check, and where it lives — the OS secret store through
//! `crate::secrets` (never the OS store crate here, so Windows chunking and the strict "name the
//! store" errors apply). Store calls can block (a Keychain prompt, D-Bus), so they run in
//! `spawn_blocking`. The trait lets the commands, the job and the backup be tested with a store
//! that fails, without the machine's store.

use async_trait::async_trait;

/// Serialises set / validate / delete (HTTP included), so the row and the stored token always
/// end as one of the serial orders. The job reads the token without it.
pub static TOKEN_OP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Longest token accepted (today's are ~72 characters).
const MAX_TOKEN_CHARS: usize = 200;

/// The token as pasted → the token sent: outer whitespace and a leading `Bot ` (any ASCII
/// case) dropped. `None` (nothing is sent anywhere) for an empty token, inner whitespace,
/// fewer than two `.`, over 200 characters, or a character outside `[A-Za-z0-9._-]`.
pub fn parse_token(raw: &str) -> Option<String> {
    let s = raw.trim();
    let s = match s.get(..4) {
        Some(p) if p.eq_ignore_ascii_case("bot ") => s[4..].trim(),
        _ => s,
    };
    let ok = !s.is_empty()
        && s.len() <= MAX_TOKEN_CHARS
        && s.bytes().filter(|b| *b == b'.').count() >= 2
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    ok.then(|| s.to_string())
}

#[async_trait]
pub trait DiscordTokens: Send + Sync {
    /// `None`: no token stored. An error: the store could not be read.
    async fn get(&self) -> Result<Option<String>, String>;
    async fn set(&self, token: &str) -> Result<(), String>;
    async fn clear(&self) -> Result<(), String>;
}

/// The real store.
pub struct KeyringToken;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|_| "secret store task failed".to_string())?
}

#[async_trait]
impl DiscordTokens for KeyringToken {
    async fn get(&self) -> Result<Option<String>, String> {
        blocking(crate::secrets::channels::get_discord_bot_token).await
    }

    async fn set(&self, token: &str) -> Result<(), String> {
        let token = token.to_string();
        blocking(move || crate::secrets::channels::set_discord_bot_token(&token)).await
    }

    async fn clear(&self) -> Result<(), String> {
        blocking(crate::secrets::channels::delete_discord_bot_token).await
    }
}

/// An in-memory store for tests; `fail` makes every call fail like an unreachable OS store.
#[cfg(test)]
#[derive(Default)]
pub struct FakeToken {
    pub token: std::sync::Mutex<Option<String>>,
    pub fail: std::sync::atomic::AtomicBool,
    pub gets: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
impl FakeToken {
    pub fn with(token: &str) -> Self {
        let f = FakeToken::default();
        *f.token.lock().unwrap() = Some(token.to_string());
        f
    }

    pub fn stored(&self) -> Option<String> {
        self.token.lock().unwrap().clone()
    }

    fn check(&self) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            Err(format!("{} unavailable: no D-Bus session", crate::secrets::store_name()))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[async_trait]
impl DiscordTokens for FakeToken {
    async fn get(&self) -> Result<Option<String>, String> {
        self.gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.check()?;
        Ok(self.stored())
    }

    async fn set(&self, token: &str) -> Result<(), String> {
        self.check()?;
        // A slow store, so concurrent operations would interleave without the lock.
        tokio::task::yield_now().await;
        *self.token.lock().unwrap() = Some(token.to_string());
        Ok(())
    }

    async fn clear(&self) -> Result<(), String> {
        self.check()?;
        tokio::task::yield_now().await;
        *self.token.lock().unwrap() = None;
        Ok(())
    }
}
