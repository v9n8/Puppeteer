//! Code → Host login identity bindings (in memory only, like the rest of the
//! relay).
//!
//! A code that a Host listened on with a valid identity proof is bound to that
//! key. While bound, only a connection proving the same key may listen on it
//! (the stale-socket takeover); another key, or no key, gets `code_taken`.
//! The binding outlives the listen: its TTL counts from the moment the code
//! stopped being listened on, so a code held for months never expires under
//! its owner, and a co-tenant cannot grab it during a short disconnect.
//!
//! Pure: every method takes `now`, so expiry is tested with injected instants.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::identity::HostKey;
use crate::room::ConnId;

/// Default time a released binding is kept (30 days).
pub const DEFAULT_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
/// Default cap on bindings (16 × the default `RELAY_MAX_ROOMS`).
pub const DEFAULT_MAX: usize = 4096;
/// Codes one identity may keep bound; beyond it its oldest unheld one goes.
pub const PER_IDENTITY_MAX: usize = 16;

/// A listen refused because the code is bound to another identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeTaken;

struct Binding {
    key: HostKey,
    /// The connection listening on the code under this key, if any.
    holder: Option<ConnId>,
    /// Last listen or release; the TTL runs from here while unheld.
    last_seen: Instant,
}

/// The binding table. See the module doc.
pub struct BindingTable {
    map: HashMap<u64, Binding>,
    ttl: Duration,
    max: usize,
}

impl Default for BindingTable {
    fn default() -> Self {
        Self::new(DEFAULT_TTL, DEFAULT_MAX)
    }
}

impl BindingTable {
    pub fn new(ttl: Duration, max: usize) -> Self {
        BindingTable { map: HashMap::new(), ttl, max }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn expired(&self, b: &Binding, now: Instant) -> bool {
        b.holder.is_none() && now.saturating_duration_since(b.last_seen) >= self.ttl
    }

    /// May a listener proving `identity` (or none) listen on `code`? An expired
    /// binding is dropped on the way.
    pub fn admit(&mut self, code: u64, identity: Option<HostKey>, now: Instant) -> Result<(), CodeTaken> {
        let Some(b) = self.map.get(&code) else {
            return Ok(());
        };
        if self.expired(b, now) {
            self.map.remove(&code);
            return Ok(());
        }
        if identity == Some(b.key) {
            Ok(())
        } else {
            Err(CodeTaken)
        }
    }

    /// Record that `conn` now listens on `code` as `key` (after [`admit`]).
    /// Returns `false` when no binding could be made (table full, or all of the
    /// identity's bindings are held); the listen itself still stands, unbound.
    ///
    /// [`admit`]: BindingTable::admit
    pub fn hold(&mut self, code: u64, key: HostKey, conn: ConnId, now: Instant) -> bool {
        if let Some(b) = self.map.get_mut(&code) {
            b.key = key;
            b.holder = Some(conn);
            b.last_seen = now;
            return true;
        }
        if self.map.len() >= self.max {
            let ttl = self.ttl;
            self.map
                .retain(|_, b| !(b.holder.is_none() && now.saturating_duration_since(b.last_seen) >= ttl));
            // Refuse rather than evict: eviction would let fresh identities
            // flush an offline owner's binding.
            if self.map.len() >= self.max {
                return false;
            }
        }
        let own: Vec<(u64, Option<ConnId>, Instant)> = self
            .map
            .iter()
            .filter(|(_, b)| b.key == key)
            .map(|(c, b)| (*c, b.holder, b.last_seen))
            .collect();
        if own.len() >= PER_IDENTITY_MAX {
            let oldest_unheld = own.iter().filter(|(_, h, _)| h.is_none()).min_by_key(|(_, _, t)| *t);
            match oldest_unheld {
                Some((c, _, _)) => {
                    self.map.remove(c);
                }
                None => return false,
            }
        }
        self.map.insert(code, Binding { key, holder: Some(conn), last_seen: now });
        true
    }

    /// `conn` stopped listening on `code`: start the TTL.
    pub fn release(&mut self, code: u64, conn: ConnId, now: Instant) {
        if let Some(b) = self.map.get_mut(&code) {
            if b.holder == Some(conn) {
                b.holder = None;
                b.last_seen = now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KA: HostKey = [1u8; 32];
    const KB: HostKey = [2u8; 32];
    const TTL: Duration = Duration::from_secs(100);

    fn table() -> BindingTable {
        BindingTable::new(TTL, 8)
    }

    #[test]
    fn unbound_codes_admit_anyone() {
        let mut t = table();
        let now = Instant::now();
        assert_eq!(t.admit(1, None, now), Ok(()));
        assert_eq!(t.admit(1, Some(KA), now), Ok(()));
    }

    #[test]
    fn a_held_binding_admits_only_its_own_key() {
        let mut t = table();
        let now = Instant::now();
        assert!(t.hold(1, KA, 10, now));
        assert_eq!(t.admit(1, Some(KA), now), Ok(()), "stale-socket takeover by the same identity");
        assert_eq!(t.admit(1, Some(KB), now), Err(CodeTaken));
        assert_eq!(t.admit(1, None, now), Err(CodeTaken));
        // Held bindings never expire, however long ago the listen was.
        let later = now + TTL * 10;
        assert_eq!(t.admit(1, Some(KB), later), Err(CodeTaken));
    }

    #[test]
    fn a_released_binding_expires_exactly_at_the_ttl() {
        let mut t = table();
        let t0 = Instant::now();
        t.hold(1, KA, 10, t0);
        let released = t0 + Duration::from_secs(50);
        t.release(1, 10, released);
        assert_eq!(t.admit(1, Some(KB), released + TTL - Duration::from_secs(1)), Err(CodeTaken));
        assert_eq!(t.admit(1, None, released + TTL - Duration::from_secs(1)), Err(CodeTaken));
        assert_eq!(t.admit(1, Some(KB), released + TTL), Ok(()), "TTL counts from the release");
        assert!(t.is_empty(), "the expired entry is dropped");
    }

    #[test]
    fn release_by_another_connection_does_not_start_the_ttl() {
        let mut t = table();
        let t0 = Instant::now();
        t.hold(1, KA, 10, t0);
        t.release(1, 99, t0);
        assert_eq!(t.admit(1, Some(KB), t0 + TTL * 2), Err(CodeTaken), "still held by conn 10");
    }

    #[test]
    fn a_full_table_refuses_new_bindings_but_keeps_old_ones() {
        let mut t = BindingTable::new(TTL, 2);
        let now = Instant::now();
        assert!(t.hold(1, KA, 10, now));
        assert!(t.hold(2, KB, 11, now));
        assert!(!t.hold(3, [3u8; 32], 12, now), "full: refused, not evicted");
        assert_eq!(t.admit(1, None, now), Err(CodeTaken));
        assert_eq!(t.admit(3, None, now), Ok(()), "the refused code stays unbound");
        // Expired entries are purged to make room.
        t.release(1, 10, now);
        assert!(t.hold(3, [3u8; 32], 12, now + TTL));
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn an_identity_over_its_quota_evicts_its_own_oldest_unheld_binding() {
        let mut t = BindingTable::new(TTL, 100);
        let t0 = Instant::now();
        for code in 0..PER_IDENTITY_MAX as u64 {
            assert!(t.hold(code, KA, 10, t0 + Duration::from_secs(code)));
        }
        // All held: a 17th is not bound.
        assert!(!t.hold(100, KA, 10, t0));
        t.release(3, 10, t0 + Duration::from_secs(20));
        t.release(5, 10, t0 + Duration::from_secs(21));
        assert!(t.hold(100, KA, 10, t0 + Duration::from_secs(30)));
        assert_eq!(t.admit(3, None, t0), Ok(()), "oldest unheld (code 3) evicted");
        assert_eq!(t.admit(5, None, t0 + Duration::from_secs(30)), Err(CodeTaken));
        // Another identity is not affected by KA's quota.
        assert!(t.hold(200, KB, 11, t0));
    }

    #[test]
    fn re_hold_by_the_same_key_moves_the_holder() {
        let mut t = table();
        let t0 = Instant::now();
        t.hold(1, KA, 10, t0);
        t.release(1, 10, t0);
        assert!(t.hold(1, KA, 11, t0 + Duration::from_secs(5)));
        t.release(1, 10, t0 + Duration::from_secs(6));
        assert_eq!(t.admit(1, None, t0 + TTL * 3), Err(CodeTaken), "held by conn 11");
    }
}
