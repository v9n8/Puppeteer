//! Account error codes of the Calendar screen (`gcalendar`): every failure is
//! classified where it is raised, from the HTTP status, Google's error reason
//! or the reqwest error kind, never from the message text. The read path sends
//! the code as is; the write path turns it into a coded error string.

use serde::{Deserialize, Serialize};

/// Why an account could not be read. Decided where the error is raised, from
/// the HTTP status, Google's error reason or the reqwest error kind, so the UI
/// shows a translated sentence per code and keeps `message` as raw detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountErrorCode {
    /// Sign-in expired or revoked: reconnecting the account fixes it.
    Auth,
    /// Google refused the call for lack of permission (403 with a permission
    /// reason), e.g. the calendar scope is missing.
    Scope,
    /// Google asked to slow down: a 429, or a 403 with `rateLimitExceeded` /
    /// `userRateLimitExceeded`. Waiting fixes it, signing in again does not.
    RateLimit,
    /// The request never got a reply (offline, DNS, timeout).
    Network,
    Other,
}

impl AccountErrorCode {
    /// The code a write error starts with (`<code>: <English detail>`, the
    /// convention `BACKEND_ERRORS` of the UI reads).
    fn write_code(self) -> &'static str {
        match self {
            Self::Auth => "calendar_auth",
            Self::Scope => "calendar_scope",
            Self::RateLimit => "calendar_rate_limit",
            Self::Network => "calendar_network",
            Self::Other => "calendar_failed",
        }
    }
}

/// A failed Google call: its code plus the raw text for the detail.
#[derive(Debug)]
pub(super) struct FetchError {
    pub(super) code: AccountErrorCode,
    pub(super) message: String,
    /// Seconds Google asked to wait (`Retry-After`), when it said so.
    pub(super) retry_after_secs: Option<u64>,
}

impl FetchError {
    pub(super) fn from_reqwest(context: &str, e: reqwest::Error) -> Self {
        Self::new(code_for_reqwest(&e), format!("{context}: {e}"))
    }

    fn new(code: AccountErrorCode, message: String) -> Self {
        Self { code, message, retry_after_secs: None }
    }

    /// Prefix the raw text with where it happened; the code stays.
    pub(super) fn context(self, context: &str) -> Self {
        Self { message: format!("{context}: {}", self.message), ..self }
    }

    pub(super) fn no_client_creds() -> Self {
        Self::new(AccountErrorCode::Other, "No saved OAuth client credentials.".into())
    }

    pub(super) fn no_account_token() -> Self {
        Self::new(AccountErrorCode::Auth, "No stored token for this account.".into())
    }

    pub(super) fn secrets_unread() -> Self {
        Self::new(
            AccountErrorCode::Other,
            "Reading the saved Google credentials did not finish.".into(),
        )
    }

    /// A rejected token refresh: the token endpoint's status decides the code.
    pub(super) fn token_rejected(e: reqwest::Error, retry_after_secs: Option<u64>) -> Self {
        Self {
            code: code_for_token_rejection(&e),
            message: format!("Token refresh rejected: {e}"),
            retry_after_secs,
        }
    }

    /// The error string of a write command, so the UI shows a sentence per code
    /// instead of matching the English text.
    pub(super) fn into_write_error(self) -> String {
        format!("{}: {}", self.code.write_code(), self.message)
    }
}

/// A Google API reply status. 401 is only seen after `send_authed_coded`
/// already retried with a fresh token, so the sign-in itself is bad. A 403 is
/// decided by its reason in [`check_reply`]; without one it stays `Other`.
fn code_for_status(status: reqwest::StatusCode) -> AccountErrorCode {
    match status {
        reqwest::StatusCode::UNAUTHORIZED => AccountErrorCode::Auth,
        reqwest::StatusCode::TOO_MANY_REQUESTS => AccountErrorCode::RateLimit,
        _ => AccountErrorCode::Other,
    }
}

pub(super) fn code_for_reqwest(e: &reqwest::Error) -> AccountErrorCode {
    if let Some(status) = e.status() {
        return code_for_status(status);
    }
    if e.is_connect() || e.is_timeout() || e.is_request() {
        return AccountErrorCode::Network;
    }
    AccountErrorCode::Other
}

/// The token endpoint answers a revoked or expired refresh token with a 4xx
/// (`invalid_grant` is a 400), so any client error there means "reconnect",
/// except a 429: that one only asks to wait.
pub(super) fn code_for_token_rejection(e: &reqwest::Error) -> AccountErrorCode {
    match e.status() {
        Some(reqwest::StatusCode::TOO_MANY_REQUESTS) => AccountErrorCode::RateLimit,
        Some(status) if status.is_client_error() => AccountErrorCode::Auth,
        _ => code_for_reqwest(e),
    }
}

/// Pass a successful reply through; turn any other status into a coded error.
/// Google sends 403 for a missing permission and for rate limits / quota /
/// a disabled API alike, so a 403 is decided by `error.errors[].reason` (only
/// signing in again fixes the first). The reason and Google's short
/// `error.message` are kept in the detail, never the whole body.
pub(super) async fn check_reply(
    resp: reqwest::Response,
    context: &str,
) -> Result<reqwest::Response, FetchError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    // Read before the body consumes the reply.
    let retry_after_secs = retry_after_secs(resp.headers());
    let body = match resp.text().await {
        Ok(body) => body,
        // The status alone still decides the code; the read failure is the detail.
        Err(e) => {
            return Err(FetchError {
                code: code_for_reply(status, None),
                message: format!("{context}: HTTP {status}, reply unreadable: {e}"),
                retry_after_secs,
            })
        }
    };
    let google = google_error(&body);
    let reason = google.as_ref().and_then(|g| g.errors.iter().find_map(|e| e.reason.clone()));
    let mut message = format!("{context}: HTTP {status}");
    if let Some(r) = &reason {
        message.push_str(&format!(", reason {r}"));
    }
    if let Some(m) = google.and_then(|g| g.message).filter(|m| !m.is_empty()) {
        message.push_str(&format!(": {m}"));
    }
    Err(FetchError { code: code_for_reply(status, reason.as_deref()), message, retry_after_secs })
}

fn code_for_reply(status: reqwest::StatusCode, reason: Option<&str>) -> AccountErrorCode {
    if status == reqwest::StatusCode::FORBIDDEN {
        code_for_forbidden(reason)
    } else {
        code_for_status(status)
    }
}

/// Longest wait taken from `Retry-After`: a larger value is a server mistake,
/// and the banner would count down for hours.
const MAX_RETRY_AFTER_SECS: u64 = 3600;

/// `Retry-After` as whole seconds, capped at [`MAX_RETRY_AFTER_SECS`]. Zero, an
/// HTTP date or anything else unreadable gives None (the UI then waits its
/// default), so a bad header never makes the UI retry at once.
pub(super) fn retry_after_secs(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim();
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Only digits, so a parse failure is an overflow: a huge wait, capped below.
    let secs = value.parse::<u64>().unwrap_or(u64::MAX);
    (secs > 0).then(|| secs.min(MAX_RETRY_AFTER_SECS))
}

#[derive(Deserialize)]
struct GoogleErrorBody {
    error: GoogleError,
}

#[derive(Deserialize)]
struct GoogleError {
    #[serde(default)]
    errors: Vec<GoogleErrorItem>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct GoogleErrorItem {
    reason: Option<String>,
}

/// Google's `error` object; None when the body is not Google's JSON (a 403
/// then stays `Other`, any other status is decided by the status alone).
fn google_error(body: &str) -> Option<GoogleError> {
    serde_json::from_str::<GoogleErrorBody>(body).ok().map(|b| b.error)
}

/// Permission reasons mean signing in again can help; rate limits ask to wait;
/// quota, a disabled API and unknown reasons are neither.
pub(super) fn code_for_forbidden(reason: Option<&str>) -> AccountErrorCode {
    match reason {
        Some("insufficientPermissions" | "forbidden" | "accessDenied") => AccountErrorCode::Scope,
        Some("rateLimitExceeded" | "userRateLimitExceeded") => AccountErrorCode::RateLimit,
        _ => AccountErrorCode::Other,
    }
}
