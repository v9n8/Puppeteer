use super::logic::tests::row;
use super::store::tests::db;
use super::types::MentionAccountError;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Records every broadcast (the only thing a round sends out).
#[derive(Default)]
pub(crate) struct Recorder {
    pub updated: Mutex<Vec<CachedMentions>>,
}

impl MentionsEvents for Recorder {
    fn updated(&self, cached: &CachedMentions) {
        self.updated.lock().unwrap().push(cached.clone());
    }
}

/// A database with the Mentions switch on.
pub(crate) async fn switched_on() -> Db {
    let db = db().await;
    crate::commands::settings::set_setting(&db, "feature.code_hosting.mentions", "true").await.unwrap();
    db
}

/// A state whose cache holds `rows` (as a finished round left it).
pub(crate) fn state_with(rows: Vec<types::MentionRow>) -> GithubMentionsState {
    let state = GithubMentionsState::default();
    let cached = CachedMentions { rows, errors: Vec::new(), muted: Vec::new(), fetched_at: "2026-12-20T12:00:00Z".into() };
    state.keep(&cached, true);
    state
}

fn result(rows: Vec<types::MentionRow>) -> MentionsResult {
    MentionsResult { rows, errors: Vec::new() }
}

fn ok(rows: Vec<types::MentionRow>) -> std::future::Ready<Result<MentionsResult, String>> {
    std::future::ready(Ok(result(rows)))
}

#[tokio::test]
async fn a_round_while_another_runs_joins_it() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    let calls = AtomicUsize::new(0);
    let release = tokio::sync::Notify::new();
    let (count, wait) = (&calls, &release);
    let slow = refresh(&state, &events, &db, move || async move {
        count.fetch_add(1, Ordering::SeqCst);
        wait.notified().await;
        Ok(result(vec![row("A", "acme", "web", 1)]))
    });
    let joined = async {
        // Let the first round take the lock, then ask for another one.
        tokio::task::yield_now().await;
        let second = refresh(&state, &events, &db, move || {
            count.fetch_add(1, Ordering::SeqCst);
            ok(vec![])
        });
        let (second, ()) = tokio::join!(second, async {
            tokio::task::yield_now().await;
            release.notify_one();
        });
        second
    };
    let (first, second) = tokio::join!(slow, joined);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one set of GitHub calls");
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(events.updated.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_round_past_its_deadline_fails_and_keeps_the_last_list() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    let first = refresh(&state, &events, &db, || ok(vec![row("A", "acme", "web", 1)])).await.unwrap();
    let late = refresh_within(&state, &events, &db, Duration::from_millis(20), || std::future::pending()).await;
    assert_eq!(late, Err(TIMEOUT_MESSAGE.to_string()));
    let failed = refresh(&state, &events, &db, || std::future::ready(Err("boom".to_string()))).await;
    assert_eq!(failed, Err("boom".to_string()));
    assert_eq!(state.cached(), Some(first));
    assert_eq!(events.updated.lock().unwrap().len(), 1);
    assert!(state.since_last_round().is_some());
}

#[tokio::test]
async fn commands_refuse_while_the_switch_is_off_without_calling_github() {
    let (db, events) = (db().await, Recorder::default());
    let state = state_with(vec![row("A", "acme", "web", 1)]);
    let off = format!("feature_disabled: {MENTIONS_FEATURE}");
    assert_eq!(read_cache(&db, &state).await.unwrap_err(), off);
    assert_eq!(mute(&state, &events, &db, "repo", "repo:acme/web", "acme/web").await.unwrap_err(), off);
    assert_eq!(unmute(&state, &events, &db, "repo:acme/web").await.unwrap_err(), off);
    assert_eq!(mark_opened(&state, &events, &db, "A|issue:acme/web#1").await.unwrap_err(), off);
    let calls = AtomicUsize::new(0);
    let check = launch::check_with(&state, &events, &db, "A|issue:acme/web#1", |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok("run".to_string()))
    });
    assert_eq!(check.await.unwrap_err(), off);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(store::muted(&db).await.is_empty(), "nothing written");
    assert!(events.updated.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_cache_reads_without_calling_github() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    assert_eq!(read_cache(&db, &state).await, Ok(None));
    let round = refresh(&state, &events, &db, || ok(vec![row("A", "acme", "web", 1)])).await.unwrap();
    // No fetch is given to a cache read: it cannot reach GitHub.
    assert_eq!(read_cache(&db, &state).await, Ok(Some(round)));
}

#[tokio::test]
async fn a_round_broadcasts_once_and_never_notifies() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    let errors = vec![MentionAccountError {
        account_id: "B".into(),
        account_label: "Alt".into(),
        code: Some(fetch::SCOPE_CODE.into()),
        message: "The token lacks the notifications scope".into(),
    }];
    let rows = vec![row("A", "acme", "web", 2), row("A", "acme", "web", 1)];
    let fetched = MentionsResult { rows, errors: errors.clone() };
    let cached = refresh(&state, &events, &db, || std::future::ready(Ok(fetched))).await.unwrap();
    // MentionsEvents has no notify: a round can only broadcast the list.
    assert_eq!(*events.updated.lock().unwrap(), vec![cached.clone()]);
    assert_eq!(cached.errors, errors);
    assert_eq!(cached.rows.len(), 2);
}

#[tokio::test]
async fn mute_and_unmute_rebroadcast_the_cache_without_a_round() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    let calls = AtomicUsize::new(0);
    let rows = vec![row("A", "acme", "web", 1), row("B", "acme", "web", 1), row("A", "acme", "api", 2)];
    refresh(&state, &events, &db, || {
        calls.fetch_add(1, Ordering::SeqCst);
        ok(rows)
    })
    .await
    .unwrap();

    let muted = mute(&state, &events, &db, "thread", "issue:acme/web#1", "acme/web#1 · Issue 1").await.unwrap();
    assert_eq!(muted.rows.iter().map(|r| r.muted).collect::<Vec<_>>(), vec![true, true, false]);
    assert_eq!(muted.muted.len(), 1);
    let repo = mute(&state, &events, &db, "repo", "repo:Acme/API", "Acme/API").await.unwrap();
    assert!(repo.rows.iter().all(|r| r.muted));
    assert_eq!(repo.muted[1].key, "repo:acme/api");

    let back = unmute(&state, &events, &db, "issue:acme/web#1").await.unwrap();
    assert_eq!(back.rows.iter().map(|r| r.muted).collect::<Vec<_>>(), vec![false, false, true]);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no round");
    assert_eq!(events.updated.lock().unwrap().len(), 4);
    assert_eq!(state.cached(), Some(back));

    let bad = mute(&state, &events, &db, "repo", "issue:acme/web#1", "x").await;
    assert!(bad.unwrap_err().starts_with("invalid_mention_key:"));
}

#[tokio::test]
async fn opening_a_row_marks_its_current_mention() {
    let (db, state, events) = (switched_on().await, GithubMentionsState::default(), Recorder::default());
    refresh(&state, &events, &db, || ok(vec![row("A", "acme", "web", 1), row("B", "acme", "web", 1)])).await.unwrap();
    let opened = mark_opened(&state, &events, &db, "A|issue:acme/web#1").await.unwrap();
    assert_eq!(opened.rows.iter().map(|r| r.opened).collect::<Vec<_>>(), vec![true, false]);
    let missing = mark_opened(&state, &events, &db, "A|issue:acme/web#9").await;
    assert!(missing.unwrap_err().starts_with("mention_not_found:"));
}

#[test]
fn only_the_muted_list_is_portable() {
    use crate::commands::settings::is_portable_setting;
    assert!(is_portable_setting(MUTED_KEY));
    assert!(!is_portable_setting(store::RUNS_KEY));
    assert!(!is_portable_setting(store::OPENED_KEY));
}

#[tokio::test]
async fn the_poller_follows_the_mentions_switch_and_the_pr_inbox_period() {
    let db = db().await;
    assert_eq!(poller::inputs(&db).await, (false, Some(Duration::from_secs(300))), "off by default");
    for (key, value) in [
        ("feature.code_hosting.mentions", "true"),
        ("feature.code_hosting.pr_inbox", "false"),
        (crate::pr_inbox::POLL_MINUTES_KEY, "2"),
    ] {
        crate::commands::settings::set_setting(&db, key, value).await.unwrap();
    }
    assert_eq!(poller::inputs(&db).await, (true, Some(Duration::from_secs(120))));
    crate::commands::settings::set_setting(&db, crate::pr_inbox::POLL_MINUTES_KEY, "0").await.unwrap();
    assert_eq!(poller::inputs(&db).await, (true, None), "0 = manual only");
    assert!(setting_wakes_poller(crate::pr_inbox::POLL_MINUTES_KEY));
    assert!(!setting_wakes_poller(MUTED_KEY));
}

#[test]
fn turning_the_switch_on_makes_a_round_due_at_once() {
    use crate::features::apply::Change;
    use crate::pr_inbox::poller::{next_wait, Wait};
    let on = crate::features::resolve(&std::collections::HashMap::from([(
        "feature.code_hosting.mentions".to_string(),
        "true".to_string(),
    )]));
    let off = crate::features::resolve(&std::collections::HashMap::new());
    let period = Some(Duration::from_secs(600));
    let state = GithubMentionsState::default();
    state.record(Ok(()));
    assert!(matches!(next_wait(true, period, state.since_last_round()), Wait::Sleep(_)));
    assert!(switch_changed(&state, &Change { before: &on, after: &off }));
    assert!(state.since_last_round().is_some(), "turning it off keeps the last round");
    assert!(!switch_changed(&state, &Change { before: &on, after: &on }));
    assert!(switch_changed(&state, &Change { before: &off, after: &on }));
    assert!(matches!(next_wait(true, period, state.since_last_round()), Wait::Now));
}
