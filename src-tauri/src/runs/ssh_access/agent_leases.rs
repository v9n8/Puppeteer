//! Which run holds which identity in the shared Windows agent (AU-30, D6).
//!
//! The service agent is shared by the user's own ssh and by parallel runs, so
//! an identity is removed only when the last run that holds it ends, and never
//! when the run did not put it there. A holder is a lease id, one per
//! `SshAccessGuard` (not the run id: a resumed run gets a new guard, and an old
//! guard dropped late must not release the new one's hold). Pure; the caller
//! keeps the table behind a lock.

use std::collections::{HashMap, HashSet};

/// Result of [`Leases::join`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Joined {
    /// Another lease already holds it (or its removal is pending): it is in
    /// the agent and now held by this lease too. No `ssh-add` needed.
    AlreadyHeld,
    /// No lease holds it.
    NotHeld,
}

#[derive(Debug, Default)]
pub(crate) struct Leases {
    /// Key blob → the leases holding it. An empty set is a removal in progress.
    entries: HashMap<String, HashSet<u64>>,
}

impl Leases {
    /// Hold `blob` for `lease` when some lease already holds it.
    pub(crate) fn join(&mut self, blob: &str, lease: u64) -> Joined {
        match self.entries.get_mut(blob) {
            Some(holders) => {
                holders.insert(lease);
                Joined::AlreadyHeld
            }
            None => Joined::NotHeld,
        }
    }

    /// `lease` put `blob` in the agent.
    pub(crate) fn added(&mut self, blob: &str, lease: u64) {
        self.entries.entry(blob.to_string()).or_default().insert(lease);
    }

    /// Drop every hold of `lease`; returns the blobs no lease holds any more
    /// (still listed, as removals in progress, until [`Leases::confirm_remove`]).
    pub(crate) fn release(&mut self, lease: u64) -> Vec<String> {
        let mut freed = Vec::new();
        for (blob, holders) in &mut self.entries {
            if holders.remove(&lease) && holders.is_empty() {
                freed.push(blob.clone());
            }
        }
        freed.sort();
        freed
    }

    /// Whether `blob` may be removed from the agent now: true only when still
    /// no lease holds it, and then it leaves the table.
    pub(crate) fn confirm_remove(&mut self, blob: &str) -> bool {
        if self.entries.get(blob).is_some_and(HashSet::is_empty) {
            self.entries.remove(blob);
            true
        } else {
            false
        }
    }

    /// Blobs held by at least one lease.
    pub(crate) fn live_blobs(&self) -> HashSet<String> {
        self.entries
            .iter()
            .filter(|(_, h)| !h.is_empty())
            .map(|(b, _)| b.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ours_and_last_holder_released_is_removed() {
        let mut l = Leases::default();
        assert_eq!(l.join("k", 1), Joined::NotHeld);
        l.added("k", 1);
        assert_eq!(l.release(1), vec!["k".to_string()]);
        assert!(l.confirm_remove("k"));
        assert!(!l.confirm_remove("k"), "gone after the first confirm");
        assert!(l.live_blobs().is_empty());
    }

    #[test]
    fn not_ours_is_never_removed() {
        // A key the user loaded is never added to the table.
        let mut l = Leases::default();
        assert_eq!(l.join("user-key", 1), Joined::NotHeld);
        assert!(l.release(1).is_empty());
        assert!(!l.confirm_remove("user-key"));
    }

    #[test]
    fn second_holder_alive_keeps_the_key() {
        let mut l = Leases::default();
        l.added("k", 1);
        assert_eq!(l.join("k", 2), Joined::AlreadyHeld);
        assert!(l.release(1).is_empty());
        assert!(!l.confirm_remove("k"));
        assert_eq!(l.live_blobs(), HashSet::from(["k".to_string()]));
        assert_eq!(l.release(2), vec!["k".to_string()]);
        assert!(l.confirm_remove("k"));
    }

    #[test]
    fn a_join_during_a_pending_removal_cancels_it() {
        let mut l = Leases::default();
        l.added("k", 1);
        assert_eq!(l.release(1), vec!["k".to_string()]);
        assert!(l.live_blobs().is_empty());
        assert_eq!(l.join("k", 2), Joined::AlreadyHeld);
        assert!(!l.confirm_remove("k"));
        assert_eq!(l.live_blobs(), HashSet::from(["k".to_string()]));
    }

    #[test]
    fn releasing_an_unknown_or_old_lease_frees_nothing() {
        let mut l = Leases::default();
        l.added("k", 5);
        assert!(l.release(4).is_empty());
        assert!(l.release(5 + 1).is_empty());
        assert_eq!(l.live_blobs().len(), 1);
    }
}
