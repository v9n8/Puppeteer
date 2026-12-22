//! Which reviews and comments on the user's PRs are new since the last round.
//! Stored under `my_prs.seen` so events from while the app was closed still
//! count; with nothing stored (first run, fresh machine) a round only records.
//!
//! Kept per account, then per PR: the events (by GitHub node id, never by the
//! PR's `updatedAt`, which a push also moves) each account's last successful
//! fetch saw. A PR seen for the first time, or listed only by an account just
//! added, records quietly. An account that fails keeps its last map, so its
//! outage notifies nothing and its old events are not new when it is back.
//! Only listed PRs are written, so closed PRs and removed accounts drop out.

use super::types::{EventKind, MyPrItem, MyPrsResult};
use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Machine state: never in a settings backup, never written by the UI.
pub(crate) const SEEN_KEY: &str = "my_prs.seen";

/// Event keys kept per PR: the GraphQL window is 20 reviews + 20 comments.
const MAX_KEYS_PER_PR: usize = 40;

/// What the notifier remembers between rounds.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Seen {
    /// Account id -> `owner/repo#number` (lowercased) -> event keys.
    pub accounts: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
}

/// A review or comment to notify about.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NewEvent {
    pub kind: EventKind,
    pub who: String,
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

/// FNV-1a 32-bit of a node id as 8 hex chars: half the size of the raw id, and
/// stable across Rust versions (unlike `DefaultHasher`). A collision costs one
/// missed notification.
pub(super) fn event_key(id: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in id.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// Every event of the item (bots and own ones too: removing an account later
/// must not surface them as new). `classify::events` already reads at most 20
/// reviews + 20 comments; [`MAX_KEYS_PER_PR`] only guards the stored size.
fn keys_of(item: &MyPrItem) -> BTreeSet<String> {
    item.events.iter().rev().take(MAX_KEYS_PER_PR).map(|e| event_key(&e.id)).collect()
}

/// The person events of `result` not in `prev`, and what to remember next.
pub(super) fn diff_seen(prev: Option<Seen>, result: &MyPrsResult) -> (Vec<NewEvent>, Seen) {
    let mut new = Vec::new();
    if let Some(seen) = &prev {
        for item in &result.items {
            if !item.account_ids.iter().any(|a| seen.accounts.contains_key(a)) {
                continue;
            }
            let known: Vec<&BTreeSet<String>> = seen.accounts.values().filter_map(|prs| prs.get(&item.key)).collect();
            if known.is_empty() {
                continue;
            }
            for event in item.events.iter().filter(|e| e.person) {
                let key = event_key(&event.id);
                if !known.iter().any(|keys| keys.contains(&key)) {
                    new.push(NewEvent {
                        kind: event.kind,
                        who: event.who.clone(),
                        owner: item.owner.clone(),
                        repo: item.repo.clone(),
                        number: item.number,
                    });
                }
            }
        }
    }
    let mut next = Seen::default();
    for account in &result.fetched_accounts {
        let prs = result
            .items
            .iter()
            .filter(|i| i.account_ids.contains(account))
            .map(|i| (i.key.clone(), keys_of(i)))
            .collect();
        next.accounts.insert(account.clone(), prs);
    }
    // A known account that failed keeps its last map and stays known.
    let mut prev = prev.unwrap_or_default();
    for error in &result.errors {
        if let Some(prs) = prev.accounts.remove(&error.account_id) {
            next.accounts.insert(error.account_id.clone(), prs);
        }
    }
    (new, next)
}

/// The new person events of `result` (see [`diff_seen`]); records the rest.
/// An unreadable stored value counts as none: the round records quietly.
pub(super) async fn take_new(db: &Db, result: &MyPrsResult) -> Result<Vec<NewEvent>, String> {
    let prev: Option<Seen> = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SEEN_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let (new, next) = diff_seen(prev, result);
    let json = serde_json::to_string(&next).map_err(|e| e.to_string())?;
    crate::commands::settings::set_setting(db, SEEN_KEY, &json).await?;
    Ok(new)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::types::{MyPrEvent, MyPrGroup};
    use super::*;
    use crate::pr_inbox::fetch::pr_map_key;
    use crate::pr_inbox::types::PrInboxAccountError;

    /// A review / comment `id` by `who`; `person` = not a bot, not own.
    pub(crate) fn event(id: &str, kind: EventKind, who: &str, person: bool) -> MyPrEvent {
        MyPrEvent { id: id.into(), kind, who: who.into(), person }
    }

    pub(crate) fn approval(id: &str, who: &str) -> MyPrEvent {
        event(id, EventKind::Approved, who, true)
    }

    /// The user's PR `o/r#number`, listed by `accounts` (first = its account).
    pub(crate) fn mine(number: u64, accounts: &[&str], events: Vec<MyPrEvent>) -> MyPrItem {
        MyPrItem {
            key: pr_map_key("o", "r", number),
            account_id: accounts[0].into(),
            account_label: accounts[0].into(),
            owner: "o".into(),
            repo: "r".into(),
            number,
            title: format!("Title {number}"),
            html_url: format!("https://github.com/o/r/pull/{number}"),
            draft: false,
            updated_at: "2026-01-01T00:00:00+00:00".into(),
            group: MyPrGroup::Waiting,
            review_decision: None,
            ci_state: None,
            conflict: false,
            reviewers: Vec::new(),
            open_threads: 0,
            account_ids: accounts.iter().map(|a| (*a).to_string()).collect(),
            events,
        }
    }

    pub(crate) fn mine_round(items: Vec<MyPrItem>, fetched: &[&str], failed: &[&str]) -> MyPrsResult {
        MyPrsResult {
            items,
            errors: failed
                .iter()
                .map(|a| PrInboxAccountError {
                    account_id: (*a).into(),
                    account_label: (*a).into(),
                    message: "offline".into(),
                })
                .collect(),
            fetched_accounts: fetched.iter().map(|a| (*a).to_string()).collect(),
        }
    }

    fn ids(new: &[NewEvent]) -> Vec<(u64, &str)> {
        new.iter().map(|e| (e.number, e.who.as_str())).collect()
    }

    /// Round 1 of account A: PR #1 with `e1` by alice.
    fn after_first_round() -> Seen {
        diff_seen(None, &mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice")])], &["A"], &[])).1
    }

    #[test]
    fn nothing_stored_records_quietly() {
        let r = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice"), approval("e2", "bob")])], &["A"], &[]);
        let (new, next) = diff_seen(None, &r);
        assert!(new.is_empty());
        let keys: BTreeSet<String> = [event_key("e1"), event_key("e2")].into_iter().collect();
        assert_eq!(next.accounts["A"]["o/r#1"], keys);
    }

    #[test]
    fn a_new_person_approval_on_a_known_pr_is_new() {
        let r = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice"), approval("e2", "bob")])], &["A"], &[]);
        let (new, _) = diff_seen(Some(after_first_round()), &r);
        assert_eq!(
            new,
            vec![NewEvent { kind: EventKind::Approved, who: "bob".into(), owner: "o".into(), repo: "r".into(), number: 1 }]
        );
    }

    #[test]
    fn bot_and_own_events_are_recorded_not_new() {
        let events = vec![
            approval("e1", "alice"),
            event("e2", EventKind::Commented, "github-actions", false),
            event("e3", EventKind::Commented, "me", false),
        ];
        let (new, next) = diff_seen(Some(after_first_round()), &mine_round(vec![mine(1, &["A"], events)], &["A"], &[]));
        assert!(new.is_empty());
        assert_eq!(next.accounts["A"]["o/r#1"].len(), 3);
    }

    /// Same ids, but the PR got commits, a new title and a new `updated_at`.
    #[test]
    fn a_known_event_is_never_new_again() {
        let mut pr = mine(1, &["A"], vec![approval("e1", "alice")]);
        pr.updated_at = "2026-02-01T00:00:00+00:00".into();
        pr.title = "Renamed".into();
        pr.group = MyPrGroup::Action;
        let (new, next) = diff_seen(Some(after_first_round()), &mine_round(vec![pr], &["A"], &[]));
        assert!(new.is_empty());
        let (again, _) = diff_seen(Some(next), &mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice")])], &["A"], &[]));
        assert!(again.is_empty());
    }

    #[test]
    fn a_new_pr_or_new_account_records_quietly() {
        // #2 is new to A; #3 only B lists, and B was never fetched before.
        let r = mine_round(
            vec![
                mine(1, &["A"], vec![approval("e1", "alice")]),
                mine(2, &["A"], vec![approval("e2", "bob")]),
                mine(3, &["B"], vec![approval("e3", "carol")]),
            ],
            &["A", "B"],
            &[],
        );
        let (new, next) = diff_seen(Some(after_first_round()), &r);
        assert!(new.is_empty());
        // Next round: both are known now, so a new event on either notifies.
        let r2 = mine_round(
            vec![
                mine(2, &["A"], vec![approval("e2", "bob"), approval("e4", "dan")]),
                mine(3, &["B"], vec![approval("e3", "carol"), approval("e5", "erin")]),
            ],
            &["A", "B"],
            &[],
        );
        assert_eq!(ids(&diff_seen(Some(next), &r2).0), vec![(2, "dan"), (3, "erin")]);
    }

    /// Round N ok, N+1 A fails, N+2 A is back with one event from meanwhile.
    #[test]
    fn a_failed_account_keeps_its_events_and_notifies_only_new_ones_later() {
        let (new, kept) = diff_seen(Some(after_first_round()), &mine_round(vec![], &[], &["A"]));
        assert!(new.is_empty());
        assert_eq!(kept, after_first_round());
        let back = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice"), approval("e2", "bob")])], &["A"], &[]);
        assert_eq!(ids(&diff_seen(Some(kept), &back).0), vec![(1, "bob")]);
    }

    #[test]
    fn closed_prs_and_removed_accounts_are_dropped() {
        let mut prev = after_first_round();
        prev.accounts.insert("Gone".into(), BTreeMap::from([("o/r#9".to_string(), BTreeSet::new())]));
        let r = mine_round(vec![mine(2, &["A"], vec![])], &["A"], &[]);
        let (_, next) = diff_seen(Some(prev), &r);
        let listed: Vec<(&str, Vec<&str>)> =
            next.accounts.iter().map(|(a, prs)| (a.as_str(), prs.keys().map(String::as_str).collect())).collect();
        assert_eq!(listed, vec![("A", vec!["o/r#2"])]);
    }

    #[test]
    fn the_seen_state_stays_under_one_kilobyte_per_pr() {
        let long_id = |n: usize| format!("PRR_kwDOAbCdEf4{n:010}");
        let events = |count: usize| (0..count).map(|n| approval(&long_id(n), "alice")).collect::<Vec<_>>();
        let many: Vec<MyPrItem> = (1..=100).map(|n| mine(n, &["A"], events(40))).collect();
        let (_, next) = diff_seen(None, &mine_round(many, &["A"], &[]));
        assert!(serde_json::to_string(&next).unwrap().len() <= 100 * 1024);
        let (_, one) = diff_seen(None, &mine_round(vec![mine(1, &["A"], events(200))], &["A"], &[]));
        assert!(serde_json::to_string(&one).unwrap().len() <= 1024);
    }

    #[test]
    fn event_keys_are_stable_fnv1a() {
        assert_eq!(event_key(""), "811c9dc5");
        assert_eq!(event_key("a"), "e40c292c");
        assert_eq!(event_key("PRR_kwDOAbCdEf4"), event_key("PRR_kwDOAbCdEf4"));
        assert_ne!(event_key("IC_1"), event_key("IC_2"));
    }

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// The state survives a restart: an approval from while the app was closed is new.
    #[tokio::test]
    async fn the_stored_state_round_trips_and_reports_events_from_while_closed() {
        let db = db().await;
        let first = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice")])], &["A"], &[]);
        assert!(take_new(&db, &first).await.unwrap().is_empty());
        let raw: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(SEEN_KEY)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(raw, format!(r#"{{"accounts":{{"A":{{"o/r#1":["{}"]}}}}}}"#, event_key("e1")));
        let later = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice"), approval("e2", "bob")])], &["A"], &[]);
        assert_eq!(ids(&take_new(&db, &later).await.unwrap()), vec![(1, "bob")]);
    }

    #[tokio::test]
    async fn an_unreadable_stored_state_records_quietly() {
        let db = db().await;
        crate::commands::settings::set_setting(&db, SEEN_KEY, "not json").await.unwrap();
        let r = mine_round(vec![mine(1, &["A"], vec![approval("e1", "alice")])], &["A"], &[]);
        assert!(take_new(&db, &r).await.unwrap().is_empty());
    }
}
