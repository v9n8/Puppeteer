//! Remote's Keychain entries other than the bound session's credential (that one is
//! `session_store`'s): the relay auth token and the master password. Every call runs on the blocking
//! pool: a Keychain read can wait behind a macOS prompt for as long as the user leaves it open, and
//! on an async worker it would stall every task queued there (the Remote panel polls
//! `remote_status`).

use crate::remote::session_store::failure;
use tokio::task::spawn_blocking;

/// The stored relay auth token, if any.
pub(crate) async fn auth_token() -> Option<String> {
    read("remote_auth_token_read_failed", None, crate::secrets::get_remote_auth_token).await
}

pub(crate) async fn has_auth_token() -> bool {
    read("remote_auth_token_read_failed", false, crate::secrets::has_remote_auth_token).await
}

pub(crate) async fn set_auth_token(token: String) -> Result<(), String> {
    write("remote_auth_token_store_failed", move || crate::secrets::set_remote_auth_token(&token)).await
}

pub(crate) async fn clear_auth_token() -> Result<(), String> {
    write("remote_auth_token_delete_failed", crate::secrets::delete_remote_auth_token).await
}

/// The owner's master password, if one is set.
pub(crate) async fn master_password() -> Option<String> {
    read("remote_master_password_read_failed", None, crate::secrets::get_remote_master_password).await
}

pub(crate) async fn has_master_password() -> bool {
    read("remote_master_password_read_failed", false, crate::secrets::has_remote_master_password).await
}

/// Store (or, with an empty string, clear) the master password.
pub(crate) async fn set_master_password(password: String) -> Result<(), String> {
    write("remote_master_password_store_failed", move || crate::secrets::set_remote_master_password(&password)).await
}

/// `call`'s result, or `fallback` when its task failed (a read error already counts as none inside
/// `secrets`, as before).
async fn read<T: Send + 'static>(event: &'static str, fallback: T, call: fn() -> T) -> T {
    spawn_blocking(call).await.unwrap_or_else(|e| {
        tracing::warn!(event = event, error = %e);
        fallback
    })
}

/// Run the Keychain write `call`; its error text goes back to the caller (the UI shows it) and to the
/// log, never the value written.
async fn write(event: &'static str, call: impl FnOnce() -> anyhow::Result<()> + Send + 'static) -> Result<(), String> {
    let Some(error) = failure(spawn_blocking(call).await) else { return Ok(()) };
    tracing::warn!(event = event, error = %error);
    Err(error)
}

#[cfg(test)]
mod tests {
    use crate::remote::lock_scan;

    /// The Remote and push files whose async fns used to call the Keychain directly. The wrappers
    /// themselves (`keychain.rs`, `session_store.rs`) hand each call to `spawn_blocking`.
    const SCANNED: &[(&str, &str)] = &[
        ("commands.rs", include_str!("commands.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("relay_check.rs", include_str!("relay_check.rs")),
        ("push/mod.rs", include_str!("push/mod.rs")),
        ("login_identity.rs", include_str!("login_identity.rs")),
        ("agent.rs", include_str!("agent.rs")),
    ];

    #[test]
    fn no_keychain_call_runs_on_an_async_worker() {
        for (name, src) in SCANNED {
            let bad = lock_scan::secrets_calls_in_async_fns(src);
            assert!(bad.is_empty(), "{name}: Keychain call on an async worker:\n{}", bad.join("\n"));
        }
    }

    #[test]
    fn the_async_fn_scan_sees_direct_calls_only() {
        let flagged = |src: &str| !lock_scan::secrets_calls_in_async_fns(src).is_empty();
        assert!(flagged("async fn f() { let t = crate::secrets::get(); }"));
        assert!(flagged("pub async fn f(x: Option<String>) -> Result<(), String> {\n    x.or_else(crate::secrets::get);\n}"));
        assert!(!flagged("async fn f() { spawn_blocking(crate::secrets::get).await; }"));
        assert!(!flagged("fn f() { crate::secrets::get(); }"));
        assert!(!flagged("async fn f() { g().await; }\nfn h() { crate::secrets::get(); }"));
        assert!(!flagged("async fn f() { // crate::secrets::get()\n}"));
    }

    /// The `bound` scans see the wrappers of this module too, not only `secrets::`.
    #[test]
    fn the_bound_scans_see_these_wrappers() {
        let src = "fn f() { let b = deps.bound.lock().await; keychain::auth_token().await; }";
        assert_eq!(lock_scan::keychain_calls_under(src, "bound.lock().await").len(), 1);
    }

    /// `is_running` (the Remote panel, the keep-awake tick) waits on the agent lock, so a Keychain
    /// prompt under it would hang them. `start_locked` runs under that lock: the scan cannot see into
    /// it from its callers, so its body is checked on its own.
    #[test]
    fn no_keychain_call_while_the_agent_lock_is_held() {
        const LOCK: &str = "agent.lock().await";
        // A Windows checkout has CRLF endings; the anchors below are written with `\n`.
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let src = src.as_str();
        assert!(lock_scan::held_regions(src, LOCK).len() >= 4, "the scan lost the agent guards in mod.rs");
        let bad = lock_scan::keychain_calls_under(src, LOCK);
        assert!(bad.is_empty(), "Keychain call while the agent lock is held:\n{}", bad.join("\n---\n"));
        let start = src.find("async fn start_locked").expect("start_locked is gone");
        let body = &src[start..start + src[start..].find("async fn stop_locked").expect("stop_locked is gone")];
        for needle in lock_scan::KEYCHAIN_CALLS {
            assert!(!body.contains(needle), "start_locked (agent lock held) calls {needle}");
        }

        // And the token is read before the lock only when a start will happen: never while the
        // agent already runs (a Web Push toggle must not prompt).
        let reads: Vec<&str> = src.lines().filter(|l| l.contains("keychain::auth_token()")).collect();
        assert_eq!(reads.len(), 2, "token reads in mod.rs: {reads:?}");
        for line in reads {
            assert!(line.contains("!self.is_running().await &&"), "token read with the agent running: {line}");
        }

        // The scan sees a wrapper call put back under the lock in `enable`.
        let anchor = "let mut slot = self.agent.lock().await;\n        // Checked under";
        let planted = src.replacen(anchor, &anchor.replace(";\n", "; keychain::auth_token().await;\n"), 1);
        assert_ne!(planted, src, "the planted line's anchor is gone from mod.rs");
        assert_eq!(lock_scan::keychain_calls_under(&planted, LOCK).len(), 1);
    }
}
