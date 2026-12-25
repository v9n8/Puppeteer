use super::*;
use serde_json::json;

fn own() -> HashSet<String> {
    ["me".to_string(), "me-work".to_string()].into_iter().collect()
}

fn account() -> Account {
    Account { id: "A".into(), label: "Work".into(), username: "me".into() }
}

fn reviewer(login: &str, state: ReviewState) -> MyPrReviewer {
    let changes_requested = state == ReviewState::ChangesRequested;
    MyPrReviewer { login: login.into(), kind: "user".into(), avatar_url: None, is_bot: false, state, changes_requested }
}

/// A PR node with nothing that blocks or approves it.
fn node() -> Value {
    json!({
        "number": 7, "title": "Fix it", "url": "https://github.com/acme/web/pull/7", "isDraft": false,
        "updatedAt": "2026-01-02T00:00:00Z", "headRefOid": "head", "mergeable": "MERGEABLE",
        "reviewDecision": null, "author": { "login": "Me" }, "repository": { "nameWithOwner": "Acme/Web" },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] },
        "reviewRequests": { "nodes": [] }, "latestOpinionatedReviews": { "nodes": [] },
        "reviews": { "nodes": [] }, "comments": { "nodes": [] }, "reviewThreads": { "nodes": [] }
    })
}

fn parsed(node: &Value) -> MyPrItem {
    parse_pr(node, &own(), &account()).unwrap()
}

fn approved_by(login: &str, commit: &str) -> Value {
    json!({ "state": "APPROVED", "commit": { "oid": commit }, "author": { "__typename": "User", "login": login } })
}

#[test]
fn changes_requested_puts_the_pr_in_needs_action_even_with_an_approval() {
    let mut n = node();
    n["latestOpinionatedReviews"]["nodes"] = json!([
        approved_by("alice", "head"),
        { "state": "CHANGES_REQUESTED", "commit": { "oid": "head" }, "author": { "__typename": "User", "login": "bob" } }
    ]);
    n["reviewDecision"] = json!("CHANGES_REQUESTED");
    assert_eq!(parsed(&n).group, MyPrGroup::Action);
}

#[test]
fn each_action_trigger_alone_puts_the_pr_in_needs_action() {
    let approved = [reviewer("alice", ReviewState::Approved)];
    let changes = [reviewer("ai-reviewer[bot]", ReviewState::ChangesRequested)];
    // (reviewers, decision, open threads, ci, mergeable)
    type Case<'a> = (&'a [MyPrReviewer], Option<&'a str>, u32, Option<&'a str>, Option<&'a str>);
    let triggers: [Case<'_>; 6] = [
        (&changes, None, 0, Some("SUCCESS"), Some("MERGEABLE")),
        (&approved, Some("CHANGES_REQUESTED"), 0, Some("SUCCESS"), Some("MERGEABLE")),
        (&approved, Some("APPROVED"), 1, Some("SUCCESS"), Some("MERGEABLE")),
        (&approved, Some("APPROVED"), 0, Some("FAILURE"), Some("MERGEABLE")),
        (&approved, Some("APPROVED"), 0, Some("ERROR"), Some("MERGEABLE")),
        (&approved, Some("APPROVED"), 0, Some("SUCCESS"), Some("CONFLICTING")),
    ];
    for (i, (r, decision, threads, ci, mergeable)) in triggers.into_iter().enumerate() {
        for draft in [false, true] {
            assert_eq!(group(draft, r, decision, threads, ci, mergeable), MyPrGroup::Action, "trigger {i}, draft {draft}");
        }
    }
}

#[test]
fn approved_with_green_or_no_ci_and_mergeable_is_ready() {
    let approved = [reviewer("alice", ReviewState::Approved)];
    assert_eq!(group(false, &approved, Some("APPROVED"), 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Ready);
    assert_eq!(group(false, &approved, Some("APPROVED"), 0, None, Some("MERGEABLE")), MyPrGroup::Ready);
    // GitHub's decision alone is enough (e.g. the approval is older than the window).
    assert_eq!(group(false, &[], Some("APPROVED"), 0, None, Some("MERGEABLE")), MyPrGroup::Ready);
    let mut n = node();
    n["latestOpinionatedReviews"]["nodes"] = json!([approved_by("alice", "head")]);
    n["reviewDecision"] = json!("APPROVED");
    assert_eq!(parsed(&n).group, MyPrGroup::Ready);
}

#[test]
fn a_null_decision_needs_a_fresh_approval_to_be_ready() {
    let fresh = [reviewer("alice", ReviewState::Approved)];
    let stale = [reviewer("alice", ReviewState::ApprovedStale)];
    assert_eq!(group(false, &fresh, None, 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Ready);
    assert_eq!(group(false, &stale, None, 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Waiting);
    // A decision other than APPROVED is not overruled by an approval.
    assert_eq!(group(false, &fresh, Some("REVIEW_REQUIRED"), 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Waiting);
}

#[test]
fn pending_ci_unknown_mergeability_or_only_comments_wait() {
    let approved = [reviewer("alice", ReviewState::Approved)];
    for ci in ["PENDING", "EXPECTED"] {
        assert_eq!(group(false, &approved, Some("APPROVED"), 0, Some(ci), Some("MERGEABLE")), MyPrGroup::Waiting, "{ci}");
    }
    for mergeable in [Some("UNKNOWN"), None] {
        assert_eq!(group(false, &approved, Some("APPROVED"), 0, Some("SUCCESS"), mergeable), MyPrGroup::Waiting);
    }
    let comments = [reviewer("alice", ReviewState::Commented), reviewer("bob", ReviewState::Pending)];
    assert_eq!(group(false, &comments, None, 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Waiting);
    assert_eq!(group(false, &[], None, 0, None, Some("MERGEABLE")), MyPrGroup::Waiting);
}

#[test]
fn a_draft_without_triggers_is_draft() {
    let approved = [reviewer("alice", ReviewState::Approved)];
    assert_eq!(group(true, &approved, Some("APPROVED"), 0, Some("SUCCESS"), Some("MERGEABLE")), MyPrGroup::Draft);
    assert_eq!(group(true, &[], None, 0, Some("PENDING"), None), MyPrGroup::Draft);
    let mut n = node();
    n["isDraft"] = json!(true);
    let item = parsed(&n);
    assert!(item.draft);
    assert_eq!(item.group, MyPrGroup::Draft);
}

#[test]
fn reviewer_states_cover_approved_stale_changes_commented_pending() {
    let mut n = node();
    n["reviewRequests"]["nodes"] = json!([
        { "requestedReviewer": { "__typename": "User", "login": "dan", "avatarUrl": "https://a/dan" } }
    ]);
    n["latestOpinionatedReviews"]["nodes"] = json!([
        approved_by("alice", "head"),
        approved_by("bob", "old"),
        { "state": "CHANGES_REQUESTED", "commit": { "oid": "head" }, "author": { "__typename": "User", "login": "carol" } }
    ]);
    n["reviews"]["nodes"] = json!([
        { "id": "R1", "state": "COMMENTED", "author": { "__typename": "User", "login": "erin" } },
        { "id": "R2", "state": "COMMENTED", "author": { "__typename": "User", "login": "erin" } }
    ]);
    let states: Vec<(String, ReviewState)> = parsed(&n).reviewers.into_iter().map(|r| (r.login, r.state)).collect();
    assert_eq!(
        states,
        vec![
            ("dan".to_string(), ReviewState::Pending),
            ("alice".to_string(), ReviewState::Approved),
            ("bob".to_string(), ReviewState::ApprovedStale),
            ("carol".to_string(), ReviewState::ChangesRequested),
            ("erin".to_string(), ReviewState::Commented),
        ]
    );
    // Head unknown: the approval cannot be called stale.
    n["headRefOid"] = json!(null);
    assert!(parsed(&n).reviewers.iter().all(|r| r.state != ReviewState::ApprovedStale));
}

#[test]
fn a_re_requested_reviewer_is_pending_and_the_author_is_never_listed() {
    let mut n = node();
    n["reviewRequests"]["nodes"] = json!([
        { "requestedReviewer": { "__typename": "User", "login": "alice" } },
        { "requestedReviewer": { "__typename": "User", "login": "ME" } }
    ]);
    n["latestOpinionatedReviews"]["nodes"] = json!([
        approved_by("Alice", "head"),
        { "state": "COMMENTED", "commit": { "oid": "head" }, "author": { "__typename": "User", "login": "me" } }
    ]);
    n["reviews"]["nodes"] = json!([{ "id": "R1", "state": "COMMENTED", "author": { "login": "Me" } }]);
    assert_eq!(parsed(&n).reviewers, vec![reviewer("alice", ReviewState::Pending)]);
    // Another own account reviewing is a reviewer like any other.
    n["latestOpinionatedReviews"]["nodes"] = json!([approved_by("me-work", "head")]);
    let logins: Vec<String> = parsed(&n).reviewers.into_iter().map(|r| r.login).collect();
    assert_eq!(logins, vec!["alice", "me-work"]);
}

#[test]
fn a_team_request_is_pending_with_its_slug() {
    let mut n = node();
    n["reviewRequests"]["nodes"] = json!([
        { "requestedReviewer": { "__typename": "Team", "slug": "core", "combinedSlug": "acme/core", "avatarUrl": "https://a/t" } },
        { "requestedReviewer": { "__typename": "Team", "slug": "legacy", "combinedSlug": null } },
        { "requestedReviewer": { "__typename": "Bot", "login": "copilot[bot]" } },
        { "requestedReviewer": null }
    ]);
    let got: Vec<(String, String, bool, ReviewState)> =
        parsed(&n).reviewers.into_iter().map(|r| (r.login, r.kind, r.is_bot, r.state)).collect();
    assert_eq!(
        got,
        vec![
            ("acme/core".to_string(), "team".to_string(), false, ReviewState::Pending),
            ("legacy".to_string(), "team".to_string(), false, ReviewState::Pending),
            ("copilot[bot]".to_string(), "user".to_string(), true, ReviewState::Pending),
        ]
    );
}

#[test]
fn open_threads_count_only_unresolved_human_threads() {
    let thread = |resolved: bool, author: Value| json!({ "isResolved": resolved, "comments": { "nodes": [{ "author": author }] } });
    let mut n = node();
    n["reviewThreads"]["nodes"] = json!([
        thread(false, json!({ "__typename": "User", "login": "alice" })),
        thread(false, json!(null)),
        thread(true, json!({ "__typename": "User", "login": "bob" })),
        thread(false, json!({ "__typename": "Bot", "login": "coderabbitai" })),
        thread(false, json!({ "__typename": "User", "login": "renovate[bot]" })),
        thread(false, json!({ "__typename": "User", "login": "Me" })),
        thread(false, json!({ "__typename": "User", "login": "me-work" })),
        { "isResolved": null }
    ]);
    let item = parsed(&n);
    assert_eq!(item.open_threads, 2);
    assert_eq!(item.group, MyPrGroup::Action);
    n["reviewThreads"]["nodes"] = json!([thread(true, json!({ "__typename": "User", "login": "alice" }))]);
    assert_eq!(parsed(&n).open_threads, 0);
}

#[test]
fn conflict_only_when_conflicting() {
    let mut n = node();
    for (mergeable, conflict) in [(json!("CONFLICTING"), true), (json!("MERGEABLE"), false), (json!("UNKNOWN"), false), (json!(null), false)] {
        n["mergeable"] = mergeable.clone();
        assert_eq!(parsed(&n).conflict, conflict, "{mergeable}");
    }
}

fn kinds(events: &[MyPrEvent]) -> Vec<(&str, EventKind)> {
    events.iter().map(|e| (e.id.as_str(), e.kind)).collect()
}

#[test]
fn events_keep_reviews_and_comments_and_skip_pending_and_dismissed() {
    let mut n = node();
    let alice = json!({ "__typename": "User", "login": "alice" });
    n["reviews"]["nodes"] = json!([
        { "id": "R1", "state": "APPROVED", "author": alice },
        { "id": "R2", "state": "CHANGES_REQUESTED", "author": alice },
        { "id": "R3", "state": "COMMENTED", "author": alice },
        { "id": "R4", "state": "PENDING", "author": alice },
        { "id": "R5", "state": "DISMISSED", "author": alice },
        { "state": "APPROVED", "author": alice }
    ]);
    n["comments"]["nodes"] = json!([{ "id": "C1", "author": alice }, null]);
    let events = parsed(&n).events;
    assert_eq!(
        kinds(&events),
        vec![
            ("R1", EventKind::Approved),
            ("R2", EventKind::ChangesRequested),
            ("R3", EventKind::Commented),
            ("C1", EventKind::Commented),
        ]
    );
    assert!(events.iter().all(|e| e.person && e.who == "alice"));
}

#[test]
fn events_mark_bots_and_own_accounts_as_not_from_a_person() {
    let mut n = node();
    n["comments"]["nodes"] = json!([
        { "id": "C1", "author": { "__typename": "User", "login": "alice" } },
        { "id": "C2", "author": { "__typename": "Bot", "login": "github-actions" } },
        { "id": "C3", "author": { "__typename": "User", "login": "dependabot[bot]" } },
        { "id": "C4", "author": { "__typename": "User", "login": "Me" } },
        { "id": "C5", "author": { "__typename": "User", "login": "ME-WORK" } },
        { "id": "C6", "author": null }
    ]);
    let events = parsed(&n).events;
    let people: Vec<(&str, bool)> = events.iter().map(|e| (e.id.as_str(), e.person)).collect();
    assert_eq!(people, vec![("C1", true), ("C2", false), ("C3", false), ("C4", false), ("C5", false), ("C6", false)]);
}

#[test]
fn events_are_capped_per_kind() {
    let mut n = node();
    let alice = json!({ "__typename": "User", "login": "alice" });
    let reviews: Vec<Value> = (0..25).map(|i| json!({ "id": format!("R{i}"), "state": "COMMENTED", "author": alice })).collect();
    let comments: Vec<Value> = (0..25).map(|i| json!({ "id": format!("C{i}"), "author": alice })).collect();
    n["reviews"]["nodes"] = json!(reviews);
    n["comments"]["nodes"] = json!(comments);
    let events = parsed(&n).events;
    assert_eq!(events.len(), 2 * EVENT_WINDOW);
    // The newest of each list stay.
    assert_eq!(events.first().unwrap().id, "R5");
    assert_eq!(events[EVENT_WINDOW].id, "C5");
    assert_eq!(events.last().unwrap().id, "C24");
}

/// A partial GraphQL answer (`data.search` + `errors`): null nodes and nulled
/// fields read as unknown, never as a blocker.
#[test]
fn null_fields_are_unknown_and_null_nodes_are_skipped() {
    assert!(parse_pr(&json!(null), &own(), &account()).is_none());
    assert!(parse_pr(&json!({}), &own(), &account()).is_none());
    assert!(parse_pr(&json!({ "number": 1, "repository": null }), &own(), &account()).is_none());
    let n = json!({
        "number": 9, "repository": { "nameWithOwner": "o/r" }, "title": null, "isDraft": null, "mergeable": null,
        "reviewDecision": null, "commits": null, "reviewRequests": null, "latestOpinionatedReviews": null,
        "reviews": null, "comments": null, "reviewThreads": null, "author": null
    });
    let item = parsed(&n);
    assert_eq!(item.key, "o/r#9");
    assert_eq!((item.ci_state, item.review_decision, item.conflict, item.open_threads), (None, None, false, 0));
    assert!(item.reviewers.is_empty() && item.events.is_empty() && !item.draft);
    assert_eq!(item.group, MyPrGroup::Waiting);
    assert_eq!((item.account_id.as_str(), item.account_ids.clone()), ("A", vec!["A".to_string()]));
}

#[test]
fn the_item_json_is_flat_snake_case_without_the_internal_fields() {
    let json = serde_json::to_value(parsed(&node())).unwrap();
    assert_eq!(json["group"], "waiting");
    assert_eq!(json["key"], "acme/web#7");
    assert_eq!((json["owner"].as_str(), json["repo"].as_str()), (Some("Acme"), Some("Web")));
    assert!(json.get("events").is_none() && json.get("account_ids").is_none());
    assert_eq!(serde_json::to_value(ReviewState::ApprovedStale).unwrap(), "approved_stale");
}

/// Bob asked for changes, the user pushed and requested him again: the chip
/// reads Pending, the PR stays in Needs action whether or not branch
/// protection turns it into `reviewDecision = CHANGES_REQUESTED`.
#[test]
fn a_re_requested_reviewer_who_asked_for_changes_keeps_the_pr_in_needs_action() {
    let mut n = node();
    n["reviewRequests"]["nodes"] = json!([{ "requestedReviewer": { "__typename": "User", "login": "bob" } }]);
    n["latestOpinionatedReviews"]["nodes"] = json!([
        { "state": "CHANGES_REQUESTED", "commit": { "oid": "old" }, "author": { "__typename": "User", "login": "Bob" } }
    ]);
    for decision in [json!(null), json!("REVIEW_REQUIRED"), json!("CHANGES_REQUESTED")] {
        n["reviewDecision"] = decision.clone();
        let item = parsed(&n);
        assert_eq!(item.group, MyPrGroup::Action, "decision {decision}");
        let chips: Vec<(String, ReviewState)> = item.reviewers.into_iter().map(|r| (r.login, r.state)).collect();
        assert_eq!(chips, vec![("bob".to_string(), ReviewState::Pending)]);
    }
    // Requested again after approving: nothing blocks.
    n["reviewDecision"] = json!(null);
    n["latestOpinionatedReviews"]["nodes"] = json!([approved_by("bob", "head")]);
    assert_eq!(parsed(&n).group, MyPrGroup::Waiting);
}

/// `reviews` nodes carry no commit: only their comments count, never an
/// approval or a request for changes (e.g. when `latestOpinionatedReviews`
/// is nulled by a partial answer).
#[test]
fn only_comments_are_taken_from_the_reviews_list() {
    let mut n = node();
    n["latestOpinionatedReviews"] = json!(null);
    n["reviews"]["nodes"] = json!([
        { "id": "R1", "state": "APPROVED", "author": { "__typename": "User", "login": "alice" } },
        { "id": "R2", "state": "CHANGES_REQUESTED", "author": { "__typename": "User", "login": "bob" } },
        { "id": "R3", "state": "COMMENTED", "author": { "__typename": "User", "login": "carol" } }
    ]);
    let item = parsed(&n);
    let chips: Vec<(String, ReviewState)> = item.reviewers.into_iter().map(|r| (r.login, r.state)).collect();
    assert_eq!(chips, vec![("carol".to_string(), ReviewState::Commented)]);
    assert_eq!(item.group, MyPrGroup::Waiting);
    // The events still see all three (notifications).
    assert_eq!(item.events.len(), 3);
}

#[test]
fn a_thread_without_a_readable_first_comment_is_not_counted() {
    let mut n = node();
    n["reviewThreads"]["nodes"] = json!([
        { "isResolved": false, "comments": null },
        { "isResolved": false, "comments": { "nodes": [] } },
        { "isResolved": false, "comments": { "nodes": [null] } },
        { "isResolved": false }
    ]);
    let item = parsed(&n);
    assert_eq!(item.open_threads, 0);
    assert_eq!(item.group, MyPrGroup::Waiting);
    // A deleted author on a readable first comment still counts.
    n["reviewThreads"]["nodes"] = json!([{ "isResolved": false, "comments": { "nodes": [{ "author": null }] } }]);
    assert_eq!(parsed(&n).open_threads, 1);
}

/// The query without team fields (token lacking `read:org`) returns a team
/// reviewer as a bare `__typename`.
#[test]
fn a_team_reviewer_without_a_slug_is_left_out() {
    let mut n = node();
    n["reviewRequests"]["nodes"] = json!([
        { "requestedReviewer": { "__typename": "Team" } },
        { "requestedReviewer": { "__typename": "User", "login": "bob" } }
    ]);
    let logins: Vec<String> = parsed(&n).reviewers.into_iter().map(|r| r.login).collect();
    assert_eq!(logins, vec!["bob"]);
}
