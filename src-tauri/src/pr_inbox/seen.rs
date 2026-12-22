//! Which review requests are new since the last round. The set is stored under
//! `pr_inbox.seen` so PRs that arrived while the app was closed still count as
//! new; with nothing stored (first run, fresh machine) a round only records.
//!
//! It is kept per account: what each account listed at its last successful
//! fetch. An account that fails keeps its last list (its PRs are just missing
//! from this round) and stays known, so a PR requested meanwhile still notifies
//! when it is back; the other accounts' lists follow their inbox, so a PR that
//! left and is requested again notifies again, and the set never outgrows the
//! accounts' last lists.

use super::fetch::pr_map_key;
use super::types::{PrInboxItem, PrInboxResult};
use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Machine state: never in a settings backup, never written by the UI.
pub(crate) const SEEN_KEY: &str = "pr_inbox.seen";

/// What the notifier remembers between rounds.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Seen {
    /// Account id -> `owner/repo#number` (lowercased) of the PRs it listed at
    /// its last successful fetch. An account missing here is new: it stays quiet.
    pub accounts: BTreeMap<String, BTreeSet<String>>,
}

fn key(item: &PrInboxItem) -> String {
    pr_map_key(&item.owner, &item.repo, item.number)
}

/// The PRs of `result` not in `prev`, and what to remember next. A PR is new
/// when no account listed it last time and one of its reviewer accounts is
/// known, so the first round — of the app, or of an account just added — stays
/// quiet. A PR another own account already reviewed is recorded but never new,
/// so a round whose GraphQL lookup drops that mark later does not notify either.
pub(super) fn diff_seen(prev: Option<Seen>, result: &PrInboxResult) -> (Vec<PrInboxItem>, Seen) {
    let new = match &prev {
        Some(seen) => result
            .items
            .iter()
            .filter(|i| {
                let k = key(i);
                !seen.accounts.values().any(|prs| prs.contains(&k))
            })
            .filter(|i| i.reviewer_accounts.iter().any(|a| seen.accounts.contains_key(&a.account_id)))
            .filter(|i| i.stats.reviewed_elsewhere_by.is_none())
            .cloned()
            .collect(),
        None => Vec::new(),
    };
    let mut next = Seen::default();
    for account in &result.fetched_accounts {
        let listed = result
            .items
            .iter()
            .filter(|i| i.reviewer_accounts.iter().any(|a| &a.account_id == account))
            .map(key)
            .collect();
        next.accounts.insert(account.clone(), listed);
    }
    // A known account that failed keeps its last list and stays known.
    let mut prev = prev.unwrap_or_default();
    for error in &result.errors {
        if let Some(listed) = prev.accounts.remove(&error.account_id) {
            next.accounts.insert(error.account_id.clone(), listed);
        }
    }
    (new, next)
}

/// The PRs of `result` not seen before (see [`diff_seen`]); records the rest.
/// An unreadable stored value counts as none: the round records quietly.
pub(super) async fn take_new(db: &Db, result: &PrInboxResult) -> Result<Vec<PrInboxItem>, String> {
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
    use super::*;
    use crate::pr_inbox::types::{PrInboxAccountError, PrInboxReviewerAccount};

    /// PR `owner/repo#number` asked of `accounts` (first = the item's account).
    pub(crate) fn pr(owner: &str, repo: &str, number: u64, accounts: &[&str]) -> PrInboxItem {
        PrInboxItem {
            account_id: accounts[0].into(),
            account_label: accounts[0].into(),
            owner: owner.into(),
            repo: repo.into(),
            number,
            title: format!("Title {number}"),
            html_url: format!("https://github.com/{owner}/{repo}/pull/{number}"),
            author_login: "alice".into(),
            author_avatar_url: None,
            author_is_bot: false,
            draft: false,
            labels: Vec::new(),
            updated_at: "2026-01-01T00:00:00+00:00".into(),
            mapped: false,
            project_id: None,
            repo_id: None,
            project_name: None,
            existing_run_id: None,
            existing_run_status: None,
            guide_run_id: None,
            reviewer_accounts: accounts
                .iter()
                .map(|a| PrInboxReviewerAccount { account_id: (*a).into(), account_label: (*a).into() })
                .collect(),
            requested_reviewers: Vec::new(),
            head_sha: None,
            reviewed_head_sha: None,
            needs_rereview: false,
            stats: Default::default(),
        }
    }

    pub(crate) fn round(items: Vec<PrInboxItem>, fetched: &[&str], failed: &[&str]) -> PrInboxResult {
        PrInboxResult {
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

    fn numbers(items: &[PrInboxItem]) -> Vec<u64> {
        items.iter().map(|i| i.number).collect()
    }

    /// `Seen` from `(account, [keys])`.
    fn seen(accounts: &[(&str, &[&str])]) -> Seen {
        Seen {
            accounts: accounts
                .iter()
                .map(|(a, keys)| ((*a).to_string(), keys.iter().map(|k| (*k).to_string()).collect()))
                .collect(),
        }
    }

    #[test]
    fn nothing_stored_records_everything_and_reports_nothing() {
        let r = round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"])], &["A"], &[]);
        let (new, next) = diff_seen(None, &r);
        assert!(new.is_empty());
        assert_eq!(next, seen(&[("A", &["o/r#1", "o/r#2"])]));
    }

    #[test]
    fn a_pr_not_seen_before_is_new() {
        let prev = seen(&[("A", &["o/r#1"])]);
        let r = round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"])], &["A"], &[]);
        let (new, next) = diff_seen(Some(prev), &r);
        assert_eq!(numbers(&new), vec![2]);
        assert_eq!(next, seen(&[("A", &["o/r#1", "o/r#2"])]));
    }

    #[test]
    fn an_account_just_added_stays_quiet() {
        let prev = seen(&[("A", &[])]);
        let r = round(vec![pr("o", "r", 5, &["B"]), pr("o", "r", 6, &["B", "A"])], &["A", "B"], &[]);
        let (new, next) = diff_seen(Some(prev), &r);
        // #6 is also asked of A, which was known.
        assert_eq!(numbers(&new), vec![6]);
        assert_eq!(next, seen(&[("A", &["o/r#6"]), ("B", &["o/r#5", "o/r#6"])]));
    }

    /// An account added while it cannot be fetched stays unknown: its first good round is quiet.
    #[test]
    fn a_new_account_that_fails_stays_unknown() {
        let prev = seen(&[("A", &[])]);
        let (_, next) = diff_seen(Some(prev), &round(vec![], &["A"], &["B"]));
        assert_eq!(next, seen(&[("A", &[])]));
        let (new, _) = diff_seen(Some(next), &round(vec![pr("o", "r", 5, &["B"])], &["A", "B"], &[]));
        assert!(new.is_empty());
    }

    #[test]
    fn a_failed_account_keeps_its_prs_seen_for_the_next_round() {
        let prev = seen(&[("A", &["o/r#1"]), ("B", &["o/r#2"])]);
        // Round 2: A fails, so its #1 is missing.
        let r2 = round(vec![pr("o", "r", 2, &["B"])], &["B"], &["A"]);
        let (new, next) = diff_seen(Some(prev), &r2);
        assert!(new.is_empty());
        assert_eq!(next, seen(&[("A", &["o/r#1"]), ("B", &["o/r#2"])]));
        // Round 3: A is back; #1 is not new.
        let r3 = round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["B"])], &["A", "B"], &[]);
        let (new, _) = diff_seen(Some(next), &r3);
        assert!(new.is_empty());
    }

    /// Round N ok, N+1 A fails, #9 requested meanwhile, N+2 ok: #9 is new.
    #[test]
    fn a_pr_requested_while_its_account_failed_is_new_when_it_is_back() {
        let n = seen(&[("A", &["o/r#1"])]);
        let (_, after_failure) = diff_seen(Some(n), &round(vec![], &[], &["A"]));
        assert_eq!(after_failure, seen(&[("A", &["o/r#1"])]));
        let back = round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 9, &["A"])], &["A"], &[]);
        let (new, _) = diff_seen(Some(after_failure), &back);
        assert_eq!(numbers(&new), vec![9]);
    }

    #[test]
    fn keys_compare_case_insensitively() {
        let prev = seen(&[("A", &["acme/web#7"])]);
        let r = round(vec![pr("Acme", "Web", 7, &["A"])], &["A"], &[]);
        let (new, next) = diff_seen(Some(prev), &r);
        assert!(new.is_empty());
        assert_eq!(next, seen(&[("A", &["acme/web#7"])]));
    }

    #[test]
    fn a_pr_that_left_and_came_back_is_new_again() {
        let prev = seen(&[("A", &["o/r#1"])]);
        let (_, gone) = diff_seen(Some(prev), &round(vec![], &["A"], &[]));
        assert_eq!(gone, seen(&[("A", &[])]));
        let (new, _) = diff_seen(Some(gone), &round(vec![pr("o", "r", 1, &["A"])], &["A"], &[]));
        assert_eq!(numbers(&new), vec![1]);
    }

    /// While C keeps failing, A's list still follows A's inbox: a PR that left A
    /// and is requested again notifies, and C's frozen list does not grow.
    #[test]
    fn a_lasting_failure_of_one_account_does_not_freeze_the_others() {
        let mut state = seen(&[("A", &["o/r#1"]), ("C", &["o/r#7"])]);
        for items in [vec![], vec![pr("o", "r", 1, &["A"])]] {
            let (new, next) = diff_seen(Some(state), &round(items.clone(), &["A"], &["C"]));
            if items.is_empty() {
                assert!(new.is_empty());
                assert_eq!(next, seen(&[("A", &[]), ("C", &["o/r#7"])]));
            } else {
                assert_eq!(numbers(&new), vec![1]);
                assert_eq!(next, seen(&[("A", &["o/r#1"]), ("C", &["o/r#7"])]));
            }
            state = next;
        }
    }

    fn reviewed_elsewhere(number: u64) -> PrInboxItem {
        let mut item = pr("o", "r", number, &["B"]);
        item.stats.reviewed_elsewhere_by = Some("Work".into());
        item
    }

    /// Already reviewed with another own account: recorded, not reported; a
    /// plain new PR of the same round still is.
    #[test]
    fn a_pr_reviewed_with_another_account_is_recorded_but_not_new() {
        let prev = seen(&[("B", &["o/r#1"])]);
        let r = round(vec![pr("o", "r", 1, &["B"]), reviewed_elsewhere(2), pr("o", "r", 3, &["B"])], &["B"], &[]);
        let (new, next) = diff_seen(Some(prev), &r);
        assert_eq!(numbers(&new), vec![3]);
        assert_eq!(next, seen(&[("B", &["o/r#1", "o/r#2", "o/r#3"])]));
        // Re-requested later (mark gone): it was seen, so still no notification.
        let (new, _) = diff_seen(Some(next), &round(vec![pr("o", "r", 2, &["B"])], &["B"], &[]));
        assert!(new.is_empty());
    }

    /// Removed (or PAT-less) accounts drop out of the set.
    #[test]
    fn accounts_neither_fetched_nor_failed_are_forgotten() {
        let prev = seen(&[("A", &["o/r#1"]), ("Gone", &["o/r#2"])]);
        let (_, next) = diff_seen(Some(prev), &round(vec![pr("o", "r", 1, &["A"])], &["A"], &[]));
        assert_eq!(next, seen(&[("A", &["o/r#1"])]));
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

    /// The set survives a restart: a PR requested while the app was closed is new.
    #[tokio::test]
    async fn the_stored_set_round_trips_and_reports_prs_from_while_closed() {
        let db = db().await;
        let first = take_new(&db, &round(vec![pr("o", "r", 1, &["A"])], &["A"], &[])).await.unwrap();
        assert!(first.is_empty());
        let raw: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(SEEN_KEY)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(raw, r#"{"accounts":{"A":["o/r#1"]}}"#);
        let after_restart =
            take_new(&db, &round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 9, &["A"])], &["A"], &[])).await.unwrap();
        assert_eq!(numbers(&after_restart), vec![9]);
    }

    /// AC-030: the first poller round after a restart fails; the next good one
    /// still reports the PR requested while the app was closed.
    #[tokio::test]
    async fn a_failed_first_round_after_restart_keeps_reporting_prs_from_while_closed() {
        let db = db().await;
        take_new(&db, &round(vec![pr("o", "r", 1, &["A"])], &["A"], &[])).await.unwrap();
        // Restart; the first round hits a network error.
        assert!(take_new(&db, &round(vec![], &[], &["A"])).await.unwrap().is_empty());
        let back =
            take_new(&db, &round(vec![pr("o", "r", 1, &["A"]), pr("o", "r", 9, &["A"])], &["A"], &[])).await.unwrap();
        assert_eq!(numbers(&back), vec![9]);
    }

    #[tokio::test]
    async fn an_unreadable_stored_set_records_quietly() {
        let db = db().await;
        crate::commands::settings::set_setting(&db, SEEN_KEY, "not json").await.unwrap();
        let new = take_new(&db, &round(vec![pr("o", "r", 1, &["A"])], &["A"], &[])).await.unwrap();
        assert!(new.is_empty());
    }
}
