//! The user's own open PRs from GitHub: one GraphQL search per account (at most
//! `MAX_IN_FLIGHT` at once, like the review list), paged, then merged in
//! account order.

use super::classify::parse_pr;
use super::types::{MyPrItem, MyPrsResult};
use crate::db::Db;
use crate::pr_inbox::fetch::{fetch_accounts, load_accounts, Account};
use crate::pr_inbox::gql_scopes::{self, ReducedQuery};
use crate::pr_inbox::types::PrInboxAccountError;
use crate::{github, secrets};
use octocrab::Octocrab;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

/// Open PRs any account authored, newest first so the page cap keeps the
/// recent ones. `@me` is the token's own user.
pub(super) const QUERY: &str = "is:open is:pr author:@me archived:false sort:updated-desc";

/// One page of 100 PRs with what grouping, reviewer states and notifications
/// need. Connections multiply GitHub's node count (500,000 per call):
/// 100 + 100 × (1 + 20 + 20 + 20 + 20 + 20) + 100 × 20 × 1 = 12,200 — guarded
/// by `fetch_tests`.
pub(super) const GQL: &str = "query($q:String!,$cursor:String){ search(type:ISSUE, query:$q, first:100, after:$cursor){ pageInfo{ hasNextPage endCursor } nodes{ ... on PullRequest{ number title url isDraft updatedAt headRefOid mergeable reviewDecision author{ login } repository{ nameWithOwner } commits(last:1){ nodes{ commit{ statusCheckRollup{ state } } } } reviewRequests(first:20){ nodes{ requestedReviewer{ __typename ... on User{ login avatarUrl } ... on Bot{ login avatarUrl } ... on Mannequin{ login avatarUrl } ... on Team{ slug combinedSlug avatarUrl } ... on EnterpriseTeam{ slug combinedSlug } } } } latestOpinionatedReviews(first:20){ nodes{ state commit{ oid } author{ __typename login avatarUrl } } } reviews(last:20){ nodes{ id state author{ __typename login avatarUrl } } } comments(last:20){ nodes{ id author{ __typename login } } } reviewThreads(last:20){ nodes{ isResolved comments(first:1){ nodes{ author{ __typename login } } } } } } } } }";

/// [`GQL`] for a token GitHub refuses team slugs to (no `read:org`).
pub(super) static GQL_NO_TEAMS: LazyLock<String> = LazyLock::new(|| gql_scopes::without_team_fields(GQL));

/// Pages read per account; more PRs are left out without an error.
pub(super) const MAX_PAGES: usize = 5;
const ATTEMPTS: u32 = 3;
/// First wait between attempts; the second is twice as long.
const BACKOFF: Duration = Duration::from_millis(300);

/// What one account's fetch gave.
#[derive(Debug)]
pub(super) enum AccountOutcome {
    /// No PAT stored: left out without a warning, as in the review list.
    Skipped,
    Failed(PrInboxAccountError),
    Fetched { id: String, items: Vec<MyPrItem> },
}

/// Why a page gave no search data.
#[derive(Debug)]
pub(super) struct PageFailure {
    pub message: String,
    /// GitHub refused the query for a missing scope ([`gql_scopes::lacks_scopes`]).
    pub lacks_scopes: bool,
}

/// `data.search` of an answer, or why there is none. An answer with both
/// `data.search` and `errors` (a repo the token cannot read) still counts.
fn search_of(mut resp: Value) -> Result<Value, String> {
    if let Some(search) = resp.pointer_mut("/data/search").filter(|v| v.is_object()) {
        return Ok(search.take());
    }
    let message = resp.pointer("/errors/0/message").and_then(|m| m.as_str());
    Err(message.unwrap_or("missing search data").to_string())
}

/// One page, tried [`ATTEMPTS`] times with a growing `backoff`. A scope
/// refusal returns at once: the same query cannot gain the scope.
async fn page<F, Fut>(ask: &mut F, cursor: Option<String>, backoff: Duration) -> Result<Value, PageFailure>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let mut last = String::new();
    for attempt in 0..ATTEMPTS {
        let resp = ask(cursor.clone()).await;
        let lacks_scopes = resp.as_ref().is_ok_and(gql_scopes::lacks_scopes);
        match resp.and_then(search_of) {
            Ok(search) => return Ok(search),
            Err(message) if lacks_scopes => return Err(PageFailure { message, lacks_scopes }),
            Err(e) => last = e,
        }
        if attempt + 1 < ATTEMPTS {
            tokio::time::sleep(backoff * (attempt + 1)).await;
        }
    }
    Err(PageFailure { message: last, lacks_scopes: false })
}

/// Every PR node of the search, page by page (`ask(cursor)` = one GraphQL
/// call), at most [`MAX_PAGES`]. A page still failing after its retries fails
/// the whole account: a partial list would make the seen state forget PRs.
pub(super) async fn paged<F, Fut>(mut ask: F, backoff: Duration) -> Result<Vec<Value>, PageFailure>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let mut nodes = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut search = page(&mut ask, cursor.take(), backoff).await?;
        let has_next = search.pointer("/pageInfo/hasNextPage").and_then(|b| b.as_bool()) == Some(true);
        cursor = search
            .pointer("/pageInfo/endCursor")
            .and_then(|c| c.as_str())
            .filter(|_| has_next)
            .map(str::to_string);
        if let Some(Value::Array(listed)) = search.get_mut("nodes").map(Value::take) {
            nodes.extend(listed);
        }
        if cursor.is_none() {
            break;
        }
    }
    Ok(nodes)
}

/// One account with a ready client. A token refused the team fields gets
/// the query without them, now and (via `reduced`) on later rounds.
pub(super) async fn fetch_account(
    client: &Octocrab,
    account: &Account,
    own: &HashSet<String>,
    backoff: Duration,
    reduced: &ReducedQuery,
) -> AccountOutcome {
    let ask = move |query: &'static str| {
        move |cursor: Option<String>| {
            let payload = serde_json::json!({ "query": query, "variables": { "q": QUERY, "cursor": cursor } });
            async move { client.graphql::<Value>(&payload).await.map_err(|e| e.to_string()) }
        }
    };
    let fetched = if reduced.needs(&account.id) {
        paged(ask(GQL_NO_TEAMS.as_str()), backoff).await
    } else {
        match paged(ask(GQL), backoff).await {
            Err(failure) if failure.lacks_scopes => {
                tracing::info!("My PRs: account {} lacks read:org; asking without team reviewers", account.id);
                reduced.mark(&account.id);
                paged(ask(GQL_NO_TEAMS.as_str()), backoff).await
            }
            other => other,
        }
    };
    match fetched {
        Ok(nodes) => AccountOutcome::Fetched {
            id: account.id.clone(),
            items: nodes.iter().filter_map(|n| parse_pr(n, own, account)).collect(),
        },
        Err(failure) => AccountOutcome::Failed(PrInboxAccountError {
            account_id: account.id.clone(),
            account_label: account.label.clone(),
            message: failure.message,
        }),
    }
}

async fn fetch_one(account: Account, own: &HashSet<String>) -> AccountOutcome {
    if !secrets::has_account_pat(&account.id) {
        return AccountOutcome::Skipped;
    }
    match github::client_for_account(&account.id) {
        Ok(client) => fetch_account(&client, &account, own, BACKOFF, &gql_scopes::REDUCED).await,
        Err(e) => AccountOutcome::Failed(PrInboxAccountError {
            account_id: account.id,
            account_label: account.label,
            message: e.to_string(),
        }),
    }
}

/// Fold the outcomes (in account order): a PR listed by several accounts (the
/// same login configured twice) stays on the first, the others appended to
/// `account_ids`. Newest update first.
pub(super) fn merge(outcomes: Vec<AccountOutcome>) -> MyPrsResult {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut result = MyPrsResult::default();
    for outcome in outcomes {
        let (id, items) = match outcome {
            AccountOutcome::Skipped => continue,
            AccountOutcome::Failed(e) => {
                result.errors.push(e);
                continue;
            }
            AccountOutcome::Fetched { id, items } => (id, items),
        };
        for item in items {
            if let Some(&at) = index.get(&item.key) {
                let ids = &mut result.items[at].account_ids;
                if !ids.contains(&id) {
                    ids.push(id.clone());
                }
                continue;
            }
            index.insert(item.key.clone(), result.items.len());
            result.items.push(item);
        }
        result.fetched_accounts.push(id);
    }
    result.items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    result
}

/// Every open PR the user's GitHub accounts authored. A failing account is
/// reported in `errors`, not fatal.
pub(crate) async fn fetch_my_prs(db: &Db) -> Result<MyPrsResult, String> {
    let accounts = load_accounts(db).await?;
    // Every configured login, with or without a PAT: their reviews and
    // comments are the user's own, never a notification.
    let own: HashSet<String> = accounts.iter().map(|a| a.username.to_lowercase()).collect();
    let own = &own;
    Ok(merge(fetch_accounts(accounts, |account| fetch_one(account, own)).await))
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
