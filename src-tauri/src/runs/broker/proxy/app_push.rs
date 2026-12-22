//! App-push credentials (TU-05): the ship dialog pushes the user's branch
//! through this proxy, so the account's PAT never leaves the app — not on
//! git's command line, not in its env. The dialog mints a 256-bit credential
//! bound to one project, one account and the one ref it showed
//! (`refs/heads/<branch>`), hands it to `git push` like a run's proxy
//! credential, and drops it when the push returns ([`AppPushGuard`]) or at its
//! TTL, whichever comes first.
//!
//! Kept apart from `BrokerRuns` on purpose: no run is alive, nothing may ask
//! a run's approver, and `/mcp` / `/google` never accept it (`api()` only
//! looks at live runs). The proxy decides an app push without a prompt: the
//! user clicked the push button, and only the dialog's ref may change
//! (`git::serve`).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::creds::{ct_eq, digest, mint};
use super::route::{Kind, Service};

/// One registered push from the dialog. Metadata only: the PAT is looked up
/// app-side when the proxy forwards.
#[derive(Clone, Debug)]
pub struct AppPushCtx {
    /// The session the dialog was opened from (audit lines only).
    pub session_run_id: String,
    pub project_id: String,
    /// The account the dialog showed; the proxy uses this one and no other.
    pub account_id: String,
    /// Full ref names the push may update (`refs/heads/<branch>`).
    pub refs: BTreeSet<String>,
    until: Instant,
    digest: [u8; 32],
}

/// Live app-push credentials, keyed by a registration id.
#[derive(Clone, Default)]
pub struct AppPushes(Arc<Mutex<HashMap<String, AppPushCtx>>>);

/// Removes its credential on drop: the push returned (or failed, or panicked).
pub struct AppPushGuard {
    map: AppPushes,
    id: String,
}

impl Drop for AppPushGuard {
    fn drop(&mut self) {
        if let Ok(mut m) = self.map.0.lock() {
            m.remove(&self.id);
        }
    }
}

/// What [`AppPushes::register`] binds a credential to.
pub struct AppPushGrant {
    pub session_run_id: String,
    pub project_id: String,
    pub account_id: String,
    pub refs: BTreeSet<String>,
    pub ttl: Duration,
}

impl AppPushes {
    /// A fresh credential for `grant` (it goes into the push's env as the
    /// proxy token) and the guard that revokes it.
    pub fn register(&self, grant: AppPushGrant) -> (AppPushGuard, String) {
        let minted = mint();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let ctx = AppPushCtx {
            session_run_id: grant.session_run_id,
            project_id: grant.project_id,
            account_id: grant.account_id,
            refs: grant.refs,
            until: Instant::now() + grant.ttl,
            digest: minted.digest,
        };
        if let Ok(mut m) = self.0.lock() {
            let now = Instant::now();
            m.retain(|_, c| c.until > now);
            m.insert(id.clone(), ctx);
        }
        (AppPushGuard { map: self.clone(), id }, minted.credential)
    }

    /// The live push `presented` belongs to. Every entry is compared, so the
    /// time taken does not tell which (if any) matched.
    pub fn find(&self, presented: &str) -> Option<AppPushCtx> {
        if presented.is_empty() {
            return None;
        }
        let want = digest(presented);
        let now = Instant::now();
        let map = self.0.lock().ok()?;
        let mut found = None;
        for ctx in map.values() {
            if ct_eq(&ctx.digest, &want) && ctx.until > now && found.is_none() {
                found = Some(ctx.clone());
            }
        }
        found
    }

    #[cfg(test)]
    pub(super) fn expire_all(&self) {
        for c in self.0.lock().unwrap().values_mut() {
            c.until = Instant::now() - Duration::from_secs(1);
        }
    }
}

/// The routes a `git push` (with Git LFS) needs: the push advertisement, the
/// push itself, the LFS upload batch / lock check and the transfers its batch
/// answer listed. A fetch, an LFS lock write or anything else is refused.
pub(super) fn allows(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::InfoRefs(Service::ReceivePack) | Kind::ReceivePack | Kind::LfsBatch | Kind::LfsLocksVerify | Kind::Transfer
    )
}

/// The id an app push stands under in audit lines and the transfer list.
pub(super) fn caller_id(ctx: &AppPushCtx) -> String {
    format!("app-push:{}", ctx.session_run_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(refs: &[&str], ttl: Duration) -> AppPushGrant {
        AppPushGrant {
            session_run_id: "r1".into(),
            project_id: "p1".into(),
            account_id: "a1".into(),
            refs: refs.iter().map(|s| s.to_string()).collect(),
            ttl,
        }
    }

    #[test]
    fn a_credential_lives_until_its_guard_drops() {
        let pushes = AppPushes::default();
        let (guard, cred) = pushes.register(grant(&["refs/heads/b"], Duration::from_secs(60)));
        assert_eq!(cred.len(), 43);
        let found = pushes.find(&cred).expect("live");
        assert_eq!((found.project_id.as_str(), found.account_id.as_str()), ("p1", "a1"));
        assert!(found.refs.contains("refs/heads/b"));
        assert!(pushes.find("wrong").is_none());
        assert!(pushes.find("").is_none());
        drop(guard);
        assert!(pushes.find(&cred).is_none());
    }

    #[test]
    fn a_credential_dies_at_its_ttl() {
        let pushes = AppPushes::default();
        let (_guard, cred) = pushes.register(grant(&["refs/heads/b"], Duration::from_secs(60)));
        pushes.expire_all();
        assert!(pushes.find(&cred).is_none());
    }

    #[test]
    fn only_push_routes_are_allowed() {
        assert!(allows(Kind::InfoRefs(Service::ReceivePack)));
        assert!(allows(Kind::ReceivePack));
        assert!(allows(Kind::LfsBatch));
        assert!(allows(Kind::LfsLocksVerify));
        assert!(allows(Kind::Transfer));
        assert!(!allows(Kind::InfoRefs(Service::UploadPack)));
        assert!(!allows(Kind::UploadPack));
        assert!(!allows(Kind::LfsLocksList));
        assert!(!allows(Kind::LfsLockWrite));
    }
}
