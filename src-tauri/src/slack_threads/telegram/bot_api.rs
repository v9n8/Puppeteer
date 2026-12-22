//! Read-only Telegram Bot API client. It can build exactly the methods in [`Method`] (`getMe`,
//! `getUpdates`): nothing that sends, edits, deletes or sets a webhook exists here.
//!
//! The token is part of the URL (`https://api.telegram.org/bot<token>/<method>`), so it only
//! ever goes to that origin (or a test origin), redirects are never followed, and a `reqwest`
//! error (its text holds the URL) is classified, never formatted. Bodies are capped at 10 MiB.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const API_ORIGIN: &str = "https://api.telegram.org";
/// Largest response body read (NFR: a bigger one is a network-class error).
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
/// Updates the poller asks for.
pub const ALLOWED_UPDATES: [&str; 3] = ["message", "edited_message", "my_chat_member"];
/// `retry_after` when a 429 does not say.
const DEFAULT_RETRY_AFTER: u64 = 5;

/// The only methods the client can call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    GetMe,
    GetUpdates,
}

impl Method {
    #[cfg(test)]
    pub const ALL: [Method; 2] = [Method::GetMe, Method::GetUpdates];

    pub fn name(self) -> &'static str {
        match self {
            Method::GetMe => "getMe",
            Method::GetUpdates => "getUpdates",
        }
    }
}

#[derive(Clone)]
pub struct BotApiConfig {
    /// `scheme://host[:port]`; only [`API_ORIGIN`] or `trusted_test_origin` is used.
    pub api_base: String,
    /// Tests only (`None` in the app).
    pub trusted_test_origin: Option<String>,
    /// 1 s in the app; shortened in tests. Every wait of the poller is a multiple of it.
    pub wait_unit: Duration,
    /// Server-side long-poll `timeout` (seconds).
    pub poll_timeout: u64,
    /// Whole `getUpdates` request: the long poll plus a margin, so a request frozen by sleep
    /// ends soon after wake.
    pub request_timeout: Duration,
    pub get_me_timeout: Duration,
    pub connect_timeout: Duration,
}

impl Default for BotApiConfig {
    fn default() -> Self {
        BotApiConfig {
            api_base: API_ORIGIN.into(),
            trusted_test_origin: None,
            wait_unit: Duration::from_secs(1),
            poll_timeout: 50,
            request_timeout: Duration::from_secs(65),
            get_me_timeout: Duration::from_secs(15),
            connect_timeout: Duration::from_secs(15),
        }
    }
}

/// Why a call failed. Never holds the token, the URL or Telegram's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// 401 / 404: the token is wrong or was revoked.
    InvalidToken,
    /// 409: a webhook is set, or another client polls this bot.
    Conflict,
    /// 429: wait this many seconds.
    RetryAfter(u64),
    /// Timeout, connection, 5xx, an unexpected status or body, a body over the cap.
    Network(&'static str),
}

impl ApiError {
    /// The code the UI and `last_error` show.
    pub fn code(&self) -> &'static str {
        match self {
            ApiError::InvalidToken => super::TELEGRAM_INVALID_TOKEN,
            ApiError::Conflict => super::TELEGRAM_BOT_CONFLICT,
            ApiError::RetryAfter(_) | ApiError::Network(_) => super::TELEGRAM_NETWORK,
        }
    }

    /// `"<code>: <fixed English detail>"` for a command.
    pub fn coded(&self) -> crate::slack_threads::CodedError {
        let detail = match self {
            ApiError::InvalidToken => "Telegram refused the bot token",
            ApiError::Conflict => "the bot is used by a webhook or another app",
            ApiError::RetryAfter(_) => "Telegram asked to wait before the next request",
            ApiError::Network(kind) => kind,
        };
        crate::slack_threads::CodedError::new(self.code(), detail)
    }
}

/// `getMe`: the bot behind a token.
#[derive(Debug, Clone, Deserialize)]
pub struct BotUser {
    pub id: i64,
    #[serde(default)]
    pub is_bot: bool,
    #[serde(default)]
    pub username: Option<String>,
}

/// `<digits>:<token chars>` → the bot id. Anything else is refused before any request.
pub fn parse_token(raw: &str) -> Option<String> {
    let (id, secret) = raw.split_once(':')?;
    let id_ok = (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    let secret_ok = (1..=100).contains(&secret.len())
        && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    (id_ok && secret_ok).then(|| id.to_string())
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error_code: Option<u16>,
    #[serde(default)]
    parameters: Option<Value>,
}

pub struct BotApi {
    base: String,
    /// `None` when the builder failed: every call is then a network error, never a client
    /// that follows redirects.
    client: Option<reqwest::Client>,
    cfg: BotApiConfig,
}

/// A `reqwest` error by kind only (its Display holds the URL, so the token).
fn net_kind(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "request timed out"
    } else if e.is_connect() {
        "connection failed"
    } else {
        "request failed"
    }
}

fn by_status(status: u16, parameters: Option<&Value>) -> ApiError {
    match status {
        401 | 404 => ApiError::InvalidToken,
        409 => ApiError::Conflict,
        429 => ApiError::RetryAfter(
            parameters
                .and_then(|p| p.get("retry_after"))
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_RETRY_AFTER),
        ),
        500..=599 => ApiError::Network("Telegram server error"),
        _ => ApiError::Network("unexpected answer from Telegram"),
    }
}

impl BotApi {
    pub fn new(cfg: &BotApiConfig) -> Self {
        let trusted = cfg.trusted_test_origin.as_deref() == Some(cfg.api_base.as_str());
        let base = if trusted { cfg.api_base.clone() } else { API_ORIGIN.to_string() };
        let client = reqwest::Client::builder()
            .connect_timeout(cfg.connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok();
        BotApi { base, client, cfg: cfg.clone() }
    }

    async fn call<T: DeserializeOwned>(&self, token: &str, method: Method, body: Value, timeout: Duration) -> Result<T, ApiError> {
        if parse_token(token).is_none() {
            return Err(ApiError::InvalidToken);
        }
        let client = self.client.as_ref().ok_or(ApiError::Network("client unavailable"))?;
        let url = format!("{}/bot{token}/{}", self.base, method.name());
        let mut resp = client
            .post(url)
            .timeout(timeout)
            .json(&body)
            .send()
            .await
            .map_err(|e| ApiError::Network(net_kind(&e)))?;
        let status = resp.status().as_u16();
        if resp.content_length().is_some_and(|n| n > MAX_BODY_BYTES as u64) {
            return Err(ApiError::Network("answer too large"));
        }
        let mut bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| ApiError::Network(net_kind(&e)))? {
            if bytes.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(ApiError::Network("answer too large"));
            }
            bytes.extend_from_slice(&chunk);
        }
        let envelope: Option<Envelope> = serde_json::from_slice(&bytes).ok();
        match envelope {
            Some(Envelope { ok: true, result: Some(result), .. }) if status == 200 => {
                serde_json::from_value(result).map_err(|_| ApiError::Network("unexpected answer from Telegram"))
            }
            Some(e) => Err(by_status(e.error_code.unwrap_or(status), e.parameters.as_ref())),
            None => Err(by_status(status, None)),
        }
    }

    /// A client whose builder failed (tests).
    #[cfg(test)]
    pub fn without_client(cfg: &BotApiConfig) -> Self {
        BotApi { client: None, ..BotApi::new(cfg) }
    }

    /// Where requests go (tests check the fallback).
    #[cfg(test)]
    pub fn base(&self) -> &str {
        &self.base
    }

    pub async fn get_me(&self, token: &str) -> Result<BotUser, ApiError> {
        self.call(token, Method::GetMe, json!({}), self.cfg.get_me_timeout).await
    }

    /// One long poll from `offset`; the updates as raw JSON (each one is read on its own, so a
    /// shape this build does not know never blocks the others).
    pub async fn get_updates(&self, token: &str, offset: i64) -> Result<Vec<Value>, ApiError> {
        let body = json!({
            "offset": offset,
            "timeout": self.cfg.poll_timeout,
            "allowed_updates": ALLOWED_UPDATES,
        });
        self.call(token, Method::GetUpdates, body, self.cfg.request_timeout).await
    }
}
