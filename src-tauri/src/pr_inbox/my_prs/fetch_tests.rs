use super::*;
use crate::pr_inbox::fetch::tests::{client, graphql_by_query, graphql_node_count, scope_error, serve};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn own() -> HashSet<String> {
    ["me".to_string()].into_iter().collect()
}

fn account(id: &str) -> Account {
    Account { id: id.into(), label: format!("{id} label"), username: "me".into() }
}

/// An open PR `acme/web#number` with nothing blocking it.
fn pr_node(number: u64, updated_at: &str) -> Value {
    json!({
        "number": number, "title": format!("PR {number}"), "url": format!("https://github.com/acme/web/pull/{number}"),
        "isDraft": false, "updatedAt": updated_at, "headRefOid": "head", "mergeable": "MERGEABLE",
        "reviewDecision": null, "author": { "login": "me" }, "repository": { "nameWithOwner": "acme/web" },
        "commits": { "nodes": [] }, "reviewRequests": { "nodes": [] }, "latestOpinionatedReviews": { "nodes": [] },
        "reviews": { "nodes": [] }, "comments": { "nodes": [] }, "reviewThreads": { "nodes": [] }
    })
}

/// A GraphQL answer listing `numbers`, with a next page when `next`.
fn page_json(numbers: &[u64], next: bool) -> Value {
    let nodes: Vec<Value> = numbers.iter().map(|n| pr_node(*n, "2026-01-01T00:00:00Z")).collect();
    let cursor = if next { json!(format!("after-{}", numbers.last().copied().unwrap_or(0))) } else { json!(null) };
    json!({ "data": { "search": { "pageInfo": { "hasNextPage": next, "endCursor": cursor }, "nodes": nodes } } })
}

fn ok(body: Value) -> Response {
    axum::Json(body).into_response()
}

fn boom() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "message": "boom" }))).into_response()
}

/// A fake `/graphql` answering the n-th call (0-based) with `answer(n)`.
async fn fake<A>(answer: A) -> (String, Arc<AtomicUsize>)
where
    A: Fn(usize) -> Response + Clone + Send + Sync + 'static,
{
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let router = axum::Router::new().route(
        "/graphql",
        post(move || {
            let (counted, answer) = (counted.clone(), answer.clone());
            async move { answer(counted.fetch_add(1, Ordering::SeqCst)) }
        }),
    );
    (serve(router).await, calls)
}

async fn fetch(origin: &str) -> AccountOutcome {
    fetch_account(&client(origin), &account("A"), &own(), Duration::ZERO, &ReducedQuery::new()).await
}

fn numbers(outcome: &AccountOutcome) -> Vec<u64> {
    match outcome {
        AccountOutcome::Fetched { items, .. } => items.iter().map(|i| i.number).collect(),
        other => panic!("not fetched: {other:?}"),
    }
}

fn failure(outcome: AccountOutcome) -> PrInboxAccountError {
    match outcome {
        AccountOutcome::Failed(e) => e,
        other => panic!("not failed: {other:?}"),
    }
}

/// GitHub refuses a call over 500,000 nodes; one page of 100 PRs stays far under.
#[test]
fn the_my_prs_query_stays_within_the_graphql_node_limit() {
    assert!(GQL.contains("search(type:ISSUE, query:$q, first:100,"), "page size stays 100");
    assert_eq!(graphql_node_count(GQL), 12_200);
    assert!(graphql_node_count(GQL) <= 500_000);
}

#[test]
fn the_my_prs_query_without_team_fields_drops_only_the_team_fragments() {
    assert!(GQL.contains(gql_scopes::TEAM_FIELDS));
    assert!(!GQL_NO_TEAMS.contains("slug"));
    assert!(GQL_NO_TEAMS.contains("... on User{ login avatarUrl }"));
    assert_eq!(graphql_node_count(&GQL_NO_TEAMS), 12_200);
}

#[test]
fn the_search_asks_for_open_unarchived_prs_authored_by_me() {
    assert_eq!(QUERY, "is:open is:pr author:@me archived:false sort:updated-desc");
}

#[tokio::test]
async fn paging_stops_after_five_pages_without_failing() {
    let mut cursors: Vec<Option<String>> = Vec::new();
    let nodes = paged(
        |cursor| {
            cursors.push(cursor);
            let n = cursors.len() as u64;
            std::future::ready(Ok(page_json(&[n], true)))
        },
        Duration::ZERO,
    )
    .await
    .unwrap();
    assert_eq!(nodes.len(), MAX_PAGES);
    assert_eq!(cursors.len(), 5);
    let expected: Vec<Option<String>> =
        [None, Some("after-1"), Some("after-2"), Some("after-3"), Some("after-4")].iter().map(|c| c.map(str::to_string)).collect();
    assert_eq!(cursors, expected);
}

#[tokio::test]
async fn a_page_failing_twice_is_retried_to_success() {
    let (origin, calls) = fake(|n| if n < 2 { boom() } else { ok(page_json(&[4], false)) }).await;
    assert_eq!(numbers(&fetch(&origin).await), vec![4]);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_page_failing_three_times_fails_the_account() {
    let (origin, calls) = fake(|_| boom()).await;
    let error = failure(fetch(&origin).await);
    assert_eq!((error.account_id.as_str(), error.account_label.as_str()), ("A", "A label"));
    assert!(!error.message.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

/// Page 1 answers, page 2 never does: the account fails instead of listing half.
#[tokio::test]
async fn a_later_page_failure_fails_the_account() {
    let (origin, calls) = fake(|n| if n == 0 { ok(page_json(&[1], true)) } else { boom() }).await;
    failure(fetch(&origin).await);
    assert_eq!(calls.load(Ordering::SeqCst), 1 + 3);
}

/// A bad token: GitHub answers `errors` without `data.search`.
#[tokio::test]
async fn an_answer_without_search_data_fails_the_account() {
    let (origin, calls) = fake(|_| ok(json!({ "data": null, "errors": [{ "message": "Bad credentials" }] }))).await;
    assert_eq!(failure(fetch(&origin).await).message, "Bad credentials");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

/// A token without access to one repo: `data.search` plus `errors`, a null
/// node and a nulled field. The readable PRs list; nothing fails.
#[tokio::test]
async fn a_partial_answer_lists_the_readable_prs() {
    let mut body = page_json(&[1, 2], false);
    body["data"]["search"]["nodes"].as_array_mut().unwrap().insert(1, json!(null));
    body["data"]["search"]["nodes"][2]["mergeable"] = json!(null);
    body["errors"] = json!([{ "message": "Resource not accessible by integration", "path": ["search", "nodes", 1] }]);
    let (origin, _) = fake(move |_| ok(body.clone())).await;
    let outcome = fetch(&origin).await;
    assert_eq!(numbers(&outcome), vec![1, 2]);
    let AccountOutcome::Fetched { items, .. } = outcome else { unreachable!() };
    assert!(!items[1].conflict);
    assert_eq!(items[1].group, super::super::types::MyPrGroup::Waiting);
}

fn fetched(id: &str, prs: &[(u64, &str)]) -> AccountOutcome {
    let items = prs
        .iter()
        .filter_map(|(n, updated)| parse_pr(&pr_node(*n, updated), &own(), &account(id)))
        .collect();
    AccountOutcome::Fetched { id: id.into(), items }
}

/// A2 is the same login as A configured twice; C fails; D has no PAT.
#[test]
fn merge_lists_every_account_once_per_pr_in_account_order() {
    let failed = AccountOutcome::Failed(PrInboxAccountError {
        account_id: "C".into(),
        account_label: "Old".into(),
        message: "offline".into(),
    });
    let r = merge(vec![
        fetched("A", &[(1, "2026-01-01"), (2, "2026-01-03")]),
        fetched("A2", &[(1, "2026-01-01"), (2, "2026-01-03")]),
        failed,
        AccountOutcome::Skipped,
        fetched("B", &[(3, "2026-01-02")]),
    ]);
    let numbers: Vec<u64> = r.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, vec![2, 3, 1], "one row per PR, newest first");
    assert_eq!(r.items[2].account_id, "A");
    assert_eq!(r.items[2].account_ids, vec!["A", "A2"]);
    assert_eq!(r.items[1].account_ids, vec!["B"]);
    assert_eq!(r.fetched_accounts, vec!["A", "A2", "B"]);
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.errors[0].account_id, "C");
}

/// Merged or closed: the search (`is:open`) stops returning it, so the next
/// round simply has no row for it.
#[tokio::test]
async fn a_closed_pr_is_simply_not_listed() {
    let (origin, _) = fake(|n| ok(page_json(if n == 0 { &[1, 2][..] } else { &[1][..] }, false))).await;
    assert_eq!(numbers(&fetch(&origin).await), vec![1, 2]);
    let r = merge(vec![fetch(&origin).await]);
    let listed: Vec<&str> = r.items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(listed, vec!["acme/web#1"]);
    assert_eq!(r.fetched_accounts, vec!["A"]);
}

/// A fake GitHub refusing team slugs (no `read:org`) and listing PRs 1 and 2
/// to the query without them; returns the outcome and the queries sent.
async fn fetch_without_org_read(reduced: &ReducedQuery) -> (AccountOutcome, Vec<String>) {
    let (graphql, sent) = graphql_by_query(scope_error(), page_json(&[1, 2], false));
    let origin = serve(axum::Router::new().route("/graphql", graphql)).await;
    let outcome = fetch_account(&client(&origin), &account("A"), &own(), Duration::ZERO, reduced).await;
    let sent = sent.lock().unwrap().clone();
    (outcome, sent)
}

#[tokio::test]
async fn a_scope_error_switches_to_the_query_without_team_fields() {
    let reduced = ReducedQuery::new();
    let (outcome, sent) = fetch_without_org_read(&reduced).await;
    assert_eq!(numbers(&outcome), vec![1, 2]);
    assert_eq!(sent.len(), 2, "one refused call, not three");
    assert!(sent[0].contains("slug") && !sent[1].contains("slug"));
    assert!(reduced.needs("A"));
}

#[tokio::test]
async fn an_account_known_to_lack_scopes_skips_the_full_query() {
    let reduced = ReducedQuery::new();
    reduced.mark("A");
    let (outcome, sent) = fetch_without_org_read(&reduced).await;
    assert_eq!(numbers(&outcome), vec![1, 2]);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].contains("slug"));
}

#[tokio::test]
async fn stored_scopes_without_org_read_skip_the_full_my_prs_query() {
    let reduced = ReducedQuery::new();
    gql_scopes::seed_from_stored_scopes(&reduced, "A", "project, repo, workflow");
    let (outcome, sent) = fetch_without_org_read(&reduced).await;
    assert_eq!(numbers(&outcome), vec![1, 2]);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].contains("slug"));
}

#[tokio::test]
async fn a_forgotten_account_tries_the_full_query_again() {
    let reduced = ReducedQuery::new();
    reduced.mark("A");
    reduced.forget("A");
    let (_, sent) = fetch_without_org_read(&reduced).await;
    assert!(sent[0].contains("slug"));
}

/// The query without team fields is refused too: the account fails with
/// GitHub's message instead of looping.
#[tokio::test]
async fn a_scope_error_on_the_reduced_query_fails_the_account() {
    let (graphql, sent) = graphql_by_query(scope_error(), scope_error());
    let origin = serve(axum::Router::new().route("/graphql", graphql)).await;
    let outcome = fetch_account(&client(&origin), &account("A"), &own(), Duration::ZERO, &ReducedQuery::new()).await;
    assert!(failure(outcome).message.contains("required scopes"));
    assert_eq!(sent.lock().unwrap().len(), 2);
}
