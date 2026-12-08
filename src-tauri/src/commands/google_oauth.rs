//! Google sign-in from another machine (AU-48).
//!
//! The consent page may be opened on a machine whose browser can't reach this
//! one's `127.0.0.1:<port>` listener. Its redirect then fails to load there,
//! and the user pastes that page's full address here instead. Google never sees
//! which browser loaded the redirect: the exchange in `google::run_oauth` still
//! sends this attempt's own PKCE verifier and `redirect_uri`, so a pasted code
//! is useless without this process, and `state` binds the paste to the attempt.
//!
//! The pasted address carries the sign-in code: it is never logged, emitted or
//! echoed back. Errors from these commands are fixed sentinels only.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Notify};

use super::google::{query_param, wait_for_callback};

/// How long one sign-in waits for the redirect or a paste. The other-machine
/// path needs copy → open → sign in → copy back, and Cancel exists, so the
/// budget can be generous; it stays finite.
pub(crate) const WAIT_BUDGET: Duration = Duration::from_secs(10 * 60);

pub(crate) const GOOGLE_OAUTH_CANCELLED: &str = "GOOGLE_OAUTH_CANCELLED";
/// No sign-in waits under that id any more (ended, cancelled, already pasted).
pub(crate) const GOOGLE_OAUTH_NO_ATTEMPT: &str = "GOOGLE_OAUTH_NO_ATTEMPT";
const GOOGLE_OAUTH_BAD_ATTEMPT: &str = "GOOGLE_OAUTH_BAD_ATTEMPT";
const MAX_ATTEMPT_ID_LEN: usize = 64;

/// Event payload: the consent page of one attempt. Not secret (it holds the
/// state and the PKCE challenge, never the verifier or a code).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoogleOauthUrl {
    pub attempt: String,
    pub url: String,
    pub browser_opened: bool,
}

/// A pasted address that belongs to this attempt.
#[derive(Debug, PartialEq)]
pub(crate) enum PastedRedirect {
    Code(String),
    Denied(String),
}

/// Why a pasted value was refused. The attempt keeps waiting.
#[derive(Debug, PartialEq)]
pub(crate) enum PasteError {
    Empty,
    NotUrl,
    WrongAddress,
    StateMismatch,
    NoCode,
}

impl PasteError {
    /// Fixed text the frontend maps to a message; never the pasted value.
    pub(crate) fn sentinel(&self) -> &'static str {
        match self {
            PasteError::Empty => "GOOGLE_PASTE_EMPTY",
            PasteError::NotUrl => "GOOGLE_PASTE_NOT_URL",
            PasteError::WrongAddress => "GOOGLE_PASTE_WRONG_ADDRESS",
            PasteError::StateMismatch => "GOOGLE_PASTE_STATE_MISMATCH",
            PasteError::NoCode => "GOOGLE_PASTE_NO_CODE",
        }
    }
}

/// Check a pasted redirect address against this attempt's listener port and
/// state. Only `http://127.0.0.1:<port>` is accepted (`localhost` too would
/// not match the registered `redirect_uri`); the path is ignored, like the
/// listener does.
pub(crate) fn check_pasted_redirect(
    pasted: &str,
    port: u16,
    state: &str,
) -> Result<PastedRedirect, PasteError> {
    let text = pasted.trim();
    if text.is_empty() {
        return Err(PasteError::Empty);
    }
    let url = reqwest::Url::parse(text).map_err(|_| PasteError::NotUrl)?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port_or_known_default() != Some(port)
    {
        return Err(PasteError::WrongAddress);
    }
    let query = url.query().unwrap_or("");
    if query_param(query, "state").as_deref() != Some(state) {
        return Err(PasteError::StateMismatch);
    }
    if let Some(err) = query_param(query, "error") {
        return Ok(PastedRedirect::Denied(err));
    }
    query_param(query, "code")
        .filter(|c| !c.is_empty())
        .map(PastedRedirect::Code)
        .ok_or(PasteError::NoCode)
}

/// One sign-in waiting for its redirect, as seen by the paste / cancel commands.
pub(crate) struct Attempt {
    port: u16,
    state: String,
    /// Taken by the first accepted paste, so a second one is refused.
    code_tx: Mutex<Option<oneshot::Sender<PastedRedirect>>>,
    pub(crate) cancel: Notify,
}

fn attempts() -> &'static Mutex<HashMap<String, Arc<Attempt>>> {
    static ATTEMPTS: OnceLock<Mutex<HashMap<String, Arc<Attempt>>>> = OnceLock::new();
    ATTEMPTS.get_or_init(Default::default)
}

fn lookup(id: &str) -> Option<Arc<Attempt>> {
    attempts().lock().ok()?.get(id).cloned()
}

/// Removes the attempt when the sign-in ends, however it ends.
pub(crate) struct AttemptGuard(String);

impl Drop for AttemptGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = attempts().lock() {
            map.remove(&self.0);
        }
    }
}

/// Register a waiting sign-in under `id` (the frontend's attempt id).
pub(crate) fn register(
    id: &str,
    port: u16,
    state: &str,
) -> Result<(AttemptGuard, Arc<Attempt>, oneshot::Receiver<PastedRedirect>), String> {
    if id.is_empty() || id.len() > MAX_ATTEMPT_ID_LEN {
        return Err(GOOGLE_OAUTH_BAD_ATTEMPT.to_string());
    }
    let (tx, rx) = oneshot::channel();
    let entry = Arc::new(Attempt {
        port,
        state: state.to_string(),
        code_tx: Mutex::new(Some(tx)),
        cancel: Notify::new(),
    });
    let mut map = attempts().lock().map_err(|_| GOOGLE_OAUTH_BAD_ATTEMPT.to_string())?;
    if map.contains_key(id) {
        return Err(GOOGLE_OAUTH_BAD_ATTEMPT.to_string());
    }
    map.insert(id.to_string(), entry.clone());
    Ok((AttemptGuard(id.to_string()), entry, rx))
}

/// Wait for whichever comes first: the loopback redirect, a pasted address,
/// a cancel, or the end of `budget`. Exactly one wins, so one code is ever
/// exchanged; the caller drops the listener right after.
pub(crate) async fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    paste_rx: oneshot::Receiver<PastedRedirect>,
    cancel: &Notify,
    budget: Duration,
) -> Result<String, String> {
    tokio::select! {
        r = wait_for_callback(listener, state) => r.and_then(|q| {
            query_param(&q, "code").ok_or_else(|| "No authorization code in redirect.".to_string())
        }),
        Ok(pasted) = paste_rx => match pasted {
            PastedRedirect::Code(code) => Ok(code),
            PastedRedirect::Denied(err) => Err(format!("Authorization denied: {err}")),
        },
        _ = cancel.notified() => Err(GOOGLE_OAUTH_CANCELLED.to_string()),
        _ = tokio::time::sleep(budget) => Err(format!(
            "Timed out waiting for Google authorization ({} min).",
            WAIT_BUDGET.as_secs() / 60
        )),
    }
}

/// Finish a waiting sign-in with the address its redirect landed on in
/// another machine's browser. A refused paste leaves the attempt waiting.
#[tauri::command]
pub async fn submit_google_oauth_redirect(attempt: String, pasted: String) -> Result<(), String> {
    let entry = lookup(&attempt).ok_or_else(|| GOOGLE_OAUTH_NO_ATTEMPT.to_string())?;
    let outcome = check_pasted_redirect(&pasted, entry.port, &entry.state)
        .map_err(|e| e.sentinel().to_string())?;
    let tx = entry
        .code_tx
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .ok_or_else(|| GOOGLE_OAUTH_NO_ATTEMPT.to_string())?;
    // Fails when the wait already ended (the loopback redirect won).
    tx.send(outcome).map_err(|_| GOOGLE_OAUTH_NO_ATTEMPT.to_string())
}

/// Stop a waiting sign-in. Unknown or finished attempts are a no-op.
#[tauri::command]
pub async fn cancel_google_oauth(attempt: String) -> Result<(), String> {
    if let Some(entry) = lookup(&attempt) {
        entry.cancel.notify_one();
    }
    Ok(())
}

#[cfg(test)]
#[path = "google_oauth_tests.rs"]
mod tests;
