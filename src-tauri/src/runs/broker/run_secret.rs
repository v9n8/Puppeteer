//! The per-run broker secret (F-03). Every process of the user can write to
//! the broker's socket / pipe and name any run id and project, so a request
//! must also carry the secret of the run it names. `wire_broker` mints it
//! (`proxy::creds::mint`, 256 bits), puts it in the run's env as `ENV` and
//! keeps only its SHA-256 digest in the run's `BrokerRunCtx`; the broker
//! compares digests in constant time. Missing and wrong secrets get the same
//! deny text, so the reply does not tell them apart.

use std::fmt;

use serde::Deserialize;

use super::proxy::creds;
use super::{audit, ApproverResolver, BrokerRequest, BrokerResponse};
use crate::runs::BrokerRuns;

/// The run env var holding the secret. No `KEY` / `SECRET` / `TOKEN` in the
/// name: Codex's default shell env filter may drop such names, and the shims
/// would then never see it. The `PUPPETEER_` prefix keeps it out of every
/// tool child's env (`exec::env`).
pub const ENV: &str = "PUPPETEER_BROKER_AUTH";

/// The one deny text for a missing, empty or wrong secret.
pub const BAD_RUN_SECRET: &str = "bad run secret";

/// The secret as received in a request. `BrokerRequest` derives `Debug`, so
/// this prints redacted; no `Serialize`, it is never echoed back.
#[derive(Deserialize)]
#[serde(transparent)]
pub struct RunSecret(String);

impl RunSecret {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RunSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RunSecret(<redacted>)")
    }
}

/// Mint the secret of the run `cmd` starts, put it in `cmd`'s env and return
/// its digest (the only thing the app keeps).
pub fn wire(cmd: &mut tokio::process::Command) -> [u8; 32] {
    let minted = creds::mint();
    cmd.env(ENV, &minted.credential);
    minted.digest
}

/// Whether `presented` is the secret of live run `run_id`. Fail-closed: no
/// secret, an empty one, an unknown run or a run without a digest → `false`.
pub fn matches(runs: &BrokerRuns, run_id: &str, presented: Option<&str>) -> bool {
    let Some(presented) = presented.filter(|p| !p.is_empty()) else {
        return false;
    };
    // Copy the digest out; the lock is not held while hashing.
    let Some(digest) = runs.lock().ok().and_then(|map| map.get(run_id)?.run_secret_digest) else {
        return false;
    };
    creds::ct_eq(&digest, &creds::digest(presented))
}

/// Whether `req` may speak for the run it names, checked before anything is
/// done for that run: `project_id` and `run_id` are claims any same-user
/// process can make by writing to the socket, the secret is not. In order: a
/// live run, its own secret, the project it was started in. A deny is audited;
/// past the live-run check, under the run it claims, so the log shows which
/// run was targeted.
pub(super) fn admit(req: &BrokerRequest, resolver: &dyn ApproverResolver) -> Result<(), BrokerResponse> {
    let deny = |run_id: &str, reason: &str| {
        audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(reason));
        Err(BrokerResponse::deny(reason))
    };
    let Some((run_id, project)) = req.run_id.as_deref().and_then(|r| Some((r, resolver.run_project(r)?))) else {
        return deny("?", "no live run for this request");
    };
    if !resolver.run_secret_matches(run_id, req.run_secret.as_ref().map(RunSecret::expose)) {
        return deny(run_id, BAD_RUN_SECRET);
    }
    if project != req.project_id {
        return deny(run_id, "run does not belong to this project");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard};

    fn unique_run() -> String {
        // Unique: a guard's drop kills that run id's exec children.
        format!("rsu-{}", uuid::Uuid::new_v4().simple())
    }

    fn env_of(cmd: &tokio::process::Command) -> Option<String> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == ENV)
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn wire_puts_a_fresh_256_bit_secret_in_the_env_and_returns_its_digest() {
        let mut a = tokio::process::Command::new("x");
        let mut b = tokio::process::Command::new("x");
        let (da, db) = (wire(&mut a), wire(&mut b));
        let (va, vb) = (env_of(&a).expect("set"), env_of(&b).expect("set"));
        assert_eq!(va.len(), 43);
        assert!(va.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert_eq!(da, creds::digest(&va));
        assert_ne!(va, vb);
        assert_ne!(da, db);
    }

    #[test]
    fn only_the_runs_own_secret_matches_while_the_run_is_live() {
        let runs = new_broker_runs();
        let (a, b) = (creds::mint(), creds::mint());
        let (ra, rb, rn) = (unique_run(), unique_run(), unique_run());
        let ctx = |d: [u8; 32]| BrokerRunCtx { run_secret_digest: Some(d), ..Default::default() };
        let guard_a = BrokerRunGuard::register(runs.clone(), ra.clone(), ctx(a.digest));
        let _guard_b = BrokerRunGuard::register(runs.clone(), rb.clone(), ctx(b.digest));
        let _no_digest = BrokerRunGuard::register(runs.clone(), rn.clone(), BrokerRunCtx::default());
        assert!(matches(&runs, &ra, Some(&a.credential)));
        assert!(matches(&runs, &rb, Some(&b.credential)));
        assert!(!matches(&runs, &ra, Some(&b.credential)), "another run's secret");
        assert!(!matches(&runs, &ra, Some("wrong")));
        assert!(!matches(&runs, &ra, Some("")));
        assert!(!matches(&runs, &ra, None));
        assert!(!matches(&runs, "no-such-run", Some(&a.credential)));
        assert!(!matches(&runs, &rn, Some("")) && !matches(&runs, &rn, Some(&a.credential)), "no digest");
        // The digest leaves with the registration.
        drop(guard_a);
        assert!(!matches(&runs, &ra, Some(&a.credential)));
        assert!(matches(&runs, &rb, Some(&b.credential)));
    }

    #[test]
    fn ct_eq_compares_all_32_bytes() {
        let a = creds::digest("x");
        let mut first = a;
        first[0] ^= 1;
        let mut last = a;
        last[31] ^= 0x80;
        assert!(creds::ct_eq(&a, &a));
        assert!(!creds::ct_eq(&a, &first));
        assert!(!creds::ct_eq(&a, &last));
    }

    #[test]
    fn a_parsed_request_never_prints_its_secret() {
        let sentinel = "SENTINEL-run-secret-0123456789";
        let req: BrokerRequest = serde_json::from_value(serde_json::json!({
            "project_id": "p1", "run_id": "r1", "tool": "gh", "argv": ["pr", "list"], "run_secret": sentinel,
        }))
        .unwrap();
        assert_eq!(req.run_secret.as_ref().map(RunSecret::expose), Some(sentinel));
        let printed = format!("{req:?}");
        assert!(!printed.contains(sentinel), "{printed}");
        assert!(printed.contains("RunSecret(<redacted>)"), "{printed}");
    }
}
