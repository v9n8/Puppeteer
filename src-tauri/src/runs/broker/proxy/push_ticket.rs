//! Push tickets: an approved Git LFS upload batch opens one for its run +
//! repo, so the ref push that follows does not ask a second time. A ticket
//! covers only the refs its prompts showed — a push that updates any other
//! ref (or deletes one) still asks, and the first receive-pack on the route
//! consumes the ticket whatever it decides.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::pktline::RefUpdate;
use super::route::GitRoute;

const TICKET_TTL: Duration = Duration::from_secs(600);

struct Ticket {
    until: Instant,
    /// Full ref names (`refs/heads/x`) shown in an approved upload prompt.
    refs: BTreeSet<String>,
}

/// Open push approvals, keyed by run + host + repo.
#[derive(Default)]
pub(super) struct Tickets(Mutex<HashMap<(String, String, String), Ticket>>);

impl Tickets {
    fn key(run_id: &str, r: &GitRoute) -> (String, String, String) {
        (run_id.to_string(), r.host.clone(), r.repo_key())
    }

    /// An approved upload batch: open the ticket (or add to it) with the ref
    /// its prompt showed. Each approval is fresh consent, so the TTL restarts.
    pub fn open(&self, run_id: &str, r: &GitRoute, ref_name: Option<&str>) {
        if let Ok(mut m) = self.0.lock() {
            let now = Instant::now();
            m.retain(|_, t| t.until > now);
            let t = m.entry(Self::key(run_id, r)).or_insert_with(|| Ticket { until: now, refs: BTreeSet::new() });
            t.until = now + TICKET_TTL;
            t.refs.extend(ref_name.map(str::to_string));
        }
    }

    fn live<T>(&self, run_id: &str, r: &GitRoute, f: impl FnOnce(&Ticket) -> T) -> Option<T> {
        let m = self.0.lock().ok()?;
        m.get(&Self::key(run_id, r)).filter(|t| t.until > Instant::now()).map(f)
    }

    /// Whether an upload batch rides on the open ticket: its ref was already
    /// approved, or it names no ref (objects only — the receive-pack that
    /// follows is still checked ref by ref).
    pub fn covers_batch(&self, run_id: &str, r: &GitRoute, ref_name: Option<&str>) -> bool {
        self.live(run_id, r, |t| ref_name.is_none_or(|n| t.refs.contains(n))).unwrap_or(false)
    }

    /// Whether a ticket is open for the route (an LFS lock write rides on it).
    pub fn holds(&self, run_id: &str, r: &GitRoute) -> bool {
        self.live(run_id, r, |_| ()).is_some()
    }

    /// The push's receive-pack POST always closes the ticket; the refs it
    /// covered come back when it was still open.
    pub fn take(&self, run_id: &str, r: &GitRoute) -> Option<BTreeSet<String>> {
        let t = self.0.lock().ok()?.remove(&Self::key(run_id, r))?;
        (t.until > Instant::now()).then_some(t.refs)
    }

    #[cfg(test)]
    fn expire(&self, run_id: &str, r: &GitRoute) {
        if let Some(t) = self.0.lock().unwrap().get_mut(&Self::key(run_id, r)) {
            t.until = Instant::now() - Duration::from_secs(1);
        }
    }
}

/// Whether a push may go through on a ticket without asking: it updates at
/// least one ref, every ref it updates was approved (exact full name), and it
/// deletes none. Creating a ref or a force update of an approved ref passes —
/// the upload prompt already showed that ref.
pub(super) fn covers_push(refs: &BTreeSet<String>, updates: &[RefUpdate]) -> bool {
    !updates.is_empty() && updates.iter().all(|u| refs.contains(&u.name) && !u.is_delete())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::broker::proxy::route::{GitRoute, Kind};

    const Z: &str = "0000000000000000000000000000000000000000";
    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn route(repo: &str) -> GitRoute {
        let rest = format!("/{repo}/git-receive-pack");
        GitRoute { url_user: None, host: "gitlab.example".into(), repo: repo.into(), kind: Kind::ReceivePack, rest }
    }

    fn up(old: &str, new: &str, name: &str) -> RefUpdate {
        RefUpdate { old: old.into(), new: new.into(), name: name.into() }
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_push_rides_only_on_the_refs_it_was_shown() {
        let refs = set(&["refs/heads/feature"]);
        assert!(covers_push(&refs, &[up(A, B, "refs/heads/feature")]));
        // Force update and ref creation of the approved ref pass.
        assert!(covers_push(&refs, &[up(B, A, "refs/heads/feature")]));
        assert!(covers_push(&refs, &[up(Z, A, "refs/heads/feature")]));
        assert!(!covers_push(&refs, &[up(A, B, "refs/heads/main")]));
        assert!(!covers_push(&refs, &[up(A, B, "refs/heads/feature"), up(A, B, "refs/heads/main")]));
        // No short-name expansion.
        assert!(!covers_push(&set(&["main"]), &[up(A, B, "refs/heads/main")]));
        // A delete always asks; so does a push whose refs were not read.
        assert!(!covers_push(&refs, &[up(A, Z, "refs/heads/feature")]));
        assert!(!covers_push(&refs, &[]));
        assert!(!covers_push(&BTreeSet::new(), &[up(A, B, "refs/heads/feature")]));
    }

    #[test]
    fn a_ticket_collects_refs_and_is_consumed_once() {
        let (t, r) = (Tickets::default(), route("g/r.git"));
        assert!(!t.holds("r1", &r));
        assert!(!t.covers_batch("r1", &r, None));
        t.open("r1", &r, Some("refs/heads/feature"));
        assert!(t.holds("r1", &r));
        assert!(t.covers_batch("r1", &r, Some("refs/heads/feature")));
        assert!(t.covers_batch("r1", &r, None));
        assert!(!t.covers_batch("r1", &r, Some("refs/heads/other")));
        // Another run or repo does not share it.
        assert!(!t.holds("r2", &r));
        assert!(!t.holds("r1", &route("g/other.git")));
        t.open("r1", &r, Some("refs/heads/other"));
        t.open("r1", &r, None);
        assert_eq!(t.take("r1", &r), Some(set(&["refs/heads/feature", "refs/heads/other"])));
        assert_eq!(t.take("r1", &r), None);
        assert!(!t.holds("r1", &r));
    }

    #[test]
    fn an_expired_ticket_covers_nothing_and_is_still_removed() {
        let (t, r) = (Tickets::default(), route("g/r.git"));
        t.open("r1", &r, Some("refs/heads/main"));
        t.expire("r1", &r);
        assert!(!t.holds("r1", &r));
        assert!(!t.covers_batch("r1", &r, Some("refs/heads/main")));
        assert_eq!(t.take("r1", &r), None);
        assert!(t.0.lock().unwrap().is_empty());
    }
}
