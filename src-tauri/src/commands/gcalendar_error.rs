//! Account error codes of the Calendar screen (`gcalendar`): every read-path
//! failure is classified where it is raised, from the HTTP status, Google's
//! error reason or the reqwest error kind, never from the message text.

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
    /// The request never got a reply (offline, DNS, timeout).
    Network,
    Other,
}

/// A failure on the read path: its code plus the raw text for the detail.
#[derive(Debug)]
pub(super) struct FetchError {
    pub(super) code: AccountErrorCode,
    pub(super) message: String,
}

impl FetchError {
    pub(super) fn from_reqwest(context: &str, e: reqwest::Error) -> Self {
        Self { code: code_for_reqwest(&e), message: format!("{context}: {e}") }
    }

    /// Prefix the raw text with where it happened; the code stays.
    pub(super) fn context(self, context: &str) -> Self {
        Self { code: self.code, message: format!("{context}: {}", self.message) }
    }

    pub(super) fn no_client_creds() -> Self {
        Self {
            code: AccountErrorCode::Other,
            message: "No saved OAuth client credentials.".into(),
        }
    }

    pub(super) fn no_account_token() -> Self {
        Self {
            code: AccountErrorCode::Auth,
            message: "No stored token for this account.".into(),
        }
    }

    pub(super) fn secrets_unread() -> Self {
        Self {
            code: AccountErrorCode::Other,
            message: "Reading the saved Google credentials did not finish.".into(),
        }
    }
}

/// A Google API reply status. 401 is only seen after `send_authed_coded`
/// already retried with a fresh token, so the sign-in itself is bad. A 403 is
/// decided by its reason in [`check_reply`]; without one it stays `Other`.
fn code_for_status(status: reqwest::StatusCode) -> AccountErrorCode {
    match status {
        reqwest::StatusCode::UNAUTHORIZED => AccountErrorCode::Auth,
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
/// (`invalid_grant` is a 400), so any client error there means "reconnect".
pub(super) fn code_for_token_rejection(e: &reqwest::Error) -> AccountErrorCode {
    match e.status() {
        Some(status) if status.is_client_error() => AccountErrorCode::Auth,
        _ => code_for_reqwest(e),
    }
}

/// Pass a successful reply through; turn any other status into a coded error.
/// Google sends 403 for a missing permission and for rate limits / quota /
/// a disabled API alike, so a 403 body is read for `error.errors[].reason`
/// (only Reconnect fixes the first) and the reason is kept in the message.
pub(super) async fn check_reply(
    resp: reqwest::Response,
    context: &str,
) -> Result<reqwest::Response, FetchError> {
    let status = resp.status();
    if status != reqwest::StatusCode::FORBIDDEN {
        return resp.error_for_status().map_err(|e| FetchError::from_reqwest(context, e));
    }
    let body = resp.text().await.map_err(|e| FetchError::from_reqwest(context, e))?;
    let reason = forbidden_reason(&body);
    let message = match &reason {
        Some(r) => format!("{context}: HTTP {status}, reason {r}"),
        None => format!("{context}: HTTP {status}"),
    };
    Err(FetchError { code: code_for_forbidden(reason.as_deref()), message })
}

#[derive(Deserialize)]
struct GoogleErrorBody {
    error: GoogleError,
}

#[derive(Deserialize)]
struct GoogleError {
    #[serde(default)]
    errors: Vec<GoogleErrorItem>,
}

#[derive(Deserialize)]
struct GoogleErrorItem {
    reason: Option<String>,
}

/// The first `error.errors[].reason` of a Google error body; None when the body
/// is not Google's JSON (the 403 then stays `Other`).
fn forbidden_reason(body: &str) -> Option<String> {
    let parsed: GoogleErrorBody = serde_json::from_str(body).ok()?;
    parsed.error.errors.into_iter().find_map(|e| e.reason)
}

/// Permission reasons mean Reconnect can help; rate limits, quota, a disabled
/// API and unknown reasons do not.
pub(super) fn code_for_forbidden(reason: Option<&str>) -> AccountErrorCode {
    match reason {
        Some("insufficientPermissions" | "forbidden" | "accessDenied") => AccountErrorCode::Scope,
        _ => AccountErrorCode::Other,
    }
}
