//! Discord threads, read only: a bot the user creates and invites reads threads through the
//! REST API (GET only; nothing is ever posted, joined or unarchived). A thread becomes a
//! `source='discord'` row keyed `dc:<thread id>` + [`snowflake_ts`], fetched by the thread job.
//!
//! - `link`: strict message / thread links (pure; same vectors as `src/lib/discordLink.ts`)
//! - `token`: the bot token in the OS secret store, and its shape check
//! - `api`: the client (closed set of GET endpoints, body caps, rate limits)
//! - `markdown`: Discord markdown → escaped mrkdwn (pure); `message`: message JSON → rows
//! - `bot`: set / validate / delete the bot, add a thread by link
//! - `fetch`: the job's Discord arm and the token-less CDN downloader

pub mod api;
pub mod bot;
pub mod fetch;
pub mod link;
pub mod markdown;
pub mod message;
pub mod token;

use std::sync::Arc;
use std::time::Duration;
use token::DiscordTokens;

/// The prop behind every Discord command and job.
pub const FEATURE: &str = "integrations.discord";

/// The only API origin the token is sent to.
pub const API_BASE: &str = "https://discord.com/api/v10/";
/// Avatars are built from it; attachments carry their own CDN URL.
pub const CDN_BASE: &str = "https://cdn.discordapp.com/";
/// Hosts attachments are downloaded from (no token).
pub const CDN_HOSTS: [&str; 2] = ["cdn.discordapp.com", "media.discordapp.net"];

pub const INVALID_TOKEN: &str = "discord_invalid_token";
pub const NO_TOKEN: &str = "discord_no_token";
pub const INVALID_LINK: &str = "discord_invalid_link";
pub const DM_UNSUPPORTED: &str = "discord_dm_unsupported";
pub const NOT_IN_GUILD: &str = "discord_not_in_guild";
pub const NO_ACCESS: &str = "discord_no_access";
pub const NOT_A_THREAD: &str = "discord_not_a_thread";
pub const INTENT_OFF: &str = "content_intent_off";
pub const RATE_LIMITED: &str = "discord_rate_limited";
pub const NETWORK: &str = "discord_network";
pub const TOO_LARGE: &str = "discord_too_large";
pub const THREAD_NOT_FOUND: &str = "thread_not_found";
/// The OS secret store refused or could not be read (detail: the store's name).
pub const SECRET_STORE_UNAVAILABLE: &str = "secret_store_unavailable";

/// Discord's epoch (2015-01-01) in Unix milliseconds.
const EPOCH_MS: u64 = 1_420_070_400_000;

/// Unix seconds a snowflake was made at.
pub fn snowflake_secs(id: u64) -> u64 {
    ((id >> 22) + EPOCH_MS) / 1000
}

/// `ts` of a thread or a message: `<unix secs>.<id padded to 20 digits>`. The padding keeps
/// string order, `ts_key` order and snowflake order the same.
pub fn snowflake_ts(id: u64) -> String {
    format!("{}.{:020}", snowflake_secs(id), id)
}

/// `channel_id` of a thread row.
pub fn channel_key(thread: u64) -> String {
    format!("dc:{thread}")
}

/// `team_id` of a guild's users: `-`, not `:`, because it becomes a directory name (avatars).
pub fn team_key(guild: u64) -> String {
    format!("dc-{guild}")
}

/// Where the job and the commands reach Discord. Tests swap every part.
#[derive(Clone)]
pub struct DiscordDeps {
    pub tokens: Arc<dyn DiscordTokens>,
    /// [`API_BASE`], or a URL under `test_origin`.
    pub api_base: String,
    pub cdn_base: String,
    /// `scheme://host:port` allowed besides Discord (tests only; `None` in the app).
    pub test_origin: Option<String>,
    /// 1 s in the app; every wait is a multiple of it.
    pub wait_unit: Duration,
    pub timeout: Duration,
    pub connect_timeout: Duration,
    /// Attachments: max time without a body chunk.
    pub download_idle: Duration,
}

impl Default for DiscordDeps {
    fn default() -> Self {
        DiscordDeps {
            tokens: default_tokens(),
            api_base: default_base(API_BASE),
            cdn_base: default_base(CDN_BASE),
            test_origin: None,
            wait_unit: Duration::from_secs(1),
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(15),
            download_idle: Duration::from_secs(30),
        }
    }
}

#[cfg(not(test))]
fn default_tokens() -> Arc<dyn DiscordTokens> {
    Arc::new(token::KeyringToken)
}

/// Tests never read the machine's store.
#[cfg(test)]
fn default_tokens() -> Arc<dyn DiscordTokens> {
    Arc::new(token::FakeToken::default())
}

#[cfg(not(test))]
fn default_base(base: &str) -> String {
    base.to_string()
}

/// A test that forgets the fake server reaches nothing (an unroutable port), never discord.com.
#[cfg(test)]
fn default_base(_base: &str) -> String {
    "http://127.0.0.1:9/".to_string()
}

#[cfg(test)]
mod api_tests;
#[cfg(test)]
mod bot_tests;
#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod fetch_files_tests;
#[cfg(test)]
mod fetch_tests;
#[cfg(test)]
mod unit_tests;
