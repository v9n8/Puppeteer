//! Shared steps of deleting an engine account: refuse while a live process
//! still runs on it, and retry the folder moves a Windows file lock can deny
//! for a moment (a CLI that just exited, a login just cancelled). No `#[cfg]`:
//! the retry runs the same on every OS, so its tests run here too.

use std::time::Duration;

use crate::runs::account_switch::Engine;
use crate::runs::RunRegistry;

/// Tries of a folder move or removal, and the wait between two of them.
pub(crate) const FS_TRIES: u32 = 3;
pub(crate) const FS_GAP: Duration = Duration::from_millis(200);

/// Whether any live process was spawned on account `id`.
pub(crate) fn uses_account<'a>(spawned: impl IntoIterator<Item = Option<&'a str>>, id: &str) -> bool {
    spawned.into_iter().any(|account| account == Some(id))
}

/// Whether a live run of `engine` uses account `id`, or a start / resume that
/// resolved it is still launching (claimed, not registered yet).
pub(crate) async fn is_running(registry: &RunRegistry, engine: Engine, id: &str) -> bool {
    let runs = registry.lock().await;
    uses_account(runs.values().map(|handles| engine.spawned_with(handles)), id)
        || crate::runs::claim::account_claimed_in(&runs, engine, id)
}

/// `Err(refusal)` while a live run of `engine` uses account `id`. The refusal
/// is the caller's coded error, kept a literal in its own engine's file.
pub(crate) async fn ensure_not_running(
    registry: &RunRegistry,
    engine: Engine,
    id: &str,
    refusal: &str,
) -> Result<(), String> {
    if is_running(registry, engine, id).await {
        return Err(refusal.to_string());
    }
    Ok(())
}

/// `op` up to `tries` times, `gap` apart; the last error when every try fails.
/// Any error is retried: telling a lock from a lasting failure is OS-specific,
/// and a lasting one only costs the few waits.
pub(crate) async fn retry_io<T>(
    tries: u32,
    gap: Duration,
    mut op: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut left = tries.max(1);
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(e) if left <= 1 => return Err(e),
            Err(_) => {
                left -= 1;
                tokio::time::sleep(gap).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn uses_account_matches_only_that_id() {
        assert!(uses_account([None, Some("a"), Some("b")], "a"));
        assert!(!uses_account([None, Some("b")], "a"));
        assert!(!uses_account([None, None], "a"), "runs on the global login hold no account");
        assert!(!uses_account(std::iter::empty(), "a"));
    }

    #[tokio::test]
    async fn is_running_counts_a_launch_on_the_account() {
        let registry = crate::runs::new_registry();
        let plain = crate::runs::claim::take(&registry, "launch-plain").await.unwrap();
        assert!(!is_running(&registry, Engine::Claude, "a").await, "a claim with no account yet");
        let launch = crate::runs::claim::take(&registry, "launch-a").await.unwrap();
        launch.set_accounts(Some("a"), None);
        assert!(is_running(&registry, Engine::Claude, "a").await);
        assert!(!is_running(&registry, Engine::Claude, "b").await);
        assert!(!is_running(&registry, Engine::Codex, "a").await);
        let refused = ensure_not_running(&registry, Engine::Claude, "a", "in_use").await;
        assert_eq!(refused.unwrap_err(), "in_use");
        drop(launch);
        assert!(!is_running(&registry, Engine::Claude, "a").await, "released with the claim");
        drop(plain);
    }

    #[tokio::test]
    async fn retry_io_gives_up_after_the_tries_with_the_last_error() {
        // Access denied, then a sharing violation (Windows error 32) as the last one.
        let mut calls = 0;
        let err = retry_io(FS_TRIES, Duration::ZERO, || -> std::io::Result<()> {
            calls += 1;
            Err(if calls < FS_TRIES { Error::from(ErrorKind::PermissionDenied) } else { Error::from_raw_os_error(32) })
        })
        .await
        .unwrap_err();
        assert_eq!(calls, FS_TRIES);
        assert_eq!(err.raw_os_error(), Some(32));
    }

    #[tokio::test]
    async fn retry_io_stops_at_the_first_success() {
        let mut calls = 0;
        let value = retry_io(FS_TRIES, Duration::ZERO, || {
            calls += 1;
            if calls < 2 { Err(Error::from(ErrorKind::PermissionDenied)) } else { Ok(calls) }
        })
        .await
        .unwrap();
        assert_eq!((value, calls), (2, 2));
    }
}
