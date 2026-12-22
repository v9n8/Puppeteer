//! Background rounds every `pr_inbox.poll_minutes` while the PR Inbox switch is
//! on. Any round counts as a poll (a window's too), and the wait runs from the
//! last attempt, so a failing round waits a full period instead of looping.

use super::{fetch, my_prs, refresh, AppEvents, PrInboxState, Trigger, POLL_MINUTES_KEY};
use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use std::future::Future;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Let startup settle (network, keychain) before the first round.
pub(crate) const FIRST_TICK: Duration = Duration::from_secs(10);
/// Sleep while polling is off; a setting or switch change wakes the poller earlier.
pub(super) const IDLE_TICK: Duration = Duration::from_secs(3600);
const DEFAULT_MINUTES: u64 = 5;

/// The period a stored value asks for: `0` = off (None), `2` / `5` / `15` / `30`
/// minutes; missing or anything else = 5 (same rule as `parsePollMinutes`,
/// src/lib/prInboxPoll.ts).
pub(super) fn poll_period(raw: Option<&str>) -> Option<Duration> {
    let minutes = match raw.map(str::trim) {
        Some("0") => return None,
        Some(v @ ("2" | "5" | "15" | "30")) => v.parse().unwrap_or(DEFAULT_MINUTES),
        _ => DEFAULT_MINUTES,
    };
    Some(Duration::from_secs(minutes * 60))
}

#[derive(Debug, PartialEq)]
pub(crate) enum Wait {
    Now,
    Sleep(Duration),
}

/// What the poller does next: `enabled` = the PR Inbox switch, `period` from
/// [`poll_period`], `since_last_round` = time since the last round ended (None
/// before the first one).
pub(crate) fn next_wait(enabled: bool, period: Option<Duration>, since_last_round: Option<Duration>) -> Wait {
    let Some(period) = period.filter(|_| enabled) else { return Wait::Sleep(IDLE_TICK) };
    match since_last_round.and_then(|since| period.checked_sub(since)) {
        Some(left) if !left.is_zero() => Wait::Sleep(left),
        _ => Wait::Now,
    }
}

pub(crate) async fn stored_period(db: &Db) -> Option<Duration> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(POLL_MINUTES_KEY)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    poll_period(raw.as_deref())
}

/// One turn of the loop: the round when it is due, else a sleep that a wake
/// (period or switch change) cuts short.
async fn turn<F, Fut>(state: &PrInboxState, enabled: bool, period: Option<Duration>, round: F)
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    match next_wait(enabled, period, state.since_last_round()) {
        Wait::Now => round().await,
        Wait::Sleep(wait) => {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = state.wake.notified() => {}
            }
        }
    }
}

/// Start the poller (app setup, after `PrInboxState` is managed).
pub fn start(app: AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        let Some(state) = app.try_state::<PrInboxState>() else { return };
        let state = state.inner();
        let events = AppEvents { app: app.clone() };
        loop {
            let enabled = crate::features::is_on(&db, PR_INBOX_FEATURE).await;
            let period = stored_period(&db).await;
            let (events, db) = (&events, &db);
            turn(state, enabled, period, move || async move {
                let inbox = move || fetch::fetch_inbox(db, &state.etags);
                let round = refresh(state, events, db, Trigger::Poller, inbox, move || my_prs::fetch_my_prs(db));
                if let Err(error) = round.await {
                    tracing::warn!(event = "pr_inbox_poll_failed", %error);
                }
                super::auto_done::after_round(&events.app, db, &state.auto_done).await;
            })
            .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn poll_period_reads_the_allowed_values_and_defaults_to_five() {
        assert_eq!(poll_period(Some("0")), None);
        assert_eq!(poll_period(Some(" 0 ")), None);
        for (raw, minutes) in [("2", 2), ("5", 5), ("15", 15), ("30", 30)] {
            assert_eq!(poll_period(Some(raw)), Some(MIN * minutes), "{raw}");
        }
        for raw in [None, Some(""), Some("7"), Some("abc"), Some("-1")] {
            assert_eq!(poll_period(raw), Some(MIN * 5), "{raw:?}");
        }
    }

    #[test]
    fn next_wait_idles_while_off_or_disabled() {
        assert_eq!(next_wait(false, Some(MIN * 5), None), Wait::Sleep(IDLE_TICK));
        assert_eq!(next_wait(true, None, None), Wait::Sleep(IDLE_TICK));
    }

    #[test]
    fn next_wait_polls_at_once_before_the_first_round() {
        assert_eq!(next_wait(true, Some(MIN * 5), None), Wait::Now);
    }

    #[test]
    fn next_wait_counts_from_the_last_round() {
        assert_eq!(next_wait(true, Some(MIN * 5), Some(MIN)), Wait::Sleep(MIN * 4));
        // A round that just failed (or a window's) waits a full period.
        assert_eq!(next_wait(true, Some(MIN * 5), Some(Duration::ZERO)), Wait::Sleep(MIN * 5));
        assert_eq!(next_wait(true, Some(MIN * 5), Some(MIN * 5)), Wait::Now);
        assert_eq!(next_wait(true, Some(MIN * 2), Some(MIN * 9)), Wait::Now);
    }

    /// A turn that sleeps runs no round, and ends when `wake` fires.
    async fn sleeping_turn_ends_on_wake(state: &PrInboxState, enabled: bool, period: Option<Duration>) {
        let counter = std::sync::atomic::AtomicUsize::new(0);
        let rounds = &counter;
        let waker = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            state.wake.notify_one();
        };
        let turned = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                turn(state, enabled, period, move || async move {
                    rounds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }),
                waker,
            )
        })
        .await;
        assert!(turned.is_ok(), "the wake did not end the sleep");
        assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_wake_ends_the_idle_sleep_while_off() {
        sleeping_turn_ends_on_wake(&PrInboxState::default(), true, None).await;
        sleeping_turn_ends_on_wake(&PrInboxState::default(), false, Some(MIN * 5)).await;
    }

    #[tokio::test]
    async fn a_wake_ends_the_wait_for_the_next_round() {
        let state = PrInboxState::default();
        state.record(Ok(()));
        sleeping_turn_ends_on_wake(&state, true, Some(MIN * 30)).await;
    }

    #[tokio::test]
    async fn without_a_wake_the_turn_keeps_sleeping() {
        let state = PrInboxState::default();
        let turned = tokio::time::timeout(Duration::from_millis(100), turn(&state, true, None, || async {})).await;
        assert!(turned.is_err());
    }

    #[tokio::test]
    async fn a_due_turn_runs_the_round() {
        let state = PrInboxState::default();
        let flag = std::sync::atomic::AtomicBool::new(false);
        let ran = &flag;
        turn(&state, true, Some(MIN * 5), move || async move { ran.store(true, std::sync::atomic::Ordering::SeqCst) }).await;
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn first_tick_is_ten_seconds() {
        assert_eq!(FIRST_TICK, Duration::from_secs(10));
    }
}
