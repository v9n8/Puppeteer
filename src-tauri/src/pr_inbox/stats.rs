//! Size, CI and review facts of a PR, read from the same GraphQL search node as
//! its reviewers (`fetch::parse_review_requests_page`), and whether another of
//! the user's own accounts already reviewed it ([`reviewed_elsewhere`]).
//! Every field is best-effort: missing, null or mistyped → None.

use super::types::PrInboxItem;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Flattened into `PrInboxItem`, so the JSON keys stay flat snake_case.
#[derive(Debug, Serialize, Clone, Default, PartialEq)]
pub struct PrStats {
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub changed_files: Option<u64>,
    /// `APPROVED` / `CHANGES_REQUESTED` / `REVIEW_REQUIRED`.
    pub review_decision: Option<String>,
    /// Head commit's check rollup: `SUCCESS` / `FAILURE` / `ERROR` / `PENDING` / `EXPECTED`.
    pub ci_state: Option<String>,
    /// Latest time one of the user's accounts was asked to review (timeline window).
    pub review_requested_at: Option<String>,
    /// The account label (login until [`label_reviewed_elsewhere`]) of another
    /// own account that already reviewed the PR since the request still pending
    /// on this one. The UI hides these by default; badge and notification skip them.
    pub reviewed_elsewhere_by: Option<String>,
}

fn text(node: &Value, ptr: &str) -> Option<String> {
    node.pointer(ptr).and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

fn lower_login(v: &Value, ptr: &str) -> Option<String> {
    v.pointer(ptr).and_then(|s| s.as_str()).map(str::to_lowercase)
}

fn array<'a>(node: &'a Value, ptr: &str) -> impl Iterator<Item = &'a Value> {
    node.pointer(ptr).and_then(|n| n.as_array()).into_iter().flatten()
}

/// Latest `ReviewRequestedEvent.createdAt` addressed to one of `logins`.
/// GraphQL `DateTime`s are all RFC 3339 UTC (`Z`), so they compare as strings.
fn latest_request_to<'a>(node: &'a Value, logins: &HashSet<String>) -> Option<&'a str> {
    array(node, "/timelineItems/nodes")
        .filter(|ev| lower_login(ev, "/requestedReviewer/login").is_some_and(|l| logins.contains(&l)))
        .filter_map(|ev| ev.get("createdAt").and_then(|s| s.as_str()))
        .max()
}

/// The own logins (lowercased) the PR still has a pending review request for.
fn requested_own(node: &Value, own_logins: &HashSet<String>) -> HashSet<String> {
    array(node, "/reviewRequests/nodes")
        .filter_map(|req| lower_login(req, "/requestedReviewer/login"))
        .filter(|login| own_logins.contains(login))
        .collect()
}

/// Every field of [`PrStats`] from one GraphQL PR node; `own_logins` lowercased.
pub(super) fn parse(node: &Value, own_logins: &HashSet<String>) -> PrStats {
    let number = |key: &str| node.get(key).and_then(|n| n.as_u64());
    // "Requested" dates the request the PR still waits on: an own account that
    // already reviewed (no longer requested) does not move it.
    let requested = requested_own(node, own_logins);
    let asked = if requested.is_empty() { own_logins } else { &requested };
    PrStats {
        additions: number("additions"),
        deletions: number("deletions"),
        changed_files: number("changedFiles"),
        review_decision: text(node, "/reviewDecision"),
        ci_state: text(node, "/commits/nodes/0/commit/statusCheckRollup/state"),
        review_requested_at: latest_request_to(node, asked).map(str::to_string),
        reviewed_elsewhere_by: reviewed_elsewhere(node, own_logins),
    }
}

/// The login of an own account that already reviewed this PR, when the PR is
/// only still in the inbox because ANOTHER own account is requested too.
/// Counts a submitted review (any state but PENDING) by an own account no
/// longer requested, made at or after the latest request to the still-requested
/// own accounts — a request after it means the PR waits again. An unknown
/// request time (older than the timeline window) counts as before the review.
/// The latest such review wins.
pub(super) fn reviewed_elsewhere(node: &Value, own_logins: &HashSet<String>) -> Option<String> {
    let requested = requested_own(node, own_logins);
    if requested.is_empty() {
        return None;
    }
    let requested_at = latest_request_to(node, &requested);
    array(node, "/latestReviews/nodes")
        .filter(|r| r.get("state").and_then(|s| s.as_str()).is_some_and(|s| s != "PENDING"))
        .filter_map(|r| {
            let login = r.pointer("/author/login").and_then(|s| s.as_str())?;
            let at = r.get("submittedAt").and_then(|s| s.as_str())?;
            let l = login.to_lowercase();
            (own_logins.contains(&l) && !requested.contains(&l)).then_some((at, login))
        })
        .filter(|(at, _)| requested_at.is_none_or(|req| *at >= req))
        .max_by(|a, b| a.0.cmp(b.0))
        .map(|(_, login)| login.to_string())
}

/// Swap the reviewer login for its account label (`labels`: lowercased login →
/// label); a login without a label stays as it is.
pub(super) fn label_reviewed_elsewhere(items: &mut [PrInboxItem], labels: &HashMap<String, String>) {
    for item in items {
        if let Some(login) = item.stats.reviewed_elsewhere_by.take() {
            let label = labels.get(&login.to_lowercase()).cloned().unwrap_or(login);
            item.stats.reviewed_elsewhere_by = Some(label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn own(logins: &[&str]) -> HashSet<String> {
        logins.iter().map(|l| l.to_lowercase()).collect()
    }

    fn request(login: &str) -> Value {
        json!({ "requestedReviewer": { "__typename": "User", "login": login } })
    }

    fn event(login: &str, at: &str) -> Value {
        json!({ "createdAt": at, "requestedReviewer": { "login": login } })
    }

    fn review(login: &str, state: &str, at: &str) -> Value {
        json!({ "state": state, "submittedAt": at, "author": { "login": login } })
    }

    /// A PR node with the review parts only.
    fn node(requests: Vec<Value>, events: Vec<Value>, reviews: Vec<Value>) -> Value {
        json!({
            "reviewRequests": { "nodes": requests },
            "timelineItems": { "nodes": events },
            "latestReviews": { "nodes": reviews },
        })
    }

    #[test]
    fn parse_reads_every_field() {
        let n = json!({
            "additions": 120, "deletions": 30, "changedFiles": 4,
            "reviewDecision": "CHANGES_REQUESTED",
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] },
            "timelineItems": { "nodes": [
                event("Me", "2026-01-02T00:00:00Z"),
                event("bob", "2026-01-05T00:00:00Z"),
                { "createdAt": "2026-01-06T00:00:00Z", "requestedReviewer": { "slug": "core" } },
                event("me", "2026-01-03T00:00:00Z"),
            ] },
        });
        let stats = parse(&n, &own(&["me"]));
        assert_eq!(
            stats,
            PrStats {
                additions: Some(120),
                deletions: Some(30),
                changed_files: Some(4),
                review_decision: Some("CHANGES_REQUESTED".into()),
                ci_state: Some("FAILURE".into()),
                // Own logins only: bob's and the team's later events are ignored.
                review_requested_at: Some("2026-01-03T00:00:00Z".into()),
                reviewed_elsewhere_by: None,
            }
        );
    }

    #[test]
    fn parse_keeps_zero_and_drops_each_bad_field_alone() {
        let full = json!({
            "additions": 0, "deletions": 0, "changedFiles": 1, "reviewDecision": "APPROVED",
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] },
        });
        assert_eq!(parse(&full, &own(&[])).additions, Some(0));
        for (key, bad) in [
            ("additions", json!(null)),
            ("additions", json!("12")),
            ("additions", json!(-1)),
            ("deletions", json!(1.5)),
            ("changedFiles", json!(null)),
            ("reviewDecision", json!("")),
            ("reviewDecision", json!(7)),
            ("commits", json!(null)),
        ] {
            let mut n = full.clone();
            n[key] = bad.clone();
            let stats = parse(&n, &own(&[]));
            let got = [
                ("additions", stats.additions.is_some()),
                ("deletions", stats.deletions.is_some()),
                ("changedFiles", stats.changed_files.is_some()),
                ("reviewDecision", stats.review_decision.is_some()),
                ("commits", stats.ci_state.is_some()),
            ];
            for (field, present) in got {
                assert_eq!(present, field != key, "{key} = {bad}: {field}");
            }
        }
        let mut missing = full.clone();
        missing.as_object_mut().unwrap().remove("changedFiles");
        assert_eq!(parse(&missing, &own(&[])).changed_files, None);
    }

    /// B requested on 01; A requested on 05 and reviewed on 06: the PR waits
    /// on B, so "Requested" says 01, not A's 05.
    #[test]
    fn requested_at_follows_the_still_requested_own_account() {
        let n = node(
            vec![request("B")],
            vec![event("B", "2026-01-01T00:00:00Z"), event("A", "2026-01-05T00:00:00Z")],
            vec![review("A", "APPROVED", "2026-01-06T00:00:00Z")],
        );
        let stats = parse(&n, &own(&["A", "B"]));
        assert_eq!(stats.review_requested_at.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(stats.reviewed_elsewhere_by.as_deref(), Some("A"));
    }

    /// No checks: `statusCheckRollup` null or no commit at all → no CI state.
    #[test]
    fn parse_without_a_check_rollup_has_no_ci_state() {
        let null_rollup = json!({ "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] } });
        assert_eq!(parse(&null_rollup, &own(&[])).ci_state, None);
        let no_commit = json!({ "commits": { "nodes": [] } });
        assert_eq!(parse(&no_commit, &own(&[])), PrStats::default());
    }

    #[test]
    fn one_own_account_requested_and_no_other_review_is_not_reviewed_elsewhere() {
        let n = node(vec![request("B")], vec![event("B", "2026-01-01T00:00:00Z")], vec![]);
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])), None);
        // Only one own account at all: its own (older) review does not hide it.
        let n = node(vec![request("B")], vec![], vec![review("B", "APPROVED", "2026-01-02T00:00:00Z")]);
        assert_eq!(reviewed_elsewhere(&n, &own(&["B"])), None);
    }

    #[test]
    fn a_review_by_another_own_account_after_the_request_counts() {
        let n = node(
            vec![request("B"), request("bob")],
            vec![event("B", "2026-01-01T00:00:00Z")],
            vec![review("A", "APPROVED", "2026-01-02T00:00:00Z")],
        );
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])).as_deref(), Some("A"));
        // At the same second counts too.
        let n = node(
            vec![request("B")],
            vec![event("B", "2026-01-02T00:00:00Z")],
            vec![review("A", "COMMENTED", "2026-01-02T00:00:00Z")],
        );
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])).as_deref(), Some("A"));
    }

    /// A review older than the latest request to B (also: B re-requested after it).
    #[test]
    fn a_request_after_the_review_shows_the_pr_again() {
        let n = node(
            vec![request("B")],
            vec![event("B", "2026-01-01T00:00:00Z"), event("B", "2026-01-03T00:00:00Z")],
            vec![review("A", "APPROVED", "2026-01-02T00:00:00Z")],
        );
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])), None);
    }

    #[test]
    fn pending_and_non_own_reviews_never_count() {
        let reviews = vec![
            review("A", "PENDING", "2026-01-02T00:00:00Z"),
            review("bob", "APPROVED", "2026-01-02T00:00:00Z"),
        ];
        let n = node(vec![request("B")], vec![event("B", "2026-01-01T00:00:00Z")], reviews);
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])), None);
    }

    /// The request is older than the timeline window: the review counts.
    #[test]
    fn an_unknown_request_time_counts_as_before_the_review() {
        let n = node(vec![request("B")], vec![], vec![review("A", "APPROVED", "2020-01-01T00:00:00Z")]);
        assert_eq!(reviewed_elsewhere(&n, &own(&["A", "B"])).as_deref(), Some("A"));
    }

    #[test]
    fn the_latest_own_review_wins_and_logins_compare_case_insensitively() {
        let n = node(
            vec![request("b")],
            vec![event("B", "2026-01-01T00:00:00Z")],
            vec![
                review("A", "APPROVED", "2026-01-02T00:00:00Z"),
                review("C", "CHANGES_REQUESTED", "2026-01-04T00:00:00Z"),
            ],
        );
        assert_eq!(reviewed_elsewhere(&n, &own(&["a", "B", "c"])).as_deref(), Some("C"));
    }

    fn item(reviewed_by: Option<&str>) -> PrInboxItem {
        let mut item = super::super::seen::tests::pr("o", "r", 1, &["acc"]);
        item.stats.reviewed_elsewhere_by = reviewed_by.map(str::to_string);
        item
    }

    #[test]
    fn the_reviewer_login_becomes_its_account_label() {
        let labels = HashMap::from([("alice-work".to_string(), "Work".to_string())]);
        let mut items = vec![item(Some("Alice-Work")), item(Some("ghost")), item(None)];
        label_reviewed_elsewhere(&mut items, &labels);
        let got: Vec<Option<&str>> = items.iter().map(|i| i.stats.reviewed_elsewhere_by.as_deref()).collect();
        assert_eq!(got, vec![Some("Work"), Some("ghost"), None]);
    }
}
