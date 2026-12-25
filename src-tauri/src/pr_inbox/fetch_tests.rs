use super::*;
use axum::http::{HeaderMap as AxumHeaders, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn is_bot_author_detects_bot_type_and_login_suffix() {
    assert!(is_bot_author("Bot", "dependabot[bot]"));
    assert!(is_bot_author("Bot", "some-app"));
    assert!(is_bot_author("bot", "x"));
    assert!(is_bot_author("User", "renovate[bot]"));
    assert!(is_bot_author("User", "Renovate[BOT]"));
    assert!(!is_bot_author("User", "octocat"));
    assert!(!is_bot_author("User", "robot"));
    assert!(!is_bot_author("Organization", "bot-lovers"));
}

fn user_json(login: &str, user_type: &str) -> serde_json::Value {
    serde_json::json!({
        "login": login, "id": 1, "node_id": "n",
        "avatar_url": "https://avatars.githubusercontent.com/u/1",
        "gravatar_id": "", "url": "https://api.github.com/users/x",
        "html_url": "https://github.com/x", "followers_url": "https://api.github.com/x",
        "following_url": "https://api.github.com/x", "gists_url": "https://api.github.com/x",
        "starred_url": "https://api.github.com/x", "subscriptions_url": "https://api.github.com/x",
        "organizations_url": "https://api.github.com/x", "repos_url": "https://api.github.com/x",
        "events_url": "https://api.github.com/x", "received_events_url": "https://api.github.com/x",
        "type": user_type, "site_admin": false
    })
}

/// A `/search/issues` hit for PR `owner/repo#number`.
fn issue_json(owner: &str, repo: &str, number: u64, login: &str, user_type: &str) -> serde_json::Value {
    serde_json::json!({
        "id": number, "node_id": "n", "url": format!("https://api.github.com/repos/{owner}/{repo}/issues/{number}"),
        "repository_url": format!("https://api.github.com/repos/{owner}/{repo}"),
        "labels_url": "https://api.github.com/x", "comments_url": "https://api.github.com/x",
        "events_url": "https://api.github.com/x", "html_url": format!("https://github.com/{owner}/{repo}/pull/{number}"),
        "number": number, "state": "open", "title": format!("PR {number}"), "body": null,
        "user": user_json(login, user_type), "labels": [], "assignees": [], "author_association": "NONE",
        "locked": false, "comments": 0,
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-02T00:00:00Z",
        "draft": false
    })
}

#[test]
fn search_pr_item_reads_draft_next_to_issue() {
    let mut item = issue_json("a", "b", 1, "dependabot[bot]", "Bot");
    item["draft"] = serde_json::json!(true);
    let parsed: SearchPrItem = serde_json::from_value(item.clone()).unwrap();
    assert!(parsed.draft);
    assert_eq!(parsed.issue.user.r#type, "Bot");

    // Older responses / plain issues omit `draft` — default to false.
    item.as_object_mut().unwrap().remove("draft");
    let parsed: SearchPrItem = serde_json::from_value(item).unwrap();
    assert!(!parsed.draft);
    let hit = parsed.into_hit().unwrap();
    assert_eq!((hit.owner.as_str(), hit.repo.as_str(), hit.number), ("a", "b", 1));
    assert!(hit.author_is_bot);
}

#[test]
fn parse_review_requests_page_maps_users_and_teams() {
    let resp = serde_json::json!({ "data": { "search": {
        "pageInfo": { "hasNextPage": true, "endCursor": "Y3Vyc29y" },
        "nodes": [
            { "number": 7, "headRefOid": "abc123", "repository": { "nameWithOwner": "Acme/Web" },
              "reviewRequests": { "nodes": [
                  { "requestedReviewer": { "__typename": "User", "login": "Me", "avatarUrl": "https://a/me" } },
                  { "requestedReviewer": { "__typename": "User", "login": "bob", "avatarUrl": "https://a/bob" } },
                  { "requestedReviewer": { "__typename": "Team", "slug": "core", "combinedSlug": "acme/core", "avatarUrl": null } },
                  { "requestedReviewer": { "__typename": "EnterpriseTeam", "slug": "sec", "combinedSlug": "ent/sec" } },
                  { "requestedReviewer": { "__typename": "Team", "slug": "legacy" } },
                  { "requestedReviewer": null }
              ] } },
            // No `headRefOid` (an older shape): head unknown.
            { "number": 8, "repository": { "nameWithOwner": "Acme/Web" }, "reviewRequests": { "nodes": [] } },
            // Non-PR hits come back as empty objects — skipped.
            {}
        ]
    } } });
    let own: HashSet<String> = ["me".to_string()].into_iter().collect();
    let (map, cursor) = parse_review_requests_page(&resp, &own).unwrap();
    assert_eq!(cursor.as_deref(), Some("Y3Vyc29y"));
    assert_eq!(map.len(), 2);
    assert_eq!(map[&pr_map_key("acme", "web", 7)].head_sha.as_deref(), Some("abc123"));
    assert_eq!(map[&pr_map_key("acme", "web", 8)].head_sha, None);
    let reviewers = &map[&pr_map_key("acme", "web", 7)].reviewers;
    let names: Vec<(&str, &str)> = reviewers.iter().map(|r| (r.login_or_slug.as_str(), r.kind.as_str())).collect();
    assert_eq!(names, vec![("bob", "user"), ("acme/core", "team"), ("ent/sec", "team"), ("legacy", "team")]);
    assert_eq!(reviewers[0].avatar_url.as_deref(), Some("https://a/bob"));
    assert_eq!(reviewers[1].avatar_url, None);
}

#[test]
fn parse_review_requests_page_last_page_and_errors() {
    let own = HashSet::new();
    let last = serde_json::json!({ "data": { "search": {
        "pageInfo": { "hasNextPage": false, "endCursor": "Zm9v" }, "nodes": []
    } } });
    let (map, cursor) = parse_review_requests_page(&last, &own).unwrap();
    assert!(map.is_empty());
    assert_eq!(cursor, None);

    let failed = serde_json::json!({ "data": null, "errors": [{ "message": "rate limited" }] });
    assert_eq!(parse_review_requests_page(&failed, &own).unwrap_err(), "rate limited");
}

#[test]
fn parse_review_requests_page_fills_the_stats() {
    let resp = serde_json::json!({ "data": { "search": {
        "pageInfo": { "hasNextPage": false, "endCursor": null },
        "nodes": [{
            "number": 7, "headRefOid": "abc", "repository": { "nameWithOwner": "o/r" },
            "additions": 120, "deletions": 30, "changedFiles": 4, "reviewDecision": "APPROVED",
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] },
            "timelineItems": { "nodes": [
                { "createdAt": "2026-01-01T00:00:00Z", "requestedReviewer": { "login": "B" } }
            ] },
            "latestReviews": { "nodes": [
                { "state": "APPROVED", "submittedAt": "2026-01-02T00:00:00Z", "author": { "login": "A" } }
            ] },
            "reviewRequests": { "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "B" } }] }
        }]
    } } });
    let own: HashSet<String> = ["a".to_string(), "b".to_string()].into_iter().collect();
    let (map, _) = parse_review_requests_page(&resp, &own).unwrap();
    let info = &map[&pr_map_key("o", "r", 7)];
    assert!(info.reviewers.is_empty(), "own logins are still dropped from the reviewers");
    assert_eq!(
        info.stats,
        PrStats {
            additions: Some(120),
            deletions: Some(30),
            changed_files: Some(4),
            review_decision: Some("APPROVED".into()),
            ci_state: Some("SUCCESS".into()),
            review_requested_at: Some("2026-01-01T00:00:00Z".into()),
            reviewed_elsewhere_by: Some("A".into()),
        }
    );
}

/// A token that cannot read checks: GitHub answers the search with the field
/// nulled plus `errors`. The page still parses.
#[test]
fn a_partial_graphql_answer_still_parses_with_the_field_empty() {
    let resp = serde_json::json!({
        "data": { "search": {
            "pageInfo": { "hasNextPage": false },
            "nodes": [{
                "number": 3, "headRefOid": "def", "repository": { "nameWithOwner": "o/r" },
                "additions": 1, "deletions": 2, "changedFiles": 3,
                "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] },
                "reviewRequests": { "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "bob" } }] }
            }]
        } },
        "errors": [{ "message": "Resource not accessible by personal access token", "path": ["search"] }]
    });
    let (map, cursor) = parse_review_requests_page(&resp, &HashSet::new()).unwrap();
    assert_eq!(cursor, None);
    let info = &map[&pr_map_key("o", "r", 3)];
    assert_eq!(info.head_sha.as_deref(), Some("def"));
    assert_eq!(info.reviewers, vec![reviewer("bob")]);
    assert_eq!((info.stats.additions, info.stats.changed_files), (Some(1), Some(3)));
    assert_eq!((info.stats.ci_state.as_deref(), info.stats.review_decision.as_deref()), (None, None));
}

/// The item JSON stays flat: no nested `stats` object for the FE to unwrap.
#[test]
fn stats_serialize_flat_on_the_item() {
    let mut item = crate::pr_inbox::seen::tests::pr("o", "r", 1, &["A"]);
    item.stats.ci_state = Some("PENDING".into());
    let json = serde_json::to_value(&item).unwrap();
    assert!(json.get("stats").is_none());
    assert_eq!(json["ci_state"], "PENDING");
    for key in ["additions", "deletions", "changed_files", "review_decision", "review_requested_at", "reviewed_elsewhere_by"] {
        assert!(json[key].is_null(), "{key}");
    }
}

/// GitHub's node count for a GraphQL query: every `first:N` / `last:N`
/// connection adds N times the sizes of the connections it sits in.
pub(crate) fn graphql_node_count(query: &str) -> u64 {
    let mut scale: Vec<u64> = vec![1];
    let mut next: Option<u64> = None;
    let mut total = 0;
    for (i, c) in query.char_indices() {
        match c {
            '{' => {
                let outer = *scale.last().unwrap();
                scale.push(outer * next.take().unwrap_or(1));
            }
            '}' => {
                scale.pop();
            }
            ':' if query[..i].ends_with("first") || query[..i].ends_with("last") => {
                let size: u64 = query[i + 1..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
                total += scale.last().unwrap() * size;
                next = Some(size);
            }
            _ => {}
        }
    }
    total
}

/// GitHub refuses a call over 500,000 nodes; the inbox query must stay one
/// call of 100 PRs per page well under it.
#[test]
fn the_inbox_query_stays_within_the_graphql_node_limit() {
    const NODE_LIMIT: u64 = 500_000;
    assert!(GQL.contains("search(type:ISSUE, query:$q, first:100,"), "page size stays 100");
    assert_eq!(graphql_node_count(GQL), 6_200);
    assert!(graphql_node_count(GQL) <= NODE_LIMIT);
    // The guard counts nesting: a connection inside a connection multiplies.
    let nested = "{ search(first:100){ nodes{ ... on PullRequest{ commits(first:100){ nodes{ commit{ \
                  files(first:100){ nodes{ path } } } } } } } } }";
    assert_eq!(graphql_node_count(nested), 100 + 10_000 + 1_000_000);
    assert!(graphql_node_count(nested) > NODE_LIMIT);
}

#[test]
fn search_route_form_encodes_the_query() {
    assert_eq!(
        search_route(),
        "/search/issues?q=is%3Aopen+is%3Apr+user-review-requested%3A%40me+archived%3Afalse&per_page=100"
    );
}

// --- Parallel accounts and merge ------------------------------------------

#[tokio::test]
async fn at_most_four_accounts_in_flight_results_in_input_order() {
    let in_flight = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let (in_flight, peak) = (&in_flight, &peak);
    let accounts: Vec<(usize, u64)> = [30, 10, 50, 20, 40, 5].into_iter().enumerate().collect();
    let got = fetch_accounts(accounts, move |(i, ms)| async move {
        let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        in_flight.fetch_sub(1, Ordering::SeqCst);
        i
    })
    .await;
    assert_eq!(got, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(peak.load(Ordering::SeqCst), MAX_IN_FLIGHT);
}

fn hit(number: u64, updated_at: &str) -> SearchHit {
    SearchHit {
        owner: "o".into(),
        repo: "r".into(),
        number,
        title: format!("PR {number}"),
        html_url: String::new(),
        author_login: "alice".into(),
        author_avatar_url: None,
        author_is_bot: false,
        draft: false,
        labels: Vec::new(),
        updated_at: updated_at.into(),
    }
}

fn reviewer(login: &str) -> PrRequestedReviewer {
    PrRequestedReviewer { login_or_slug: login.into(), kind: "user".into(), avatar_url: None }
}

fn graph(login: &str, head_sha: &str) -> HashMap<String, PrGraphInfo> {
    let stats = PrStats { additions: Some(login.len() as u64), ..Default::default() };
    let info = PrGraphInfo { reviewers: vec![reviewer(login)], head_sha: Some(head_sha.into()), stats };
    HashMap::from([(pr_map_key("o", "r", 1), info)])
}

fn outcome(id: &str) -> AccountOutcome {
    match id {
        "A" => AccountOutcome::Fetched {
            id: "A".into(),
            label: "Work".into(),
            hits: vec![hit(1, "2026-01-01"), hit(2, "2026-01-03")],
            graph: graph("bob", "sha-a"),
        },
        "B" => AccountOutcome::Fetched {
            id: "B".into(),
            label: "Home".into(),
            hits: vec![hit(1, "2026-01-01"), hit(3, "2026-01-02")],
            graph: graph("carol", "sha-b"),
        },
        "C" => AccountOutcome::Failed(PrInboxAccountError {
            account_id: "C".into(),
            account_label: "Old".into(),
            message: "offline".into(),
        }),
        _ => AccountOutcome::Skipped,
    }
}

/// B answers first; the PR both were asked about still belongs to A.
#[tokio::test]
async fn merge_keeps_account_order_whoever_finishes_first() {
    let accounts = vec![("A", 40u64), ("B", 0), ("C", 0), ("D", 0)];
    let outcomes = fetch_accounts(accounts, |(id, ms)| async move {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        outcome(id)
    })
    .await;
    let r = merge(outcomes);
    let numbers: Vec<u64> = r.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, vec![2, 3, 1], "newest update first");
    let shared = &r.items[2];
    assert_eq!(shared.account_id, "A");
    let accounts: Vec<&str> = shared.reviewer_accounts.iter().map(|a| a.account_id.as_str()).collect();
    assert_eq!(accounts, vec!["A", "B"]);
    assert_eq!(shared.requested_reviewers, vec![reviewer("bob")]);
    assert_eq!(shared.head_sha.as_deref(), Some("sha-a"), "the first account's GraphQL answer wins");
    assert_eq!(shared.stats.additions, Some(3), "stats come with it (bob, not carol)");
    assert_eq!(r.items[0].head_sha, None, "no GraphQL answer for #2");
    assert_eq!(r.fetched_accounts, vec!["A", "B"]);
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.errors[0].account_id, "C");
    assert!(r.items.iter().all(|i| !i.mapped && i.existing_run_id.is_none()));
}

// --- Fake GitHub ------------------------------------------------------------

/// Serves `router` on a fresh loopback port and returns its origin.
pub(crate) async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://127.0.0.1:{port}")
}

pub(crate) fn client(origin: &str) -> Octocrab {
    Octocrab::builder().base_uri(origin).unwrap().personal_token("ghp_test".to_string()).build().unwrap()
}

fn account() -> Account {
    Account { id: "A".into(), label: "Work".into(), username: "me".into() }
}

fn search_body(numbers: &[u64]) -> serde_json::Value {
    let items: Vec<serde_json::Value> = numbers.iter().map(|n| issue_json("acme", "web", *n, "alice", "User")).collect();
    serde_json::json!({ "total_count": items.len(), "incomplete_results": false, "items": items })
}

fn no_reviewers() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({ "data": { "search": { "pageInfo": { "hasNextPage": false }, "nodes": [] } } }))
}

fn server_error() -> axum::response::Response {
    (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(serde_json::json!({ "message": "boom" }))).into_response()
}

async fn round(origin: &str, etags: &EtagStore) -> AccountOutcome {
    fetch_with_client(&client(origin), &account(), &HashSet::new(), etags, &ReducedQuery::new()).await
}

fn hit_numbers(outcome: &AccountOutcome) -> Vec<u64> {
    match outcome {
        AccountOutcome::Fetched { hits, .. } => hits.iter().map(|h| h.number).collect(),
        other => panic!("not fetched: {other:?}"),
    }
}

/// The search answers only once the GraphQL request has arrived (or after 2 s):
/// it sees it only when both run at the same time.
#[tokio::test]
async fn search_and_reviewers_run_at_the_same_time() {
    let graphql_arrived = Arc::new(tokio::sync::Notify::new());
    let overlapped = Arc::new(AtomicBool::new(false));
    let (arrived, seen) = (graphql_arrived.clone(), overlapped.clone());
    let router = axum::Router::new()
        .route(
            "/search/issues",
            get(move || {
                let (arrived, seen) = (arrived.clone(), seen.clone());
                async move {
                    let met = tokio::time::timeout(Duration::from_secs(2), arrived.notified()).await.is_ok();
                    seen.store(met, Ordering::SeqCst);
                    axum::Json(search_body(&[7]))
                }
            }),
        )
        .route(
            "/graphql",
            post(move || {
                let arrived = graphql_arrived.clone();
                async move {
                    arrived.notify_one();
                    no_reviewers()
                }
            }),
        );
    let origin = serve(router).await;
    let outcome = round(&origin, &EtagStore::default()).await;
    assert!(overlapped.load(Ordering::SeqCst), "GraphQL did not start before the search answered");
    assert_eq!(hit_numbers(&outcome), vec![7]);
}

/// Search answers 500 `failures` times, then 200; returns (origin, calls).
async fn flaky_search(failures: usize) -> (String, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let router = axum::Router::new()
        .route(
            "/search/issues",
            get(move || {
                let counted = counted.clone();
                async move {
                    if counted.fetch_add(1, Ordering::SeqCst) < failures {
                        server_error()
                    } else {
                        axum::Json(search_body(&[3])).into_response()
                    }
                }
            }),
        )
        .route("/graphql", post(|| async { no_reviewers() }));
    (serve(router).await, calls)
}

#[tokio::test]
async fn a_search_failing_twice_is_retried_to_success() {
    let (origin, calls) = flaky_search(2).await;
    let outcome = round(&origin, &EtagStore::default()).await;
    assert_eq!(hit_numbers(&outcome), vec![3]);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_search_failing_three_times_reports_the_account() {
    let (origin, calls) = flaky_search(usize::MAX).await;
    let outcome = round(&origin, &EtagStore::default()).await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let r = merge(vec![outcome]);
    assert!(r.items.is_empty());
    assert!(r.fetched_accounts.is_empty());
    assert_eq!(r.errors.len(), 1);
    assert_eq!((r.errors[0].account_id.as_str(), r.errors[0].account_label.as_str()), ("A", "Work"));
    assert!(!r.errors[0].message.is_empty());
}

/// Records the `If-None-Match` of every first-page search call.
type Seen = Arc<std::sync::Mutex<Vec<Option<String>>>>;

fn if_none_match(headers: &AxumHeaders) -> Option<String> {
    headers.get("if-none-match").and_then(|v| v.to_str().ok()).map(str::to_string)
}

#[test]
fn the_etag_store_forgets_removed_accounts() {
    let etags = EtagStore::default();
    for id in ["A", "Gone"] {
        let v = Validated { etag: Some("\"e\"".into()), last_modified: None, hits: vec![] };
        etags.set((id.into(), search_route()), Some(v));
    }
    etags.keep_accounts(&HashSet::from(["A"]));
    assert!(etags.get(&("A".into(), search_route())).is_some());
    assert!(etags.get(&("Gone".into(), search_route())).is_none());
}

#[tokio::test]
async fn a_304_keeps_the_accounts_previous_list() {
    let sent: Seen = Arc::default();
    let log = sent.clone();
    let router = axum::Router::new()
        .route(
            "/search/issues",
            get(move |headers: AxumHeaders| {
                let log = log.clone();
                async move {
                    let validator = if_none_match(&headers);
                    log.lock().unwrap().push(validator.clone());
                    if validator.as_deref() == Some("\"e1\"") {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                    ([("etag", "\"e1\"")], axum::Json(search_body(&[5, 6]))).into_response()
                }
            }),
        )
        .route("/graphql", post(|| async { no_reviewers() }));
    let origin = serve(router).await;
    // A fresh store is a restart: the first round sends no validator.
    let etags = EtagStore::default();
    assert_eq!(hit_numbers(&round(&origin, &etags).await), vec![5, 6]);
    let second = round(&origin, &etags).await;
    assert_eq!(*sent.lock().unwrap(), vec![None, Some("\"e1\"".to_string())]);
    assert_eq!(hit_numbers(&second), vec![5, 6]);
    let r = merge(vec![second]);
    assert!(r.errors.is_empty());
    assert_eq!(r.fetched_accounts, vec!["A"]);
}

#[tokio::test]
async fn a_failed_later_page_fails_the_account_and_clears_its_validator() {
    let sent: Seen = Arc::default();
    let log = sent.clone();
    let origin_cell: Arc<std::sync::OnceLock<String>> = Arc::default();
    let next = origin_cell.clone();
    let router = axum::Router::new()
        .route(
            "/search/issues",
            get(move |headers: AxumHeaders, axum::extract::RawQuery(query): axum::extract::RawQuery| {
                let (log, next) = (log.clone(), next.clone());
                async move {
                    if query.as_deref().is_some_and(|q| q.contains("page=2")) {
                        return server_error();
                    }
                    log.lock().unwrap().push(if_none_match(&headers));
                    let link = format!("<{}/search/issues?page=2>; rel=\"next\"", next.get().unwrap());
                    ([("etag", "\"e1\"".to_string()), ("link", link)], axum::Json(search_body(&[5]))).into_response()
                }
            }),
        )
        .route("/graphql", post(|| async { no_reviewers() }));
    let origin = serve(router).await;
    origin_cell.set(origin.clone()).unwrap();
    // A validator from an earlier round (the server ignores it here).
    let etags = EtagStore::default();
    let old = Validated { etag: Some("\"old\"".into()), last_modified: None, hits: vec![] };
    etags.set(("A".into(), search_route()), Some(old));
    // The account fails: a warning, not an empty inbox, and the seen set keeps its PRs.
    let r = merge(vec![round(&origin, &etags).await]);
    assert!(r.items.is_empty());
    assert!(r.fetched_accounts.is_empty());
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.errors[0].account_id, "A");
    // The next round asks without a validator, so a 304 cannot pin a partial list.
    round(&origin, &etags).await;
    assert_eq!(*sent.lock().unwrap(), vec![Some("\"old\"".to_string()), None]);
}

// --- Tokens without read:org -------------------------------------------------

/// GitHub's answer to a query selecting team slugs with a token lacking `read:org`.
pub(crate) fn scope_error() -> serde_json::Value {
    serde_json::json!({ "errors": [{
        "type": "INSUFFICIENT_SCOPES",
        "message": "Your token has not been granted the required scopes to execute this query."
    }] })
}

/// A fake `/graphql` answering a query that selects team slugs with `full`, any
/// other with `reduced`; returns the route and every query it received.
pub(crate) fn graphql_by_query(
    full: serde_json::Value,
    reduced: serde_json::Value,
) -> (axum::routing::MethodRouter, Arc<Mutex<Vec<String>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = sent.clone();
    let route = post(move |axum::Json(body): axum::Json<serde_json::Value>| {
        let (seen, full, reduced) = (seen.clone(), full.clone(), reduced.clone());
        async move {
            let query = body["query"].as_str().unwrap_or_default().to_string();
            let answer = if query.contains("slug") { full } else { reduced };
            seen.lock().unwrap().push(query);
            axum::Json(answer)
        }
    });
    (route, sent)
}

#[test]
fn the_queries_without_team_fields_drop_only_the_team_fragments() {
    assert!(GQL.contains(gql_scopes::TEAM_FIELDS));
    assert!(!GQL_NO_TEAMS.contains("slug"));
    assert!(GQL_NO_TEAMS.contains("... on User{ login avatarUrl }"));
    assert_eq!(graphql_node_count(&GQL_NO_TEAMS), 6_200);
}

#[test]
fn a_scope_error_is_told_apart_from_other_graphql_errors() {
    assert!(gql_scopes::lacks_scopes(&serde_json::json!({ "errors": [{ "type": "INSUFFICIENT_SCOPES", "message": "x" }] })));
    // The text logged on 2026-12-25, without a type.
    let logged = "Your token has not been granted the required scopes to execute this query. The 'slug' field requires one of the following scopes: ['read:org', 'read:discussion']";
    assert!(gql_scopes::lacks_scopes(&serde_json::json!({ "errors": [{ "message": logged }] })));
    assert!(!gql_scopes::lacks_scopes(&serde_json::json!({ "data": null, "errors": [{ "message": "rate limited" }] })));
    let partial = serde_json::json!({
        "data": { "search": { "pageInfo": { "hasNextPage": false }, "nodes": [] } },
        "errors": [{ "type": "INSUFFICIENT_SCOPES", "message": "x" }]
    });
    assert!(!gql_scopes::lacks_scopes(&partial));
}

#[test]
fn the_reduced_query_is_remembered_per_account_until_forgotten() {
    let reduced = ReducedQuery::new();
    reduced.mark("A");
    assert!(reduced.needs("A"));
    assert!(!reduced.needs("B"));
    reduced.forget("A");
    assert!(!reduced.needs("A"));
}

#[test]
fn parse_review_requests_page_skips_a_team_without_slug() {
    let resp = serde_json::json!({ "data": { "search": {
        "pageInfo": { "hasNextPage": false, "endCursor": null },
        "nodes": [{ "number": 7, "repository": { "nameWithOwner": "acme/web" }, "reviewRequests": { "nodes": [
            { "requestedReviewer": { "__typename": "Team" } },
            { "requestedReviewer": { "__typename": "User", "login": "bob" } }
        ] } }]
    } } });
    let (map, _) = parse_review_requests_page(&resp, &HashSet::new()).unwrap();
    let names: Vec<&str> = map[&pr_map_key("acme", "web", 7)].reviewers.iter().map(|r| r.login_or_slug.as_str()).collect();
    assert_eq!(names, vec!["bob"]);
}

/// PR 7 with its size, CI and review decision, as the query without team fields answers.
fn enriched_page() -> serde_json::Value {
    serde_json::json!({ "data": { "search": {
        "pageInfo": { "hasNextPage": false, "endCursor": null },
        "nodes": [{
            "number": 7, "headRefOid": "abc", "repository": { "nameWithOwner": "acme/web" },
            "additions": 12, "deletions": 3, "changedFiles": 2, "reviewDecision": "APPROVED",
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "SUCCESS" } } }] },
            "reviewRequests": { "nodes": [{ "requestedReviewer": { "__typename": "Team" } }] }
        }]
    } } })
}

async fn round_without_org_read(reduced: &ReducedQuery) -> (AccountOutcome, Vec<String>) {
    let (graphql, sent) = graphql_by_query(scope_error(), enriched_page());
    let router = axum::Router::new()
        .route("/search/issues", get(|| async { axum::Json(search_body(&[7])) }))
        .route("/graphql", graphql);
    let origin = serve(router).await;
    let outcome = fetch_with_client(&client(&origin), &account(), &HashSet::new(), &EtagStore::default(), reduced).await;
    let sent = sent.lock().unwrap().clone();
    (outcome, sent)
}

#[tokio::test]
async fn a_scope_error_on_enrichment_retries_without_team_fields() {
    let reduced = ReducedQuery::new();
    let (outcome, sent) = round_without_org_read(&reduced).await;
    let AccountOutcome::Fetched { graph, .. } = outcome else { panic!("not fetched") };
    let stats = &graph[&pr_map_key("acme", "web", 7)].stats;
    assert_eq!((stats.additions, stats.deletions, stats.changed_files), (Some(12), Some(3), Some(2)));
    assert_eq!(stats.review_decision.as_deref(), Some("APPROVED"));
    assert_eq!(stats.ci_state.as_deref(), Some("SUCCESS"));
    assert_eq!(sent.len(), 2);
    assert!(sent[0].contains("slug") && !sent[1].contains("slug"));
    assert!(reduced.needs("A"));
}

#[tokio::test]
async fn an_account_known_to_lack_scopes_sends_only_the_reduced_enrichment() {
    let reduced = ReducedQuery::new();
    reduced.mark("A");
    let (outcome, sent) = round_without_org_read(&reduced).await;
    assert_eq!(hit_numbers(&outcome), vec![7]);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].contains("slug"));
}

// --- Seeding the reduced query from the stored scopes ------------------------

#[tokio::test]
async fn stored_scopes_without_org_read_send_no_full_enrichment_query() {
    let reduced = ReducedQuery::new();
    gql_scopes::seed_from_stored_scopes(&reduced, "A", "project, repo, workflow");
    let (outcome, sent) = round_without_org_read(&reduced).await;
    assert_eq!(hit_numbers(&outcome), vec![7]);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].contains("slug"));
}

#[tokio::test]
async fn stored_scopes_with_org_read_keep_the_full_query() {
    let reduced = ReducedQuery::new();
    gql_scopes::seed_from_stored_scopes(&reduced, "A", "repo, read:org");
    assert!(!reduced.needs("A"));
    let (_, sent) = round_without_org_read(&reduced).await;
    assert!(sent[0].contains("slug"));
}

#[test]
fn empty_stored_scopes_leave_the_fallback_in_charge() {
    let reduced = ReducedQuery::new();
    for stored in ["", " , "] {
        gql_scopes::seed_from_stored_scopes(&reduced, "A", stored);
        assert!(!reduced.needs("A"), "{stored:?}");
    }
}

#[test]
fn a_forgotten_account_with_org_read_now_stored_gets_the_full_query() {
    let reduced = ReducedQuery::new();
    reduced.mark("A");
    reduced.forget("A");
    gql_scopes::seed_from_stored_scopes(&reduced, "A", "repo, read:org");
    assert!(!reduced.needs("A"));
}

#[test]
fn seeding_marks_exactly_the_lists_that_cannot_read_team_slugs() {
    for stored in gql_scopes::STORED_SCOPE_SAMPLES {
        let reduced = ReducedQuery::new();
        gql_scopes::seed_from_stored_scopes(&reduced, "A", stored);
        let parsed: Vec<&str> = stored.split(',').map(str::trim).collect();
        assert_eq!(reduced.needs("A"), !gql_scopes::can_read_team_slugs(&parsed), "{stored}");
    }
}

#[tokio::test]
async fn load_accounts_seeds_the_reduced_query_from_stored_scopes() {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    // Ids unique to this test: it touches the process-wide memory.
    let stored = [("pi-seed-classic", "project, repo, workflow"), ("pi-seed-org", "repo, read:org"), ("pi-seed-empty", "")];
    for (id, scopes) in stored {
        sqlx::query("INSERT INTO github_accounts (id, label, username, scopes, created_at) VALUES (?, ?, 'me', ?, ?)")
            .bind(id)
            .bind(id)
            .bind(scopes)
            .bind(format!("2026-01-01 {id}"))
            .execute(&db)
            .await
            .unwrap();
    }
    assert_eq!(load_accounts(&db).await.unwrap().len(), 3);
    let marked: Vec<&str> = stored.iter().map(|(id, _)| *id).filter(|id| gql_scopes::REDUCED.needs(id)).collect();
    assert_eq!(marked, vec!["pi-seed-classic"]);
}
