//! One GraphQL PR node (`fetch::GQL`) into a [`MyPrItem`]: its group, its
//! reviewers' states, its open threads and the reviews / comments the seen
//! state tracks. Pure; every field is best-effort (missing or null → unknown).

use super::types::{EventKind, MyPrEvent, MyPrGroup, MyPrItem, MyPrReviewer, ReviewState};
use crate::pr_inbox::fetch::{is_bot_author, pr_map_key, Account};
use serde_json::Value;
use std::collections::HashSet;

/// Reviews and comments read per PR, each (the query asks for `last:20`).
pub(super) const EVENT_WINDOW: usize = 20;

fn text<'a>(node: &'a Value, ptr: &str) -> Option<&'a str> {
    node.pointer(ptr).and_then(|s| s.as_str()).filter(|s| !s.is_empty())
}

fn array<'a>(node: &'a Value, ptr: &str) -> impl Iterator<Item = &'a Value> {
    node.pointer(ptr).and_then(|n| n.as_array()).into_iter().flatten()
}

/// The last `EVENT_WINDOW` entries of a connection.
fn window<'a>(node: &'a Value, ptr: &str) -> impl Iterator<Item = &'a Value> {
    let all: Vec<&Value> = array(node, ptr).collect();
    let skip = all.len().saturating_sub(EVENT_WINDOW);
    all.into_iter().skip(skip)
}

/// An `author { __typename login }` object written by a person: not a bot and
/// not one of `own` (lowercased logins). A deleted user (`null`) is not.
fn by_person(author: Option<&Value>, own: &HashSet<String>) -> bool {
    let Some(login) = author.and_then(|a| text(a, "/login")) else { return false };
    let typename = author.and_then(|a| text(a, "/__typename")).unwrap_or("");
    !is_bot_author(typename, login) && !own.contains(&login.to_lowercase())
}

/// The group of a PR; the first rule that matches wins.
pub(super) fn group(
    draft: bool,
    reviewers: &[MyPrReviewer],
    decision: Option<&str>,
    open_threads: u32,
    ci: Option<&str>,
    mergeable: Option<&str>,
) -> MyPrGroup {
    // A bot asking for changes blocks the merge as much as a person does.
    let action = reviewers.iter().any(|r| r.changes_requested)
        || decision == Some("CHANGES_REQUESTED")
        || open_threads > 0
        || matches!(ci, Some("FAILURE" | "ERROR"))
        || mergeable == Some("CONFLICTING");
    if action {
        return MyPrGroup::Action;
    }
    if draft {
        return MyPrGroup::Draft;
    }
    // GitHub's decision first (branch rules decide staleness); without one, a
    // fresh approval.
    let approved = match decision {
        Some("APPROVED") => true,
        None => reviewers.iter().any(|r| r.state == ReviewState::Approved),
        Some(_) => false,
    };
    // GitHub computes `mergeable` lazily: unknown waits for the next round.
    if approved && matches!(ci, None | Some("SUCCESS")) && mergeable == Some("MERGEABLE") {
        MyPrGroup::Ready
    } else {
        MyPrGroup::Waiting
    }
}

/// One entry per reviewer: still requested → Pending; else the latest
/// opinionated review; else a comment-only review (only COMMENTED is taken from
/// `reviews`: its nodes carry no commit, so an approval there cannot be told
/// stale). A requested reviewer whose latest opinionated review asks for
/// changes keeps `changes_requested`. `author` (lowercased login of the PR's
/// author) is never listed.
pub(super) fn reviewers(node: &Value, author: &str) -> Vec<MyPrReviewer> {
    fn listed(out: &[MyPrReviewer], login: &str) -> bool {
        out.iter().any(|r| r.login.eq_ignore_ascii_case(login))
    }
    let mut out: Vec<MyPrReviewer> = Vec::new();
    for req in array(node, "/reviewRequests/nodes") {
        let Some(r) = req.get("requestedReviewer").filter(|v| v.is_object()) else { continue };
        let typename = text(r, "/__typename").unwrap_or("");
        let (login, kind) = match typename {
            "Team" | "EnterpriseTeam" => match text(r, "/combinedSlug").or_else(|| text(r, "/slug")) {
                Some(slug) => (slug, "team"),
                None => continue,
            },
            _ => match text(r, "/login") {
                Some(login) => (login, "user"),
                None => continue,
            },
        };
        if (kind == "user" && login.eq_ignore_ascii_case(author)) || listed(&out, login) {
            continue;
        }
        out.push(MyPrReviewer {
            login: login.to_string(),
            kind: kind.to_string(),
            avatar_url: text(r, "/avatarUrl").map(str::to_string),
            is_bot: kind == "user" && is_bot_author(typename, login),
            state: ReviewState::Pending,
            changes_requested: false,
        });
    }
    let head = text(node, "/headRefOid");
    let opinions = array(node, "/latestOpinionatedReviews/nodes").map(|r| (r, true));
    let comments = array(node, "/reviews/nodes").filter(|r| text(r, "/state") == Some("COMMENTED")).map(|r| (r, false));
    for (review, opinionated) in opinions.chain(comments) {
        let Some(login) = text(review, "/author/login") else { continue };
        if login.eq_ignore_ascii_case(author) {
            continue;
        }
        let asks_changes = opinionated && text(review, "/state") == Some("CHANGES_REQUESTED");
        if let Some(known) = out.iter_mut().find(|r| r.login.eq_ignore_ascii_case(login)) {
            // Requested again (Pending): the chip stays, the request for changes too.
            known.changes_requested |= asks_changes;
            continue;
        }
        let state = match text(review, "/state") {
            Some("APPROVED") => match (text(review, "/commit/oid"), head) {
                (Some(reviewed), Some(head)) if reviewed != head => ReviewState::ApprovedStale,
                _ => ReviewState::Approved,
            },
            Some("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
            Some("COMMENTED") => ReviewState::Commented,
            _ => continue,
        };
        out.push(MyPrReviewer {
            login: login.to_string(),
            kind: "user".to_string(),
            avatar_url: text(review, "/author/avatarUrl").map(str::to_string),
            is_bot: is_bot_author(text(review, "/author/__typename").unwrap_or(""), login),
            state,
            changes_requested: asks_changes,
        });
    }
    out
}

/// Unresolved threads whose first comment is by a person (a deleted user
/// counts); outdated ones count too, as on GitHub. A thread whose first comment
/// is unknown (nulled by a partial answer) is not counted.
pub(super) fn open_threads(node: &Value, own: &HashSet<String>) -> u32 {
    let count = array(node, "/reviewThreads/nodes")
        .filter(|t| t.get("isResolved").and_then(|b| b.as_bool()) == Some(false))
        .filter(|t| match t.pointer("/comments/nodes/0").filter(|c| c.is_object()) {
            None => false,
            Some(first) => match first.get("author").filter(|a| a.is_object()) {
                Some(author) => by_person(Some(author), own),
                None => true,
            },
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The reviews (approve / changes / comment) and issue comments the seen state
/// tracks, at most [`EVENT_WINDOW`] of each.
pub(super) fn events(node: &Value, own: &HashSet<String>) -> Vec<MyPrEvent> {
    let event = |n: &Value, kind: EventKind| {
        let id = text(n, "/id")?;
        Some(MyPrEvent {
            id: id.to_string(),
            kind,
            who: text(n, "/author/login").unwrap_or("").to_string(),
            person: by_person(n.get("author"), own),
        })
    };
    let reviews = window(node, "/reviews/nodes").filter_map(|r| {
        let kind = match text(r, "/state") {
            Some("APPROVED") => EventKind::Approved,
            Some("CHANGES_REQUESTED") => EventKind::ChangesRequested,
            Some("COMMENTED") => EventKind::Commented,
            // PENDING (not submitted) and DISMISSED say nothing new.
            _ => return None,
        };
        event(r, kind)
    });
    let comments = window(node, "/comments/nodes").filter_map(|c| event(c, EventKind::Commented));
    reviews.chain(comments).collect()
}

/// A search node into an item of `account`; None for a node that is not a PR
/// (no number or repository). `own` = the user's logins, lowercased.
pub(super) fn parse_pr(node: &Value, own: &HashSet<String>, account: &Account) -> Option<MyPrItem> {
    let number = node.get("number").and_then(|n| n.as_u64())?;
    let (owner, repo) = text(node, "/repository/nameWithOwner")?.split_once('/')?;
    let author = text(node, "/author/login").unwrap_or(account.username.as_str()).to_lowercase();
    let reviewers = reviewers(node, &author);
    let open_threads = open_threads(node, own);
    let draft = node.get("isDraft").and_then(|b| b.as_bool()).unwrap_or(false);
    let decision = text(node, "/reviewDecision");
    let ci = text(node, "/commits/nodes/0/commit/statusCheckRollup/state");
    let mergeable = text(node, "/mergeable");
    Some(MyPrItem {
        key: pr_map_key(owner, repo, number),
        account_id: account.id.clone(),
        account_label: account.label.clone(),
        owner: owner.to_string(),
        repo: repo.to_string(),
        number,
        title: text(node, "/title").unwrap_or("").to_string(),
        html_url: text(node, "/url").unwrap_or("").to_string(),
        draft,
        updated_at: text(node, "/updatedAt").unwrap_or("").to_string(),
        group: group(draft, &reviewers, decision, open_threads, ci, mergeable),
        review_decision: decision.map(str::to_string),
        ci_state: ci.map(str::to_string),
        conflict: mergeable == Some("CONFLICTING"),
        reviewers,
        open_threads,
        account_ids: vec![account.id.clone()],
        events: events(node, own),
    })
}

#[cfg(test)]
#[path = "classify_tests.rs"]
mod tests;
