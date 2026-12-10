//! The per-run proxy credential: 32 random bytes, base64url. The app keeps
//! only its SHA-256 digest, in the run's `BrokerRunCtx`, so it stops working
//! the moment the run is deregistered (`BrokerRunGuard` drop).

use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::runs::{BrokerRunCtx, BrokerRuns};

/// A fresh credential (goes into the run's env) and its digest (kept).
pub struct Minted {
    pub credential: String,
    pub digest: [u8; 32],
}

pub fn mint() -> Minted {
    let mut raw = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let credential = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let digest = digest(&credential);
    Minted { credential, digest }
}

pub fn digest(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

/// Equal in time that does not depend on where the bytes differ.
pub(crate) fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The live run `presented` belongs to. Every live run is compared, so the
/// time taken does not tell which (if any) matched.
pub fn find_run(runs: &BrokerRuns, presented: &str) -> Option<(String, BrokerRunCtx)> {
    if presented.is_empty() {
        return None;
    }
    let want = digest(presented);
    let map = runs.lock().ok()?;
    let mut found = None;
    for (run_id, ctx) in map.iter() {
        if let Some(d) = &ctx.proxy_digest {
            if ct_eq(d, &want) && found.is_none() {
                found = Some((run_id.clone(), ctx.clone()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::{new_broker_runs, BrokerRunGuard};

    fn ctx(digest: [u8; 32]) -> BrokerRunCtx {
        BrokerRunCtx { project_id: Some("p1".into()), proxy_digest: Some(digest), ..Default::default() }
    }

    #[test]
    fn minted_credentials_are_256_bit_and_unique() {
        let a = mint();
        let b = mint();
        assert_eq!(a.credential.len(), 43);
        assert_ne!(a.credential, b.credential);
        assert_eq!(a.digest, digest(&a.credential));
        assert!(!a.credential.contains(['+', '/', '=']));
    }

    #[test]
    fn a_credential_finds_only_its_live_run() {
        let runs = new_broker_runs();
        let a = mint();
        let b = mint();
        // Unique ids: a guard's drop kills that run id's exec children.
        let (ra, rb) = (format!("cr-{}", uuid::Uuid::new_v4().simple()), format!("cr-{}", uuid::Uuid::new_v4().simple()));
        let guard_a = BrokerRunGuard::register(runs.clone(), ra.clone(), ctx(a.digest));
        let _guard_b = BrokerRunGuard::register(runs.clone(), rb.clone(), ctx(b.digest));
        assert_eq!(find_run(&runs, &a.credential).map(|(id, _)| id), Some(ra));
        assert_eq!(find_run(&runs, &b.credential).map(|(id, _)| id), Some(rb));
        assert!(find_run(&runs, "wrong").is_none());
        assert!(find_run(&runs, "").is_none());
        // The run ends: its credential is gone with it.
        drop(guard_a);
        assert!(find_run(&runs, &a.credential).is_none());
        assert!(find_run(&runs, &b.credential).is_some());
    }

    #[test]
    fn a_run_without_a_digest_is_never_matched() {
        let runs = new_broker_runs();
        let _g = BrokerRunGuard::register(runs.clone(), format!("cr-{}", uuid::Uuid::new_v4().simple()), BrokerRunCtx::default());
        assert!(find_run(&runs, "anything").is_none());
    }
}
