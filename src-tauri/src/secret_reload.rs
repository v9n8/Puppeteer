//! Filling the secret cache, and reading the OS store again after a failed read.

use super::SecretStore;
use anyhow::Result;
use std::time::{Duration, Instant};

/// How long the empty stand-in for an unreadable store answers before the next
/// access reads the OS store again. Not every access: on macOS a read can ask
/// for access, and a user who clicked Deny would be asked again at once.
pub(super) const RETRY_AFTER: Duration = Duration::from_secs(60);

/// Fill `cache` from `read` unless it holds a store that was read, or a
/// stand-in younger than `RETRY_AFTER`. A failed read leaves an empty stand-in,
/// which `persist` never writes back. `now` is passed in so tests set the time.
pub(super) fn load(cache: &mut Option<SecretStore>, read: impl FnOnce() -> Result<SecretStore>, now: Instant) {
    let retrying = match cache {
        None => false,
        Some(s) if s.unreadable.is_none() => return,
        Some(s) if s.unreadable_at.is_some_and(|at| now.saturating_duration_since(at) < RETRY_AFTER) => return,
        Some(_) => true,
    };
    match read() {
        Ok(store) => {
            if retrying {
                tracing::info!(event = "secret_store_readable_again");
            }
            *cache = Some(store);
        }
        Err(e) => {
            if !retrying {
                tracing::warn!(
                    event = "secret_store_unreadable",
                    kind = failure_kind(&e),
                    retry_after_secs = RETRY_AFTER.as_secs()
                );
            }
            *cache = Some(SecretStore { unreadable: Some(e.to_string()), unreadable_at: Some(now), ..Default::default() });
        }
    }
}

/// A fixed name for why a read failed. Never the error text: a JSON error can
/// quote the store's content, which holds tokens.
fn failure_kind(e: &anyhow::Error) -> &'static str {
    if e.is::<serde_json::Error>() {
        "store_not_json"
    } else {
        "os_store_unreadable"
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{mem, Items};
    use super::super::{persist, read_store, write_raw};
    use super::*;
    use std::cell::Cell;

    /// Puts a store holding one GitHub PAT into `items`.
    fn store_with_pat(items: &Items) {
        let mut store = SecretStore::default();
        store.github.insert("a1".into(), "ghp_real".into());
        let json = serde_json::to_string(&store).unwrap();
        write_raw(&mem(items, usize::MAX, None), &json, None, None).unwrap();
    }

    fn read_ok(items: &Items) -> Result<SecretStore> {
        read_store(&mem(items, usize::MAX, None))
    }

    /// Like a Keychain read the user denied: every item fails.
    fn read_denied(items: &Items) -> Result<SecretStore> {
        read_store(&mem(items, usize::MAX, Some("*".into())))
    }

    fn never_read() -> Result<SecretStore> {
        panic!("read the OS store again")
    }

    fn pat(cache: &Option<SecretStore>) -> Option<&str> {
        cache.as_ref()?.github.get("a1").map(String::as_str)
    }

    fn is_stand_in(cache: &Option<SecretStore>) -> bool {
        cache.as_ref().is_some_and(|s| s.unreadable.is_some())
    }

    #[test]
    fn an_unreadable_store_is_read_again_after_the_wait() {
        let items = Items::default();
        store_with_pat(&items);
        let t0 = Instant::now();
        let mut cache = None;
        load(&mut cache, || read_denied(&items), t0);
        assert!(is_stand_in(&cache));
        assert_eq!(pat(&cache), None);

        load(&mut cache, || read_ok(&items), t0 + RETRY_AFTER);
        assert!(!is_stand_in(&cache));
        assert_eq!(pat(&cache), Some("ghp_real"));
    }

    #[test]
    fn an_unreadable_store_is_not_read_again_before_the_wait() {
        let items = Items::default();
        let t0 = Instant::now();
        let mut cache = None;
        load(&mut cache, || read_denied(&items), t0);
        load(&mut cache, never_read, t0 + RETRY_AFTER - Duration::from_secs(1));
        assert!(is_stand_in(&cache));
    }

    #[test]
    fn a_failed_retry_starts_a_new_wait_and_is_never_written() {
        let items = Items::default();
        store_with_pat(&items);
        let t0 = Instant::now();
        let t1 = t0 + RETRY_AFTER;
        let mut cache = None;
        load(&mut cache, || read_denied(&items), t0);
        let reads = Cell::new(0);
        load(&mut cache, || { reads.set(reads.get() + 1); read_denied(&items) }, t1);
        assert_eq!(reads.get(), 1, "retried once the wait was over");
        load(&mut cache, never_read, t1 + RETRY_AFTER - Duration::from_secs(1));
        assert!(is_stand_in(&cache));

        // The stand-in still refuses to overwrite the real item.
        assert!(persist(cache.as_mut().unwrap()).is_err());
        assert_eq!(pat(&Some(read_ok(&items).unwrap())), Some("ghp_real"));
    }

    #[test]
    fn a_failure_is_named_by_kind_not_by_its_text() {
        let items = Items::default();
        assert_eq!(failure_kind(&read_denied(&items).err().expect("denied")), "os_store_unreadable");
        mem(&items, usize::MAX, None)(super::super::STORE_KEY).unwrap().set_password("{\"github\":7}").unwrap();
        assert_eq!(failure_kind(&read_ok(&items).err().expect("bad JSON")), "store_not_json");
    }

    #[test]
    fn a_readable_store_is_never_read_again() {
        let items = Items::default();
        store_with_pat(&items);
        let t0 = Instant::now();
        let mut cache = None;
        load(&mut cache, || read_ok(&items), t0);
        load(&mut cache, never_read, t0 + RETRY_AFTER * 10);
        assert_eq!(pat(&cache), Some("ghp_real"));
    }
}
