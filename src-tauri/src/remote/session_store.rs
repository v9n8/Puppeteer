//! The bound session's stored credential (Keychain) and the swap of a freshly minted session into
//! `bound`. Keychain calls run on the blocking pool and never while `bound` is held: a Keychain
//! prompt waits as long as the user leaves it open, and the Remote panel (`remote_status`) waits on
//! `bound`.

use crate::remote::protocol::StreamPayload;
use crate::remote::session::BoundSession;
use crate::secrets::RemoteSession;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task::{spawn_blocking, JoinError};

/// The stored credential, if any (a failed read counts as none, as before).
pub(crate) async fn load() -> Option<RemoteSession> {
    spawn_blocking(crate::secrets::get_remote_session).await.unwrap_or_else(|e| {
        tracing::warn!(event = "remote_session_load_failed", error = %e);
        None
    })
}

/// Store `cred`; `false` when it did not get stored. A failure is logged: the next reconnect then
/// needs an OTP.
pub(crate) async fn persist(cred: RemoteSession) -> bool {
    let done = spawn_blocking(move || crate::secrets::set_remote_session(&cred)).await;
    let Some(error) = failure(done) else { return true };
    tracing::warn!(event = "remote_session_persist_failed", error = %error);
    false
}

/// Store `cred`, built from the session in `bound`, unless that session changed while the Keychain
/// was written (a sign-out rotation, an ended session): the stale credential is then dropped again,
/// so the next connect cannot rehydrate it. `true` when `cred` stays stored.
///
/// A writer that changes `bound` and then writes the Keychain, after the re-check, writes after this
/// write completed, so its value wins. One that changes it before the re-check may lose its value to
/// `forget()`: the controller then signs in again (OTP / password), never resumes a stale session.
pub(crate) async fn persist_if_still_bound(bound: &Mutex<Option<BoundSession>>, cred: RemoteSession) -> bool {
    let (code, secret) = (cred.rendezvous_code.clone(), cred.session_secret.clone());
    if !persist(cred).await {
        return false;
    }
    if is_same_session(bound.lock().await.as_ref(), &code, &secret) {
        return true;
    }
    forget().await;
    false
}

/// Whether `bound` is still the session a credential with this room code and secret was built from.
fn is_same_session(bound: Option<&BoundSession>, rendezvous_code: &str, session_secret: &str) -> bool {
    bound.is_some_and(|b| b.rendezvous_code == rendezvous_code && b.session_secret == session_secret)
}

/// Move the stored credential's idle deadline to `deadline`, so a reconnect within the idle window
/// skips the OTP. Written through [`persist_if_still_bound`]: a sign-out rotation or an ended
/// session between the read and the write must not get the old credential back.
pub(crate) async fn refresh_idle(bound: Arc<Mutex<Option<BoundSession>>>, run_id: String, deadline: u64) {
    let Some(cred) = load().await.and_then(|c| idle_refreshed(c, &run_id, deadline)) else { return };
    persist_if_still_bound(&bound, cred).await;
}

/// `cred` with its idle deadline moved to `deadline`; `None` when it belongs to another run (the
/// credential is per SESSION, keyed by the link's run).
fn idle_refreshed(mut cred: RemoteSession, run_id: &str, deadline: u64) -> Option<RemoteSession> {
    (cred.run_id == run_id).then(|| {
        cred.idle_expires_at = deadline;
        cred
    })
}

/// Drop the stored credential; `false` when it may still be stored. A failure is logged: the old
/// token may still open the gate.
pub(crate) async fn forget() -> bool {
    let done = spawn_blocking(crate::secrets::delete_remote_session).await;
    let Some(error) = failure(done) else { return true };
    tracing::warn!(event = "remote_session_forget_failed", error = %error);
    false
}

/// The credential that lets `b`'s controller reconnect without an OTP until `idle_expires_at`.
pub(crate) fn credential_of(b: &BoundSession, idle_expires_at: u64) -> RemoteSession {
    RemoteSession {
        run_id: b.run_id.clone(),
        rendezvous_code: b.rendezvous_code.clone(),
        session_secret: b.session_secret.clone(),
        host_pub: crate::remote::pairing_hex(&b.keypair.public),
        host_secret: crate::remote::pairing_hex(&b.keypair.secret),
        idle_expires_at,
        link_secret: b.link_secret.clone(),
    }
}

/// The error of a Keychain write run on the blocking pool: the write's own, or its task's panic.
/// Only the error text, never the credential.
pub(crate) fn failure(done: Result<anyhow::Result<()>, JoinError>) -> Option<String> {
    match done {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e.to_string()),
        Err(e) => Some(e.to_string()),
    }
}

/// Bind `fresh` unless a session with a `link_secret` got bound while the caller waited (the desktop
/// made a link meanwhile): that one wins. Returns the grant to hand out and whether `fresh` went in.
pub(crate) fn bind_unless_grantable(bound: &mut Option<BoundSession>, fresh: BoundSession) -> (StreamPayload, bool) {
    if let Some(b) = bound.as_ref().filter(|b| !b.link_secret.is_empty()) {
        return (grant_of(b), false);
    }
    let grant = grant_of(&fresh);
    *bound = Some(fresh);
    (grant, true)
}

/// Bind `b`, rebuilt from the stored credential, unless a link the desktop made while the Keychain
/// was read is bound (that one wins), or a session was ended since the caller read `seen` before
/// loading the credential: the end deleted it, and binding it would bring the ended session back.
/// Checked under the lock that binds, so the ender's re-check of `bound` sees a session bound
/// before it counted. `true` when `b` went in.
pub(crate) async fn bind_rehydrated(bound: &Mutex<Option<BoundSession>>, b: BoundSession, revoke_epoch: &AtomicU64, seen: u64) -> bool {
    let mut bound = bound.lock().await;
    if bound.is_some() || revoke_epoch.load(Ordering::SeqCst) != seen {
        return false;
    }
    *bound = Some(b);
    true
}

pub(crate) fn grant_of(b: &BoundSession) -> StreamPayload {
    StreamPayload::LoginGranted {
        host_fingerprint: b.host_fingerprint.clone(),
        rendezvous_code: b.rendezvous_code.clone(),
        run_id: b.run_id.clone(),
        link_secret: b.link_secret.clone(),
        token: b.session_secret.clone(),
        login_identity: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{bind_unless_grantable, credential_of, failure, idle_refreshed, is_same_session};
    use crate::remote::lock_scan;
    use crate::remote::protocol::StreamPayload;
    use crate::remote::session::generate;

    /// `(run_id, link_secret)` of a `LoginGranted` grant.
    fn granted(grant: &StreamPayload) -> (String, String) {
        match grant {
            StreamPayload::LoginGranted { run_id, link_secret, .. } => (run_id.clone(), link_secret.clone()),
            _ => panic!("not a LoginGranted grant"),
        }
    }

    #[test]
    fn a_link_bound_meanwhile_wins_over_the_fresh_session() {
        let desktop = generate("r_desktop").unwrap();
        let desktop_link = desktop.link_secret.clone();
        let mut bound = Some(desktop);

        let (grant, bound_fresh) = bind_unless_grantable(&mut bound, generate("r_login").unwrap());

        assert!(!bound_fresh);
        assert_eq!(granted(&grant), ("r_desktop".to_string(), desktop_link.clone()));
        let kept = bound.as_ref().unwrap();
        assert_eq!((kept.run_id.as_str(), kept.link_secret.as_str()), ("r_desktop", desktop_link.as_str()));
    }

    #[test]
    fn fresh_goes_in_when_nothing_grantable_is_bound() {
        let mut bound = None;
        let fresh = generate("r_login").unwrap();
        let fresh_link = fresh.link_secret.clone();
        let (grant, bound_fresh) = bind_unless_grantable(&mut bound, fresh);
        assert!(bound_fresh);
        assert_eq!(granted(&grant), ("r_login".to_string(), fresh_link));
        assert_eq!(bound.as_ref().unwrap().run_id, "r_login");

        // A rehydrated session without a link (stored before links were) is replaced.
        let mut linkless = generate("r_old").unwrap();
        linkless.link_secret = String::new();
        let mut bound = Some(linkless);
        let (_, bound_fresh) = bind_unless_grantable(&mut bound, generate("r_login").unwrap());
        assert!(bound_fresh);
        assert_eq!(bound.as_ref().unwrap().run_id, "r_login");
    }

    #[test]
    fn a_rotated_or_ended_session_is_not_the_one_the_credential_was_built_from() {
        let mut b = generate("r_1").unwrap();
        let cred = credential_of(&b, 42);
        let (code, secret) = (cred.rendezvous_code.clone(), cred.session_secret.clone());
        assert!(is_same_session(Some(&b), &code, &secret));
        let back = crate::remote::session::rehydrate(&cred).unwrap();
        assert_eq!((back.host_fingerprint, back.link_secret), (b.host_fingerprint.clone(), b.link_secret.clone()));

        assert!(!is_same_session(None, &code, &secret), "ended session");
        let other = generate("r_1").unwrap();
        assert!(!is_same_session(Some(&other), &code, &secret), "new link");
        b.rotate_session_secret();
        assert!(!is_same_session(Some(&b), &code, &secret), "sign-out rotation");
    }

    #[test]
    fn an_idle_refresh_keeps_only_its_run_and_is_dropped_once_the_session_changed() {
        let mut b = generate("r_1").unwrap();
        assert!(idle_refreshed(credential_of(&b, 42), "r_other", 99).is_none());
        let fresh = idle_refreshed(credential_of(&b, 42), "r_1", 99).unwrap();
        assert_eq!((fresh.idle_expires_at, fresh.session_secret.as_str()), (99, b.session_secret.as_str()));

        // The re-check `refresh_idle` writes through: a credential read before a sign-out rotation
        // or an ended session no longer matches `bound`, so it is forgotten, not kept.
        let (code, secret) = (fresh.rendezvous_code.clone(), fresh.session_secret.clone());
        assert!(is_same_session(Some(&b), &code, &secret));
        b.rotate_session_secret();
        assert!(!is_same_session(Some(&b), &code, &secret), "sign-out rotation");
        assert!(!is_same_session(None, &code, &secret), "ended session");

        // And it does write through that re-check, not a bare `persist`.
        let src = include_str!("session_store.rs");
        let body = &src[src.find("async fn refresh_idle").unwrap()..src.find("fn idle_refreshed").unwrap()];
        assert!(body.contains("persist_if_still_bound(") && !body.contains(" persist("), "{body}");
    }

    #[test]
    fn no_keychain_call_while_bound_is_held_here() {
        let bad = lock_scan::keychain_calls_under(include_str!("session_store.rs"), "bound.lock().await");
        assert!(bad.is_empty(), "Keychain call while `bound` is held:\n{}", bad.join("\n---\n"));
    }

    #[test]
    fn a_failed_keychain_write_reports_its_error() {
        assert_eq!(failure(Ok(Ok(()))), None);
        assert_eq!(failure(Ok(Err(anyhow::anyhow!("keychain denied")))).as_deref(), Some("keychain denied"));
    }
}
