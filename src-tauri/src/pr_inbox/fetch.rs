//! One inbox round against GitHub: every account at once (at most
//! [`MAX_IN_FLIGHT`]), and inside an account the REST search and the GraphQL
//! reviewers lookup at the same time. [`merge`] then folds the outcomes in
//! account order, so the result never depends on which account answered first.

use super::gql_scopes::{self, ReducedQuery};
use super::stats::{self, PrStats};
use super::{link, rereview};
use super::types::{PrInboxAccountError, PrInboxItem, PrInboxResult, PrInboxReviewerAccount, PrRequestedReviewer};
use crate::db::Db;
use crate::{github, secrets};
use futures_util::StreamExt;
use octocrab::Octocrab;
use reqwest::header::{HeaderMap, HeaderValue, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{LazyLock, Mutex};

/// Accounts fetched at the same time.
pub(super) const MAX_IN_FLIGHT: usize = 4;

/// `@me` resolves to the token's own user, so each account contributes its
/// own review requests without us needing to know the login here.
/// Use `user-review-requested` (NOT `review-requested`): the latter also
/// matches PRs requested from a TEAM the user belongs to, surfacing PRs
/// the user was never personally asked to review. We only want direct
/// requests. See GitHub search docs: user-review-requested = "directly
/// been asked to review".
const QUERY: &str = "is:open is:pr user-review-requested:@me archived:false";

/// A validated GitHub account (username present), in `created_at` order.
#[derive(Debug, Clone)]
pub(super) struct Account {
    pub id: String,
    pub label: String,
    pub username: String,
}

/// The fields of a search hit the inbox keeps, taken right after parsing so a
/// 304 can hand back the same list.
#[derive(Debug, Clone)]
pub(super) struct SearchHit {
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub html_url: String,
    pub author_login: String,
    pub author_avatar_url: Option<String>,
    pub author_is_bot: bool,
    pub draft: bool,
    pub labels: Vec<String>,
    pub updated_at: String,
}

/// What one account's fetch gave.
#[derive(Debug)]
pub(super) enum AccountOutcome {
    /// No PAT stored: left out without a warning, as before.
    Skipped,
    Failed(PrInboxAccountError),
    Fetched {
        id: String,
        label: String,
        hits: Vec<SearchHit>,
        /// `pr_map_key` -> what GraphQL said about the PR (best-effort).
        graph: HashMap<String, PrGraphInfo>,
    },
}

/// What the GraphQL search adds to a search hit.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct PrGraphInfo {
    /// Other pending reviewers.
    pub reviewers: Vec<PrRequestedReviewer>,
    /// `headRefOid`: the commit the PR's head points at.
    pub head_sha: Option<String>,
    pub stats: PrStats,
}

/// Validators GitHub sent with the first search page, and the list they stand for.
#[derive(Debug, Clone)]
struct Validated {
    etag: Option<String>,
    last_modified: Option<String>,
    hits: Vec<SearchHit>,
}

/// Conditional-request validators per (account id, route). RAM only: a restart
/// starts without any, so the first round never sends one.
#[derive(Default)]
pub(crate) struct EtagStore(Mutex<HashMap<(String, String), Validated>>);

impl EtagStore {
    fn get(&self, key: &(String, String)) -> Option<Validated> {
        self.0.lock().ok()?.get(key).cloned()
    }

    /// Forget the accounts no longer configured.
    fn keep_accounts(&self, ids: &HashSet<&str>) {
        if let Ok(mut map) = self.0.lock() {
            map.retain(|(account, _), _| ids.contains(account.as_str()));
        }
    }

    /// Remember `value`, or forget the key when there is nothing to revalidate.
    fn set(&self, key: (String, String), value: Option<Validated>) {
        if let Ok(mut map) = self.0.lock() {
            match value {
                Some(v) => map.insert(key, v),
                None => map.remove(&key),
            };
        }
    }
}

/// Parse `owner`/`repo` from a GitHub API `repository_url`
/// (`https://api.github.com/repos/{owner}/{repo}`).
pub(super) fn parse_owner_repo(repository_url: &str) -> Option<(String, String)> {
    let tail = repository_url.split("/repos/").nth(1)?;
    let mut parts = tail.trim_end_matches('/').splitn(2, '/');
    let owner = parts.next()?.to_string();
    let repo = parts.next()?.to_string();
    if owner.is_empty() || repo.is_empty() {
        None
    } else {
        Some((owner, repo))
    }
}

/// True when a GitHub author is a bot: either the API reports `type: "Bot"`
/// (GitHub Apps such as dependabot/renovate) or the login carries the
/// `[bot]` suffix GitHub gives app accounts.
pub(super) fn is_bot_author(user_type: &str, login: &str) -> bool {
    user_type.eq_ignore_ascii_case("bot") || login.to_ascii_lowercase().ends_with("[bot]")
}

/// A search hit from `/search/issues`. octocrab's `Issue` model drops the
/// `draft` flag the search API returns for PRs, so read it alongside the
/// flattened issue instead of using `search().issues_and_pull_requests()`.
#[derive(Debug, serde::Deserialize)]
pub(super) struct SearchPrItem {
    #[serde(flatten)]
    pub issue: octocrab::models::issues::Issue,
    #[serde(default)]
    pub draft: bool,
}

impl SearchPrItem {
    /// None when `repository_url` names no `owner/repo` (skipped, as before).
    fn into_hit(self) -> Option<SearchHit> {
        let SearchPrItem { issue, draft } = self;
        let (owner, repo) = parse_owner_repo(issue.repository_url.as_str())?;
        Some(SearchHit {
            owner,
            repo,
            number: issue.number,
            title: issue.title,
            html_url: issue.html_url.to_string(),
            author_is_bot: is_bot_author(&issue.user.r#type, &issue.user.login),
            author_avatar_url: Some(issue.user.avatar_url.to_string()),
            author_login: issue.user.login,
            draft,
            labels: issue.labels.into_iter().map(|l| l.name).collect(),
            updated_at: issue.updated_at.to_rfc3339(),
        })
    }
}

/// `owner/repo#number`, lowercased — joins GraphQL results onto search hits,
/// and keys the seen set.
pub(super) fn pr_map_key(owner: &str, repo: &str, number: u64) -> String {
    format!("{}/{}#{}", owner.to_lowercase(), repo.to_lowercase(), number)
}

/// Parse one page of the review-requests GraphQL search (see
/// `fetch_requested_reviewers`) into `pr_map_key -> info`, plus the cursor
/// of the next page (None when this was the last one). Reviewers whose login
/// is in `exclude_logins` (lowercased — the user's own accounts) are dropped.
/// Returns Err when the response carries no search data (GraphQL errors).
pub(super) fn parse_review_requests_page(
    resp: &serde_json::Value,
    exclude_logins: &HashSet<String>,
) -> Result<(HashMap<String, PrGraphInfo>, Option<String>), String> {
    let Some(search) = resp.pointer("/data/search").filter(|v| v.is_object()) else {
        let msg = resp
            .pointer("/errors/0/message")
            .and_then(|m| m.as_str())
            .unwrap_or("missing search data");
        return Err(msg.to_string());
    };
    let mut map = HashMap::new();
    for node in search.pointer("/nodes").and_then(|n| n.as_array()).into_iter().flatten() {
        let number = node.get("number").and_then(|n| n.as_u64());
        let name_with_owner = node.pointer("/repository/nameWithOwner").and_then(|s| s.as_str());
        let (Some(number), Some((owner, repo))) = (number, name_with_owner.and_then(|s| s.split_once('/'))) else {
            continue;
        };
        let mut reviewers = Vec::new();
        for req in node.pointer("/reviewRequests/nodes").and_then(|n| n.as_array()).into_iter().flatten() {
            let Some(r) = req.get("requestedReviewer").filter(|v| v.is_object()) else { continue };
            let avatar = r.get("avatarUrl").and_then(|s| s.as_str()).map(str::to_string);
            let reviewer = match r.get("__typename").and_then(|t| t.as_str()) {
                // Org teams and enterprise teams; prefer `org/slug` for display.
                Some("Team") | Some("EnterpriseTeam") => r
                    .get("combinedSlug")
                    .or_else(|| r.get("slug"))
                    .and_then(|s| s.as_str())
                    .map(|slug| PrRequestedReviewer {
                        login_or_slug: slug.to_string(),
                        kind: "team".to_string(),
                        avatar_url: avatar,
                    }),
                // User, Bot and Mannequin all expose `login`.
                _ => r
                    .get("login")
                    .and_then(|s| s.as_str())
                    .filter(|login| !exclude_logins.contains(&login.to_lowercase()))
                    .map(|login| PrRequestedReviewer {
                        login_or_slug: login.to_string(),
                        kind: "user".to_string(),
                        avatar_url: avatar,
                    }),
            };
            if let Some(reviewer) = reviewer {
                reviewers.push(reviewer);
            }
        }
        let head_sha = node
            .get("headRefOid")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let stats = stats::parse(node, exclude_logins);
        map.insert(pr_map_key(owner, repo, number), PrGraphInfo { reviewers, head_sha, stats });
    }
    let has_next = search.pointer("/pageInfo/hasNextPage").and_then(|b| b.as_bool()) == Some(true);
    let cursor = search
        .pointer("/pageInfo/endCursor")
        .and_then(|c| c.as_str())
        .filter(|_| has_next)
        .map(str::to_string);
    Ok((map, cursor))
}

/// One search page of PRs with their pending reviewers, head commit and the
/// [`PrStats`] fields. Connections multiply GitHub's node count (500,000 per
/// call): 100 + 100 × (20 + 1 + 20 + 20) = 6,200 — `fetch_tests` guards it.
pub(super) const GQL: &str = "query($q:String!,$cursor:String){ search(type:ISSUE, query:$q, first:100, after:$cursor){ pageInfo{ hasNextPage endCursor } nodes{ ... on PullRequest{ number headRefOid additions deletions changedFiles reviewDecision commits(last:1){ nodes{ commit{ statusCheckRollup{ state } } } } timelineItems(last:20, itemTypes:[REVIEW_REQUESTED_EVENT]){ nodes{ ... on ReviewRequestedEvent{ createdAt requestedReviewer{ ... on User{ login } } } } } latestReviews(first:20){ nodes{ state submittedAt author{ login } } } repository{ nameWithOwner } reviewRequests(first:20){ nodes{ requestedReviewer{ __typename ... on User{ login avatarUrl } ... on Bot{ login avatarUrl } ... on Mannequin{ login avatarUrl } ... on Team{ slug combinedSlug avatarUrl } ... on EnterpriseTeam{ slug combinedSlug } } } } } } } }";

/// [`GQL`] for a token GitHub refuses team slugs to (no `read:org`).
pub(super) static GQL_NO_TEAMS: LazyLock<String> = LazyLock::new(|| gql_scopes::without_team_fields(GQL));

/// Pending reviewers, head commit and stats for every PR matched by `query`, via GraphQL search — one
/// call per 100 PRs (capped at 5 pages), not one per PR. Best-effort: on any
/// failure the pages fetched so far are kept and the rest is skipped. A scope
/// refusal is not a failure: the same page is asked again without team fields
/// (not counted as a page), and `reduced` remembers it for later rounds.
/// `POST /graphql` has no conditional requests, so this always asks again.
async fn fetch_requested_reviewers(
    client: &Octocrab,
    query: &str,
    exclude_logins: &HashSet<String>,
    account_id: &str,
    reduced: &ReducedQuery,
) -> HashMap<String, PrGraphInfo> {
    let ask = |gql: &str, cursor: &Option<String>| {
        let payload = serde_json::json!({ "query": gql, "variables": { "q": query, "cursor": cursor } });
        async move { client.graphql::<serde_json::Value>(&payload).await.map_err(|e| e.to_string()) }
    };
    let mut full = !reduced.needs(account_id);
    let mut map = HashMap::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let gql = if full { GQL } else { GQL_NO_TEAMS.as_str() };
        let mut resp = ask(gql, &cursor).await;
        if full && resp.as_ref().is_ok_and(gql_scopes::lacks_scopes) {
            tracing::info!("PR inbox: account {account_id} lacks read:org; asking without team reviewers");
            reduced.mark(account_id);
            full = false;
            resp = ask(GQL_NO_TEAMS.as_str(), &cursor).await;
        }
        match resp.and_then(|r| parse_review_requests_page(&r, exclude_logins)) {
            Ok((page, next)) => {
                map.extend(page);
                match next {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }
            Err(e) => {
                tracing::warn!("PR inbox: requested-reviewers lookup failed: {e}");
                break;
            }
        }
    }
    map
}

/// The search's first page, `q` form-encoded.
pub(super) fn search_route() -> String {
    let url = reqwest::Url::parse_with_params(
        "https://api.github.com/search/issues",
        [("q", QUERY), ("per_page", "100")],
    )
    .expect("a fixed, valid URL");
    format!("{}?{}", url.path(), url.query().unwrap_or_default())
}

enum FirstPage {
    NotModified,
    Fresh {
        page: octocrab::Page<SearchPrItem>,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

fn header(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_string)
}

/// GET the first search page, sending the validators of the last 200 if any.
/// The status is read before `map_github_error`, which would make a 304 an error.
async fn first_page(client: &Octocrab, route: &str, known: Option<&Validated>) -> octocrab::Result<FirstPage> {
    let mut headers = HeaderMap::new();
    if let Some(known) = known {
        if let Some(v) = known.etag.as_deref().and_then(|v| HeaderValue::from_str(v).ok()) {
            headers.insert(IF_NONE_MATCH, v);
        }
        if let Some(v) = known.last_modified.as_deref().and_then(|v| HeaderValue::from_str(v).ok()) {
            headers.insert(IF_MODIFIED_SINCE, v);
        }
    }
    let resp = client._get_with_headers(route, Some(headers)).await?;
    if resp.status().as_u16() == 304 {
        return Ok(FirstPage::NotModified);
    }
    let etag = header(resp.headers(), ETAG);
    let last_modified = header(resp.headers(), LAST_MODIFIED);
    let resp = octocrab::map_github_error(resp).await?;
    let page = <octocrab::Page<SearchPrItem> as octocrab::FromResponse>::from_response(resp).await?;
    Ok(FirstPage::Fresh { page, etag, last_modified })
}

/// The account's search hits. Retries transient failures (rate limit / network
/// blips) with a short backoff before giving up on the account: without this a
/// single flaky response silently drops ALL of the account's PRs until the next
/// manual refresh — the root cause of PRs intermittently vanishing from the inbox.
async fn search_with_retry(client: &Octocrab, account_id: &str, etags: &EtagStore) -> Result<Vec<SearchHit>, String> {
    let key = (account_id.to_string(), search_route());
    let known = etags.get(&key);
    let mut last_err: Option<String> = None;
    for attempt in 0u32..3 {
        match first_page(client, &key.1, known.as_ref()).await {
            // Only sent with validators, so `known` is there.
            Ok(FirstPage::NotModified) => {
                return known.map(|k| k.hits).ok_or_else(|| "GitHub answered 304 to a plain request".to_string())
            }
            Ok(FirstPage::Fresh { page, etag, last_modified }) => {
                // A later page failed: the account failed (the UI warns, the seen
                // set keeps its PRs), and no validator may pin a partial list.
                let hits: Vec<SearchHit> = match client.all_pages(page).await {
                    Ok(all) => all.into_iter().filter_map(SearchPrItem::into_hit).collect(),
                    Err(e) => {
                        etags.set(key, None);
                        return Err(e.to_string());
                    }
                };
                let validated = (etag.is_some() || last_modified.is_some())
                    .then(|| Validated { etag, last_modified, hits: hits.clone() });
                etags.set(key, validated);
                return Ok(hits);
            }
            Err(e) => {
                last_err = Some(e.to_string());
                // 300ms, 600ms backoff between the 3 attempts.
                if attempt < 2 {
                    tokio::time::sleep(std::time::Duration::from_millis(300 * (attempt as u64 + 1))).await;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| "GitHub search failed".to_string()))
}

/// One account with a ready client: search ‖ reviewers.
pub(super) async fn fetch_with_client(
    client: &Octocrab,
    account: &Account,
    own_logins: &HashSet<String>,
    etags: &EtagStore,
    reduced: &ReducedQuery,
) -> AccountOutcome {
    // Non-fatal: a failed lookup only leaves `requested_reviewers` empty and `head_sha` unknown.
    let (search, graph) = tokio::join!(
        search_with_retry(client, &account.id, etags),
        fetch_requested_reviewers(client, QUERY, own_logins, &account.id, reduced),
    );
    match search {
        Ok(hits) => AccountOutcome::Fetched {
            id: account.id.clone(),
            label: account.label.clone(),
            hits,
            graph,
        },
        // Give up on this account but keep the others; record why so the UI
        // can warn instead of silently dropping this account's PRs.
        Err(message) => AccountOutcome::Failed(PrInboxAccountError {
            account_id: account.id.clone(),
            account_label: account.label.clone(),
            message,
        }),
    }
}

async fn fetch_one(account: Account, own_logins: &HashSet<String>, etags: &EtagStore) -> AccountOutcome {
    // A PAT is required to build a client, so skip any account missing one.
    if !secrets::has_account_pat(&account.id) {
        return AccountOutcome::Skipped;
    }
    match github::client_for_account(&account.id) {
        Ok(client) => fetch_with_client(&client, &account, own_logins, etags, &gql_scopes::REDUCED).await,
        Err(e) => AccountOutcome::Failed(PrInboxAccountError {
            account_id: account.id,
            account_label: account.label,
            message: e.to_string(),
        }),
    }
}

/// Run `fetch` over `accounts`, at most [`MAX_IN_FLIGHT`] at once; results come
/// back in input order whatever finishes first.
pub(super) async fn fetch_accounts<T, F, Fut>(accounts: Vec<T>, fetch: F) -> Vec<Fut::Output>
where
    F: FnMut(T) -> Fut,
    Fut: Future,
{
    futures_util::stream::iter(accounts).map(fetch).buffered(MAX_IN_FLIGHT).collect().await
}

/// Fold the outcomes (in account order) into one result: a PR several accounts
/// were asked to review stays on the first one, the later accounts appended to
/// `reviewer_accounts`. Items are unlinked (see `link`), newest update first.
pub(super) fn merge(outcomes: Vec<AccountOutcome>) -> PrInboxResult {
    // key -> items index.
    let mut seen: HashMap<(String, String, u64), usize> = HashMap::new();
    let mut graph_by_pr: HashMap<String, PrGraphInfo> = HashMap::new();
    let mut items: Vec<PrInboxItem> = Vec::new();
    let mut errors = Vec::new();
    let mut fetched_accounts = Vec::new();
    for outcome in outcomes {
        let (account_id, account_label, hits, graph) = match outcome {
            AccountOutcome::Skipped => continue,
            AccountOutcome::Failed(e) => {
                errors.push(e);
                continue;
            }
            AccountOutcome::Fetched { id, label, hits, graph } => (id, label, hits, graph),
        };
        fetched_accounts.push(account_id.clone());
        for (key, info) in graph {
            graph_by_pr.entry(key).or_insert(info);
        }
        for hit in hits {
            let key = (hit.owner.clone(), hit.repo.clone(), hit.number);
            if let Some(&idx) = seen.get(&key) {
                let accounts = &mut items[idx].reviewer_accounts;
                if !accounts.iter().any(|a| a.account_id == account_id) {
                    accounts.push(PrInboxReviewerAccount {
                        account_id: account_id.clone(),
                        account_label: account_label.clone(),
                    });
                }
                continue;
            }
            seen.insert(key, items.len());
            items.push(PrInboxItem {
                account_id: account_id.clone(),
                account_label: account_label.clone(),
                owner: hit.owner,
                repo: hit.repo,
                number: hit.number,
                title: hit.title,
                html_url: hit.html_url,
                author_login: hit.author_login,
                author_avatar_url: hit.author_avatar_url,
                author_is_bot: hit.author_is_bot,
                draft: hit.draft,
                labels: hit.labels,
                updated_at: hit.updated_at,
                mapped: false,
                project_id: None,
                repo_id: None,
                project_name: None,
                existing_run_id: None,
                existing_run_status: None,
                reviewer_accounts: vec![PrInboxReviewerAccount {
                    account_id: account_id.clone(),
                    account_label: account_label.clone(),
                }],
                requested_reviewers: Vec::new(),
                head_sha: None,
                reviewed_head_sha: None,
                needs_rereview: false,
                stats: PrStats::default(),
            });
        }
    }
    for item in &mut items {
        if let Some(info) = graph_by_pr.remove(&pr_map_key(&item.owner, &item.repo, item.number)) {
            item.requested_reviewers = info.reviewers;
            item.head_sha = info.head_sha;
            item.stats = info.stats;
        }
    }
    // Most recently updated first.
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    PrInboxResult { items, errors, fetched_accounts }
}

/// Validated accounts (username present), oldest first. Also seeds the
/// reduced-query memory from the stored scopes, before any GraphQL call.
pub(super) async fn load_accounts(db: &Db) -> Result<Vec<Account>, String> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT id, label, username, COALESCE(scopes, '') FROM github_accounts WHERE username IS NOT NULL AND username != '' ORDER BY created_at ASC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(id, label, username, scopes)| {
            gql_scopes::seed_from_stored_scopes(&gql_scopes::REDUCED, &id, &scopes);
            Account { id, label, username }
        })
        .collect())
}

/// Every open PR where the signed-in user is a requested reviewer, across all
/// validated GitHub accounts, mapped to puppeteer projects when the repo is
/// tracked. Read-only; a failing account is reported, not fatal.
pub(super) async fn fetch_inbox(db: &Db, etags: &EtagStore) -> Result<PrInboxResult, String> {
    let accounts = load_accounts(db).await?;
    etags.keep_accounts(&accounts.iter().map(|a| a.id.as_str()).collect());
    // The user's own logins — excluded from `requested_reviewers`.
    let own_logins: HashSet<String> = accounts.iter().map(|a| a.username.to_lowercase()).collect();
    let labels: HashMap<String, String> =
        accounts.iter().map(|a| (a.username.to_lowercase(), a.label.clone())).collect();
    let own = &own_logins;
    let outcomes = fetch_accounts(accounts, |account| fetch_one(account, own, etags)).await;
    let mut result = merge(outcomes);
    stats::label_reviewed_elsewhere(&mut result.items, &labels);
    let task_files = link::link(db, &mut result.items).await?;
    rereview::flag_new_commits(&mut result.items, task_files).await;
    Ok(result)
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
pub(super) mod tests;
