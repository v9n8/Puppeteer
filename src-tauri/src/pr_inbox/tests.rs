use super::seen::tests::{pr, round};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

/// Records what a round sends out.
#[derive(Default)]
struct Recorder {
    updated: Mutex<Vec<String>>,
    notified: Mutex<Vec<Notice>>,
}

impl PrInboxEvents for Recorder {
    fn updated(&self, inbox: &CachedPrInbox) {
        self.updated.lock().unwrap().push(inbox.fetched_at.clone());
    }

    fn notify(&self, notice: Notice) {
        self.notified.lock().unwrap().push(notice);
    }
}

fn ok(result: PrInboxResult) -> impl Future<Output = Result<PrInboxResult, String>> {
    async move { Ok(result) }
}

#[tokio::test]
async fn with_deadline_fails_a_fetch_that_never_finishes() {
    // tokio's `test-util` (paused clock) is not enabled, so use a short real limit.
    let result: Result<(), String> = with_deadline(Duration::from_millis(20), std::future::pending()).await;
    assert_eq!(result, Err(INBOX_TIMEOUT_MESSAGE.to_string()));
}

#[tokio::test]
async fn with_deadline_passes_through_a_result_that_arrives_in_time() {
    let ok = with_deadline(INBOX_TIMEOUT, async { Ok::<_, String>(7) }).await;
    assert_eq!(ok, Ok(7));
    let err = with_deadline(INBOX_TIMEOUT, async { Err::<u8, _>("boom".to_string()) }).await;
    assert_eq!(err, Err("boom".to_string()));
}

#[tokio::test]
async fn no_cache_before_the_first_round_then_the_last_round() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    assert!(read_cache(&db, &state).await.unwrap().is_none());
    let inbox = refresh(&state, &events, &db, Trigger::User, || ok(round(vec![], &["A"], &[]))).await.unwrap();
    let cached = read_cache(&db, &state).await.unwrap().unwrap();
    assert_eq!(cached.fetched_at, inbox.fetched_at);
    assert!(cached.result.items.is_empty());
}

#[tokio::test]
async fn the_read_command_refuses_while_the_switch_is_off() {
    let (db, state) = (db().await, PrInboxState::default());
    crate::commands::settings::set_setting(&db, "feature.code_hosting.pr_inbox", "false").await.unwrap();
    assert_eq!(read_cache(&db, &state).await.unwrap_err(), format!("feature_disabled: {PR_INBOX_FEATURE}"));
}

#[tokio::test]
async fn two_refreshes_at_once_fetch_once_and_share_the_round() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    let counter = AtomicUsize::new(0);
    let calls = &counter;
    let fetch = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(round(vec![pr("o", "r", 1, &["A"])], &["A"], &[]))
    };
    let (a, b) = tokio::join!(
        refresh(&state, &events, &db, Trigger::User, fetch),
        refresh(&state, &events, &db, Trigger::Poller, fetch),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(a.unwrap().fetched_at, b.unwrap().fetched_at);
    assert_eq!(events.updated.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_failed_round_keeps_the_cache_and_both_callers_get_the_error() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    let first = refresh(&state, &events, &db, Trigger::User, || ok(round(vec![pr("o", "r", 1, &["A"])], &["A"], &[])))
        .await
        .unwrap();
    let counter = AtomicUsize::new(0);
    let calls = &counter;
    let failing = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(50)).await;
        Err::<PrInboxResult, _>(INBOX_TIMEOUT_MESSAGE.to_string())
    };
    let (a, b) = tokio::join!(
        refresh(&state, &events, &db, Trigger::User, failing),
        refresh(&state, &events, &db, Trigger::User, failing),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(a.unwrap_err(), INBOX_TIMEOUT_MESSAGE);
    assert_eq!(b.unwrap_err(), INBOX_TIMEOUT_MESSAGE);
    assert_eq!(state.cached().unwrap().fetched_at, first.fetched_at);
    assert_eq!(events.updated.lock().unwrap().len(), 1);
    // The failure still counts as the last round for the poller's timing.
    assert!(state.since_last_round().unwrap() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_later_call_runs_its_own_round() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    refresh(&state, &events, &db, Trigger::User, || ok(round(vec![], &["A"], &[]))).await.unwrap();
    refresh(&state, &events, &db, Trigger::User, || ok(round(vec![], &["A"], &[]))).await.unwrap();
    assert_eq!(events.updated.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn only_poller_rounds_notify_new_human_prs() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    // First round ever: records quietly.
    refresh(&state, &events, &db, Trigger::Poller, || ok(round(vec![pr("o", "r", 1, &["A"])], &["A"], &[])))
        .await
        .unwrap();
    // A user round finds #2: recorded, no notification.
    let two = || ok(round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"])], &["A"], &[]));
    refresh(&state, &events, &db, Trigger::User, two).await.unwrap();
    assert!(events.notified.lock().unwrap().is_empty());
    // A poller round finds #3 by a human and #4 by a bot: one notification for #3.
    let mut bot = pr("o", "r", 4, &["A"]);
    bot.author_is_bot = true;
    let items = vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"]), pr("o", "r", 3, &["A"]), bot];
    let inbox = refresh(&state, &events, &db, Trigger::Poller, || ok(round(items, &["A"], &[]))).await.unwrap();
    assert_eq!(
        *events.notified.lock().unwrap(),
        vec![Notice {
            count: 1,
            title: "Puppeteer".to_string(),
            body: "alice asked you to review: o/r#3 Title 3".to_string(),
            open_label: "Open".to_string(),
        }]
    );
    // The notification is extra: the round still cached and broadcast.
    assert_eq!(state.cached().unwrap().fetched_at, inbox.fetched_at);
    assert_eq!(events.updated.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn the_notification_follows_the_app_language() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    crate::commands::settings::set_setting(&db, "language", "vi").await.unwrap();
    refresh(&state, &events, &db, Trigger::Poller, || ok(round(vec![], &["A"], &[]))).await.unwrap();
    let new: Vec<_> = (1..=2).map(|n| pr("o", "r", n, &["A"])).collect();
    refresh(&state, &events, &db, Trigger::Poller, || ok(round(new, &["A"], &[]))).await.unwrap();
    let notified = events.notified.lock().unwrap();
    assert_eq!(notified[0].title, "2 PR mới cần bạn review");
    assert_eq!(notified[0].open_label, "Mở");
}

/// AC-032: a sink whose OS refuses every notification (Linux without a
/// notification server), going through the real `deliver`.
struct Refusing {
    updated: AtomicUsize,
    refused: Mutex<Vec<Result<(), String>>>,
}

impl PrInboxEvents for Refusing {
    fn updated(&self, _: &CachedPrInbox) {
        self.updated.fetch_add(1, Ordering::SeqCst);
    }

    fn notify(&self, notice: Notice) {
        let outcome = futures_util::FutureExt::now_or_never(deliver(notice.count, async {
            Err::<(), _>("org.freedesktop.DBus.Error.ServiceUnknown".to_string())
        }));
        self.refused.lock().unwrap().push(outcome.expect("ready at once"));
    }
}

#[tokio::test]
async fn a_refused_notification_never_fails_the_round_or_the_poller() {
    let db = db().await;
    let state = PrInboxState::default();
    let events = Refusing { updated: AtomicUsize::new(0), refused: Mutex::new(Vec::new()) };
    refresh(&state, &events, &db, Trigger::Poller, || ok(round(vec![], &["A"], &[]))).await.unwrap();
    let new = || ok(round(vec![pr("o", "r", 1, &["A"])], &["A"], &[]));
    let inbox = refresh(&state, &events, &db, Trigger::Poller, new).await.unwrap();
    assert_eq!(*events.refused.lock().unwrap(), vec![Err("org.freedesktop.DBus.Error.ServiceUnknown".to_string())]);
    assert_eq!(state.cached().unwrap().fetched_at, inbox.fetched_at);
    assert_eq!(events.updated.load(Ordering::SeqCst), 2);
    // The next poller round still runs and notifies.
    let more = || ok(round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"])], &["A"], &[]));
    refresh(&state, &events, &db, Trigger::Poller, more).await.unwrap();
    assert_eq!(events.refused.lock().unwrap().len(), 2);
    assert_eq!(events.updated.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn deliver_passes_an_accepted_notification_through() {
    assert_eq!(deliver(1, async { Ok(()) }).await, Ok(()));
}

#[tokio::test]
async fn the_refresh_command_refuses_while_the_switch_is_off_without_calling_github() {
    let (db, state, events) = (db().await, PrInboxState::default(), Recorder::default());
    crate::commands::settings::set_setting(&db, "feature.code_hosting.pr_inbox", "false").await.unwrap();
    let counter = AtomicUsize::new(0);
    let calls = &counter;
    let fetch = move || async move {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(round(vec![], &["A"], &[]))
    };
    let refused = user_refresh(&state, &events, &db, fetch).await.unwrap_err();
    assert_eq!(refused, format!("feature_disabled: {PR_INBOX_FEATURE}"));
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    assert!(state.cached().is_none());
    // Back on: the same path runs a round.
    crate::commands::settings::set_setting(&db, "feature.code_hosting.pr_inbox", "true").await.unwrap();
    user_refresh(&state, &events, &db, fetch).await.unwrap();
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

/// AC-019: what wakes the poller (the wake itself: `poller::tests`).
#[test]
fn the_poll_period_and_the_switch_wake_the_poller() {
    assert!(setting_wakes_poller(POLL_MINUTES_KEY));
    assert!(!setting_wakes_poller("language"));
    let on = crate::features::resolve(&std::collections::HashMap::new());
    let off = crate::features::resolve(&std::collections::HashMap::from([(
        "feature.code_hosting.pr_inbox".to_string(),
        "false".to_string(),
    )]));
    assert!(switch_flipped(&Change { before: &off, after: &on }));
    assert!(switch_flipped(&Change { before: &on, after: &off }));
    assert!(!switch_flipped(&Change { before: &on, after: &on }));
}

/// The FE listens on these names (src/lib/prInboxWindow.ts).
#[test]
fn event_names_match_the_frontend() {
    let fe = include_str!("../../../src/lib/prInboxWindow.ts");
    for name in [UPDATED_EVENT, NOTIFICATION_CLICKED_EVENT] {
        assert!(fe.contains(&format!("'{name}'")), "{name}");
    }
}
