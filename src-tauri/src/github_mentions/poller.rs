//! Background Mentions rounds on the PR Inbox period (`pr_inbox.poll_minutes`),
//! while the Mentions switch is on — whether or not the PR Inbox is. Any round
//! counts as a poll (a window's too), and the wait runs from the last attempt.

use super::{app_round, GithubMentionsState, MENTIONS_FEATURE};
use crate::db::Db;
use crate::pr_inbox::poller::{next_wait, stored_period, Wait, FIRST_TICK};
use std::future::Future;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// What the next turn follows: the Mentions switch and the PR Inbox period.
pub(super) async fn inputs(db: &Db) -> (bool, Option<Duration>) {
    (crate::features::is_on(db, MENTIONS_FEATURE).await, stored_period(db).await)
}

/// One turn: the round when it is due, else a sleep that a wake cuts short.
async fn turn<F, Fut>(state: &GithubMentionsState, enabled: bool, period: Option<Duration>, round: F)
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

/// Start the poller (app setup, after `GithubMentionsState` is managed).
pub fn start(app: AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        let Some(state) = app.try_state::<GithubMentionsState>() else { return };
        let state = state.inner();
        loop {
            let (enabled, period) = inputs(&db).await;
            let (app, db) = (&app, &db);
            // A failed round is logged once, by the round itself.
            turn(state, enabled, period, move || async move {
                let _ = app_round(app, db).await;
            })
            .await;
        }
    });
}
