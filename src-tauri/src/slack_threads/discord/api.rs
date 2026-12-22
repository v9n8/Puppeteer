//! Read-only Discord REST client. It can build exactly the GET requests in [`Endpoint`]:
//! nothing that posts, edits, deletes, joins or unarchives exists here.
//!
//! The token goes only as `Authorization: Bot <token>` (a sensitive header, never in a URL)
//! to [`API_BASE`] (or the tests' origin); redirects are never followed; a `reqwest` error is
//! classified, never formatted (its text holds the URL). Bodies are capped (success 16 MiB,
//! error 64 KiB). Requests of one client go one at a time (`&mut self`): 429 waits the larger
//! of `Retry-After` and the body's `retry_after` (over 60 s fails at once), at most 3 retries;
//! an exhausted bucket delays the next request of its route; 5xx / network errors retry after
//! 1 and 3 units; 401 / 403 / 404 are never retried (Discord bans IPs that repeat them).

use super::{DiscordDeps, API_BASE};
use crate::slack_threads::CodedError;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, RETRY_AFTER, USER_AGENT};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ERROR_BYTES: usize = 64 * 1024;
const RATE_LIMIT_RETRIES: u32 = 3;
/// Longest wait honoured, in seconds; a longer one fails at once.
const MAX_WAIT_SECS: f64 = 60.0;
/// When a 429 says nothing about how long to wait.
const DEFAULT_WAIT_SECS: f64 = 5.0;
/// Network / 5xx backoff, in wait units.
const NETWORK_BACKOFF: [u32; 2] = [1, 3];
/// Discord asks bots for `DiscordBot (<url>, <version>)`; nothing personal in it.
const AGENT: &str = concat!("DiscordBot (https://puppeteer.invalid, ", env!("CARGO_PKG_VERSION"), ")");

/// Message Content intent bits of `/applications/@me` `flags` (full / limited).
pub const CONTENT_INTENT_BITS: u64 = (1 << 18) | (1 << 19);

/// Channel types.
pub const TEXT: u8 = 0;
pub const ANNOUNCEMENT: u8 = 5;
pub const THREAD_TYPES: [u8; 3] = [10, 11, 12];
pub const FORUM: u8 = 15;
pub const MEDIA: u8 = 16;

/// The only requests the client can make (all GET).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Me,
    App,
    MyGuilds,
    Guild(u64),
    Channel(u64),
    Message { channel: u64, id: u64 },
    Messages { channel: u64, after: u64 },
    Roles(u64),
    GuildChannels(u64),
}

impl Endpoint {
    pub fn path(self) -> String {
        match self {
            Endpoint::Me => "users/@me".into(),
            Endpoint::App => "applications/@me".into(),
            Endpoint::MyGuilds => "users/@me/guilds?limit=200".into(),
            Endpoint::Guild(g) => format!("guilds/{g}"),
            Endpoint::Channel(c) => format!("channels/{c}"),
            Endpoint::Message { channel, id } => format!("channels/{channel}/messages/{id}"),
            Endpoint::Messages { channel, after } => format!("channels/{channel}/messages?limit=100&after={after}"),
            Endpoint::Roles(g) => format!("guilds/{g}/roles"),
            Endpoint::GuildChannels(g) => format!("guilds/{g}/channels"),
        }
    }

    /// Discord rate-limits per route and major id: the kind plus its first id.
    fn route_key(self) -> String {
        match self {
            Endpoint::Me => "me".into(),
            Endpoint::App => "app".into(),
            Endpoint::MyGuilds => "my-guilds".into(),
            Endpoint::Guild(g) => format!("guild:{g}"),
            Endpoint::Channel(c) => format!("channel:{c}"),
            Endpoint::Message { channel, .. } => format!("message:{channel}"),
            Endpoint::Messages { channel, .. } => format!("messages:{channel}"),
            Endpoint::Roles(g) => format!("roles:{g}"),
            Endpoint::GuildChannels(g) => format!("guild-channels:{g}"),
        }
    }
}

/// Why a request failed. Never holds the token, the URL or Discord's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordError {
    /// 401: the token is wrong or was reset.
    InvalidToken,
    /// 403, with Discord's JSON code (50001 Missing Access, 50013 Missing Permissions…).
    NoAccess(Option<i64>),
    /// 404, with Discord's JSON code (10003 Unknown Channel, 10004 Unknown Guild…).
    NotFound(Option<i64>),
    RateLimited,
    TooLarge,
    /// Timeout, connection, 5xx, a redirect, an unexpected status or body.
    Network(&'static str),
}

impl DiscordError {
    pub fn code(&self) -> &'static str {
        match self {
            DiscordError::InvalidToken => super::INVALID_TOKEN,
            DiscordError::NoAccess(_) => super::NO_ACCESS,
            DiscordError::NotFound(_) => super::THREAD_NOT_FOUND,
            DiscordError::RateLimited => super::RATE_LIMITED,
            DiscordError::TooLarge => super::TOO_LARGE,
            DiscordError::Network(_) => super::NETWORK,
        }
    }

    /// `"<code>: <fixed English detail>"`.
    pub fn coded(&self) -> CodedError {
        let detail = match self {
            DiscordError::InvalidToken => "Discord refused the bot token",
            DiscordError::NoAccess(_) => "the bot cannot see this channel or its history",
            DiscordError::NotFound(_) => "Discord has no such thread or message",
            DiscordError::RateLimited => "Discord asked to wait longer than allowed",
            DiscordError::TooLarge => "Discord sent an answer over the size limit",
            DiscordError::Network(kind) => kind,
        };
        CodedError::new(self.code(), detail)
    }
}

/// Whether requests may go to `base`: Discord's API, or a URL under the tests' origin.
pub fn base_allowed(base: &str, test_origin: Option<&str>) -> bool {
    base == API_BASE || test_origin.is_some_and(|o| base.starts_with(&format!("{o}/")))
}

/// A `reqwest` error by kind only (its Display holds the URL).
pub(super) fn net_kind(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "request timed out"
    } else if e.is_connect() {
        "connection failed"
    } else {
        "request failed"
    }
}

/// Read a body up to `cap` bytes; more is [`DiscordError::TooLarge`] (reading stops there).
async fn read_capped(mut resp: reqwest::Response, cap: usize) -> Result<Vec<u8>, DiscordError> {
    if resp.content_length().is_some_and(|n| n > cap as u64) {
        return Err(DiscordError::TooLarge);
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| DiscordError::Network(net_kind(&e)))? {
        if out.len() + chunk.len() > cap {
            return Err(DiscordError::TooLarge);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn header_secs(headers: &HeaderMap, name: &str) -> Option<f64> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
}

#[derive(Deserialize, Default)]
struct ErrorBody {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    retry_after: Option<f64>,
}

fn error_body(bytes: &[u8]) -> ErrorBody {
    serde_json::from_slice(bytes).unwrap_or_default()
}

/// Seconds to wait after a 429: the larger of the header and the body (ms precision).
pub(super) fn wait_secs(header: Option<f64>, body: Option<f64>) -> f64 {
    let body = body.filter(|s| s.is_finite() && *s >= 0.0);
    let secs = match (header, body) {
        (None, None) => DEFAULT_WAIT_SECS,
        (h, b) => h.unwrap_or(0.0).max(b.unwrap_or(0.0)),
    };
    (secs * 1000.0).ceil() / 1000.0
}

pub struct DiscordApi {
    /// `None`: the configured base is not allowed, every call fails before sending.
    base: Option<String>,
    /// `None` when the builder failed: never a client that follows redirects.
    client: Option<reqwest::Client>,
    auth: Option<HeaderValue>,
    timeout: Duration,
    wait_unit: Duration,
    /// Route key → earliest time of its next request (an exhausted bucket).
    next_allowed: HashMap<String, Instant>,
    /// Route key → end of a bucket reset too long to wait for (> 60 s): until then its
    /// requests fail `RateLimited` without being sent (each would be another 429).
    blocked_until: HashMap<String, Instant>,
}

impl DiscordApi {
    pub fn new(deps: &DiscordDeps, token: &str) -> Self {
        let base = base_allowed(&deps.api_base, deps.test_origin.as_deref()).then(|| deps.api_base.clone());
        let client = reqwest::Client::builder()
            .connect_timeout(deps.connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok();
        let auth = HeaderValue::from_str(&format!("Bot {token}")).ok().map(|mut v| {
            v.set_sensitive(true);
            v
        });
        DiscordApi {
            base,
            client,
            auth,
            timeout: deps.timeout,
            wait_unit: deps.wait_unit,
            next_allowed: HashMap::new(),
            blocked_until: HashMap::new(),
        }
    }

    /// The one request method: GET `ep`, parsed as `T` (unknown fields ignored).
    pub async fn get_json<T: DeserializeOwned>(&mut self, ep: Endpoint) -> Result<T, DiscordError> {
        let bytes = self.get_bytes(ep).await?;
        serde_json::from_slice(&bytes).map_err(|_| DiscordError::Network("unexpected answer from Discord"))
    }

    fn note_bucket(&mut self, key: &str, headers: &HeaderMap) {
        let exhausted = headers.get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()).map(str::trim) == Some("0");
        let Some(secs) = header_secs(headers, "x-ratelimit-reset-after").filter(|_| exhausted) else {
            return;
        };
        let until = Instant::now() + self.wait_unit.mul_f64(secs);
        if secs > MAX_WAIT_SECS {
            self.blocked_until.insert(key.to_string(), until);
        } else {
            self.next_allowed.insert(key.to_string(), until);
        }
    }

    async fn get_bytes(&mut self, ep: Endpoint) -> Result<Vec<u8>, DiscordError> {
        let (Some(base), Some(client), Some(auth)) = (self.base.clone(), self.client.clone(), self.auth.clone()) else {
            return Err(DiscordError::Network("Discord API base not allowed"));
        };
        let url = format!("{base}{}", ep.path());
        let key = ep.route_key();
        let (mut rate_retries, mut net_retries) = (0u32, 0usize);
        loop {
            if self.blocked_until.get(&key).is_some_and(|until| *until > Instant::now()) {
                return Err(log_error(0, None, DiscordError::RateLimited));
            }
            if let Some(at) = self.next_allowed.get(&key).copied() {
                tokio::time::sleep(at.saturating_duration_since(Instant::now())).await;
            }
            let sent = client
                .get(&url)
                .header(AUTHORIZATION, auth.clone())
                .header(USER_AGENT, AGENT)
                .timeout(self.timeout)
                .send()
                .await;
            let resp = match sent {
                Ok(r) => r,
                Err(e) => match NETWORK_BACKOFF.get(net_retries) {
                    Some(units) => {
                        net_retries += 1;
                        tokio::time::sleep(self.wait_unit * *units).await;
                        continue;
                    }
                    None => return Err(log_error(0, None, DiscordError::Network(net_kind(&e)))),
                },
            };
            let status = resp.status().as_u16();
            self.note_bucket(&key, resp.headers());
            match status {
                200..=299 => return read_capped(resp, MAX_BODY_BYTES).await,
                429 => {
                    let header = header_secs(resp.headers(), RETRY_AFTER.as_str());
                    let body = error_body(&read_capped(resp, MAX_ERROR_BYTES).await?);
                    let wait = wait_secs(header, body.retry_after);
                    if wait > MAX_WAIT_SECS || rate_retries >= RATE_LIMIT_RETRIES {
                        return Err(log_error(status, body.code, DiscordError::RateLimited));
                    }
                    rate_retries += 1;
                    tokio::time::sleep(self.wait_unit.mul_f64(wait)).await;
                }
                500..=599 => {
                    read_capped(resp, MAX_ERROR_BYTES).await?;
                    match NETWORK_BACKOFF.get(net_retries) {
                        Some(units) => {
                            net_retries += 1;
                            tokio::time::sleep(self.wait_unit * *units).await;
                        }
                        None => return Err(log_error(status, None, DiscordError::Network("Discord server error"))),
                    }
                }
                _ => {
                    let code = error_body(&read_capped(resp, MAX_ERROR_BYTES).await?).code;
                    let e = match status {
                        401 => DiscordError::InvalidToken,
                        403 => DiscordError::NoAccess(code),
                        404 => DiscordError::NotFound(code),
                        300..=399 => DiscordError::Network("redirect refused"),
                        _ => DiscordError::Network("unexpected answer from Discord"),
                    };
                    return Err(log_error(status, code, e));
                }
            }
        }
    }
}

/// Status and Discord's numeric code only: no URL, no token, no Discord text.
fn log_error(status: u16, code: Option<i64>, e: DiscordError) -> DiscordError {
    tracing::info!(event = "discord_api_error", status, code = code.unwrap_or(0), class = e.code());
    e
}

// ---- answers (snowflakes are JSON strings) --------------------------------------------------

pub(super) fn snowflake<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        S(String),
        N(u64),
    }
    match Raw::deserialize(d)? {
        Raw::S(s) => s.parse().map_err(serde::de::Error::custom),
        Raw::N(n) => Ok(n),
    }
}

pub(super) fn opt_snowflake<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    struct Wrap(#[serde(deserialize_with = "snowflake")] u64);
    Ok(Option::<Wrap>::deserialize(d)?.map(|w| w.0))
}

/// `/users/@me`
#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    #[serde(deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub bot: bool,
}

/// `/applications/@me`
#[derive(Debug, Clone, Deserialize)]
pub struct App {
    #[serde(default)]
    pub flags: u64,
}

impl App {
    pub fn content_intent(&self) -> bool {
        self.flags & CONTENT_INTENT_BITS != 0
    }
}

/// `/guilds/{id}`
#[derive(Debug, Clone, Deserialize)]
pub struct Guild {
    #[serde(default)]
    pub name: String,
}

/// `/channels/{id}` (threads included) and `/guilds/{id}/channels` items.
#[derive(Debug, Clone, Deserialize)]
pub struct Channel {
    #[serde(deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(rename = "type", default)]
    pub kind: u8,
    #[serde(default, deserialize_with = "opt_snowflake")]
    pub guild_id: Option<u64>,
    #[serde(default, deserialize_with = "opt_snowflake")]
    pub parent_id: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
}

impl Channel {
    pub fn is_thread(&self) -> bool {
        THREAD_TYPES.contains(&self.kind)
    }
}

/// `/guilds/{id}/roles` items.
#[derive(Debug, Clone, Deserialize)]
pub struct Role {
    #[serde(deserialize_with = "snowflake")]
    pub id: u64,
    #[serde(default)]
    pub name: String,
}
