//! When a scan runs: once after startup, every 30 minutes, and soon after any
//! [`request`] (write commands through the list / account emitters, a catalog
//! scan through `lists_sync`, a backup import). Requests within [`WINDOW`] of the
//! first one share a single scan.

use std::future::Future;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::MissedTickBehavior;

use crate::db::Db;

const WINDOW: Duration = Duration::from_secs(2);
const PERIOD: Duration = Duration::from_secs(30 * 60);

/// Managed state: where [`request`] sends its reason.
pub(crate) struct HealthState {
    requests: UnboundedSender<String>,
}

/// App setup: start the scan loop, ask for the startup scan, start the timer.
pub fn start(app: AppHandle, db: Db) {
    let (requests, rx) = unbounded_channel();
    app.manage(HealthState { requests });
    let scan_app = app.clone();
    tauri::async_runtime::spawn(debounce(rx, WINDOW, move |reasons| {
        let app = scan_app.clone();
        let db = db.clone();
        async move {
            tracing::debug!(event = "config_health_scan_requested", reasons = ?reasons);
            super::scan_and_emit(&app, &db, false).await;
        }
    }));
    request(&app, "startup");
    tauri::async_runtime::spawn(async move {
        let mut timer = tokio::time::interval(PERIOD);
        timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // The first tick is immediate; the startup request already covers it.
        timer.tick().await;
        loop {
            timer.tick().await;
            request(&app, "periodic");
        }
    });
}

pub(crate) fn request(app: &AppHandle, reason: &str) {
    let Some(state) = app.try_state::<HealthState>() else {
        // Before setup (or in a test without it): the startup scan comes later anyway.
        tracing::debug!(event = "config_health_request_ignored", reason);
        return;
    };
    if let Err(error) = state.requests.send(reason.to_string()) {
        tracing::warn!(event = "config_health_request_dropped", reason, %error);
    }
}

/// The first request opens a `window`; every request that arrives before it
/// closes joins it; then `run` gets their reasons (sorted, unique) once.
pub(crate) async fn debounce<F, Fut>(mut rx: UnboundedReceiver<String>, window: Duration, run: F)
where
    F: Fn(Vec<String>) -> Fut,
    Fut: Future<Output = ()>,
{
    while let Some(first) = rx.recv().await {
        let mut reasons = vec![first];
        tokio::time::sleep(window).await;
        while let Ok(reason) = rx.try_recv() {
            reasons.push(reason);
        }
        reasons.sort();
        reasons.dedup();
        run(reasons).await;
    }
}
