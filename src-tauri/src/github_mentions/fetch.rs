//! One Mentions round against GitHub, every account at once (at most
//! [`ACCOUNTS_IN_FLIGHT`]). Per account: the participating notifications of the
//! window (≤ 3 pages, `If-Modified-Since`, `X-Poll-Interval`), then the comments
//! of each issue / PR thread (≤ 150 threads, ≤ 6 at once, re-read only when the
//! thread changed), then the rows. Tokens never reach a log or an error string.

use super::logic::{self, Source};
use super::types::{MentionAccountError, MentionKind, MentionRow, MentionsResult};
use crate::db::Db;
use crate::pr_inbox::link::RepoRow;
use chrono::{DateTime, Duration, DurationRound, SecondsFormat, Utc};
use futures_util::StreamExt;
use octocrab::Octocrab;
use reqwest::header::{HeaderMap, HeaderValue, IF_MODIFIED_SINCE, LAST_MODIFIED};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub(super) const ACCOUNTS_IN_FLIGHT: usize = 4;
pub(super) const THREADS_IN_FLIGHT: usize = 6;
/// GitHub's maximum page size for notifications.
pub(super) const PER_PAGE: usize = 50;
pub(super) const MAX_PAGES: usize = 3;
pub(super) const MAX_THREADS: usize = 150;
/// `MentionAccountError::code` of a token that cannot read notifications.
pub const SCOPE_CODE: &str = "missing_notifications_scope";

/// A validated GitHub account (username present), oldest first.
#[derive(Debug, Clone)]
pub(super) struct Account {
    pub id: String,
    pub label: String,
    pub username: String,
    pub scopes: Option<String>,
}

/// A notification thread the round may list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Thread {
    /// The notification's id (differs per GitHub user).
    pub id: String,
    pub reason: String,
    pub kind: MentionKind,
    pub owner: String,
    pub repo: String,
    pub number: Option<u64>,
    pub title: String,
    pub updated_at: String,
    pub subject_url: Option<String>,
}

impl Thread {
    fn key(&self) -> String {
        let id = match (self.kind, self.number) {
            (MentionKind::Discussion, _) | (_, None) => self.id.clone(),
            (_, Some(n)) => n.to_string(),
        };
        logic::thread_key(self.kind, &self.owner, &self.repo, &id)
    }
}

/// The last full thread list of an account, and the validator it came with.
#[derive(Debug, Clone)]
struct ThreadList {
    route: String,
    last_modified: Option<String>,
    threads: Vec<Thread>,
}

/// The mention sources a thread had when it was last read.
#[derive(Debug, Clone)]
struct Memo {
    updated_at: String,
    sources: Vec<Source>,
}

/// What earlier rounds learned, in RAM only: a restart reads everything once.
#[derive(Default)]
pub(crate) struct FetchMemory {
    lists: Mutex<HashMap<String, ThreadList>>,
    poll_until: Mutex<HashMap<String, DateTime<Utc>>>,
    /// (account id, thread key) → memo.
    memo: Mutex<HashMap<(String, String), Memo>>,
}

impl FetchMemory {
    fn list(&self, account: &str) -> Option<ThreadList> {
        self.lists.lock().ok()?.get(account).cloned()
    }

    fn set_list(&self, account: &str, list: Option<ThreadList>) {
        if let Ok(mut lists) = self.lists.lock() {
            match list {
                Some(l) => lists.insert(account.to_string(), l),
                None => lists.remove(account),
            };
        }
    }

    fn polled_until(&self, account: &str) -> Option<DateTime<Utc>> {
        self.poll_until.lock().ok()?.get(account).copied()
    }

    fn set_poll(&self, account: &str, now: DateTime<Utc>, seconds: Option<i64>) {
        if let (Some(s), Ok(mut map)) = (seconds, self.poll_until.lock()) {
            map.insert(account.to_string(), now + Duration::seconds(s));
        }
    }

    fn memo(&self, account: &str, thread: &str) -> Option<Memo> {
        self.memo.lock().ok()?.get(&(account.to_string(), thread.to_string())).cloned()
    }

    /// The account's memo becomes `kept`: threads that left the list are forgotten.
    fn replace_memo(&self, account: &str, kept: Vec<(String, Memo)>) {
        if let Ok(mut memo) = self.memo.lock() {
            memo.retain(|(a, _), _| a != account);
            memo.extend(kept.into_iter().map(|(t, m)| ((account.to_string(), t), m)));
        }
    }

    /// Forget the accounts no longer configured.
    fn keep_accounts(&self, ids: &HashSet<&str>) {
        if let Ok(mut lists) = self.lists.lock() {
            lists.retain(|a, _| ids.contains(a.as_str()));
        }
        if let Ok(mut poll) = self.poll_until.lock() {
            poll.retain(|a, _| ids.contains(a.as_str()));
        }
        if let Ok(mut memo) = self.memo.lock() {
            memo.retain(|(a, _), _| ids.contains(a.as_str()));
        }
    }
}

/// `since` of the notifications request: the window start, floored to the hour so
/// the URL (and its `If-Modified-Since`) stays the same for an hour.
pub(super) fn since_param(now: DateTime<Utc>) -> String {
    let hour = now.duration_trunc(Duration::hours(1)).unwrap_or(now);
    (hour - Duration::hours(logic::WINDOW_HOURS)).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(super) fn notifications_route(since: &str, page: usize) -> String {
    format!("/notifications?participating=true&all=true&since={since}&per_page={PER_PAGE}&page={page}")
}

/// Why an account gave no rows.
#[derive(Debug)]
struct Refusal {
    code: Option<&'static str>,
    message: String,
}

fn failed(message: impl ToString) -> Refusal {
    Refusal { code: None, message: message.to_string() }
}

enum Page {
    NotModified { poll: Option<i64> },
    Fresh { items: Vec<Value>, last_modified: Option<String>, poll: Option<i64> },
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_string)
}

/// GET one notifications page. The status is read before `map_github_error`,
/// which would make a 304 an error and lose the scope refusal.
async fn page(client: &Octocrab, route: &str, if_modified_since: Option<&str>) -> Result<Page, Refusal> {
    let mut headers = HeaderMap::new();
    if let Some(v) = if_modified_since.and_then(|v| HeaderValue::from_str(v).ok()) {
        headers.insert(IF_MODIFIED_SINCE, v);
    }
    let resp = client._get_with_headers(route, Some(headers)).await.map_err(failed)?;
    let status = resp.status().as_u16();
    let poll = header(resp.headers(), "x-poll-interval").and_then(|v| v.trim().parse().ok());
    if status == 304 {
        return Ok(Page::NotModified { poll });
    }
    if !resp.status().is_success() && logic::is_scope_refusal(status, resp.headers()) {
        // A secondary rate limit can be a 403 without either header; GitHub then
        // tells it only in the message (docs: "Rate limits for the REST API").
        let said = match octocrab::map_github_error(resp).await {
            Err(octocrab::Error::GitHub { source, .. }) => source.message,
            _ => String::new(),
        };
        if logic::says_rate_limited(&said) {
            return Err(failed(format!("GitHub rate-limited the notifications list (HTTP {status})")));
        }
        let message = format!("GitHub refused to list notifications (HTTP {status})");
        return Err(Refusal { code: Some(SCOPE_CODE), message });
    }
    let last_modified = header(resp.headers(), LAST_MODIFIED.as_str());
    let resp = octocrab::map_github_error(resp).await.map_err(failed)?;
    let items = <Vec<Value> as octocrab::FromResponse>::from_response(resp).await.map_err(failed)?;
    Ok(Page::Fresh { items, last_modified, poll })
}

pub(super) fn parse_thread(v: &Value) -> Option<Thread> {
    let text = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_string);
    let kind = match v.pointer("/subject/type")?.as_str()? {
        "Issue" => MentionKind::Issue,
        "PullRequest" => MentionKind::Pr,
        "Discussion" => MentionKind::Discussion,
        _ => return None,
    };
    let subject_url = text("/subject/url");
    let number = subject_url.as_deref().and_then(logic::parse_subject_number);
    if kind != MentionKind::Discussion && number.is_none() {
        return None;
    }
    Some(Thread {
        id: text("/id")?,
        reason: text("/reason").unwrap_or_default(),
        kind,
        owner: text("/repository/owner/login")?,
        repo: text("/repository/name")?,
        number,
        title: text("/subject/title").unwrap_or_default(),
        updated_at: text("/updated_at")?,
        subject_url,
    })
}

/// The account's threads of the window: the last list while GitHub's poll
/// interval runs or on a 304, else up to [`MAX_PAGES`] fresh pages.
async fn read_threads(
    client: &Octocrab,
    account: &str,
    memory: &FetchMemory,
    now: DateTime<Utc>,
) -> Result<Vec<Thread>, Refusal> {
    let last = memory.list(account);
    if let (Some(list), Some(until)) = (&last, memory.polled_until(account)) {
        if until > now {
            return Ok(list.threads.clone());
        }
    }
    let since = since_param(now);
    let first = notifications_route(&since, 1);
    let known = last.filter(|l| l.route == first);
    let (mut items, last_modified) = match page(client, &first, known.as_ref().and_then(|k| k.last_modified.as_deref())).await? {
        Page::NotModified { poll } => {
            memory.set_poll(account, now, poll);
            return known.map(|k| k.threads).ok_or_else(|| failed("GitHub answered 304 to a plain request"));
        }
        Page::Fresh { items, last_modified, poll } => {
            memory.set_poll(account, now, poll);
            (items, last_modified)
        }
    };
    let mut got = items.len();
    for n in 2..=MAX_PAGES {
        if got < PER_PAGE {
            break;
        }
        // A later page failing fails the account, and no validator may pin a partial list.
        let more = match page(client, &notifications_route(&since, n), None).await {
            Ok(Page::Fresh { items, .. }) => items,
            Ok(Page::NotModified { .. }) => break,
            Err(e) => {
                memory.set_list(account, None);
                return Err(e);
            }
        };
        got = more.len();
        items.extend(more);
    }
    let threads: Vec<Thread> = items.iter().filter_map(parse_thread).collect();
    memory.set_list(account, Some(ThreadList { route: first, last_modified, threads: threads.clone() }));
    Ok(threads)
}

fn source(v: &Value, created_field: &str, marker: String) -> Option<Source> {
    let text = |p: &str| v.pointer(p).and_then(Value::as_str);
    let created_at = DateTime::parse_from_rfc3339(text(created_field)?).ok()?.with_timezone(&Utc);
    Some(Source {
        author: text("/user/login")?.to_string(),
        author_type: text("/user/type").unwrap_or("User").to_string(),
        body: text("/body").unwrap_or_default().to_string(),
        created_at,
        html_url: text("/html_url")?.to_string(),
        marker,
    })
}

fn sources_of(list: &[Value], created_field: &str, prefix: &str) -> Vec<Source> {
    let id = |v: &Value| v.get("id").map(|i| i.to_string()).unwrap_or_default();
    list.iter().filter_map(|v| source(v, created_field, format!("{prefix}{}", id(v)))).collect()
}

/// A list GitHub returns oldest first (comments by ascending id, reviews in
/// chronological order): its first page and, when there are more, its last one,
/// so the newest items are always read. Pages in between are skipped (a thread
/// with > 200 items in the window can miss a mention there).
async fn newest_items(client: &Octocrab, route: String) -> Result<Vec<Value>, String> {
    let first = client.get::<octocrab::Page<Value>, _, ()>(route, None).await.map_err(|e| e.to_string())?;
    let mut items = first.items;
    if let Some(last) = client.get_page::<Value>(&first.last).await.map_err(|e| e.to_string())? {
        items.extend(last.items);
    }
    Ok(items)
}

/// The sources of an issue / PR that mention `login` (≤ 7 requests): the
/// description, the comments, and for a PR its review comments and reviews.
async fn read_sources(client: &Octocrab, t: &Thread, login: &str, since: &str) -> Result<Vec<Source>, String> {
    let n = t.number.ok_or("a thread without a number")?;
    let base = format!("/repos/{}/{}", t.owner, t.repo);
    let get = |route: String| async move { client.get::<Value, _, ()>(route, None).await.map_err(|e| e.to_string()) };
    let issue = get(format!("{base}/issues/{n}")).await?;
    let mut all: Vec<Source> = source(&issue, "/created_at", "d".to_string()).into_iter().collect();
    let comments = newest_items(client, format!("{base}/issues/{n}/comments?since={since}&per_page=100")).await?;
    all.extend(sources_of(&comments, "/created_at", "c"));
    if t.kind == MentionKind::Pr {
        let review_comments = newest_items(client, format!("{base}/pulls/{n}/comments?since={since}&per_page=100")).await?;
        all.extend(sources_of(&review_comments, "/created_at", "r"));
        let reviews = newest_items(client, format!("{base}/pulls/{n}/reviews?per_page=100")).await?;
        all.extend(sources_of(&reviews, "/submitted_at", "v"));
    }
    all.retain(|s| logic::mentions_login(&s.body, login));
    Ok(all)
}

/// A discussion row: GitHub's REST API gives no comments for it, only the thread.
/// Its marker is the notification thread, not its `updated_at`: every later
/// comment would make an opened row unread again. So a second mention on the
/// same discussion does not count again (the API cannot tell it apart).
fn discussion_row(account: &Account, t: &Thread) -> MentionRow {
    let html_url = t
        .subject_url
        .as_deref()
        .and_then(|u| u.strip_prefix("https://api.github.com/repos/"))
        .map(|rest| format!("https://github.com/{rest}"))
        .unwrap_or_else(|| format!("https://github.com/{}/{}/discussions", t.owner, t.repo));
    row(account, t, None, html_url, t.updated_at.clone(), format!("n{}", t.id))
}

fn row(account: &Account, t: &Thread, by: Option<&Source>, html_url: String, at: String, marker: String) -> MentionRow {
    let thread_key = t.key();
    MentionRow {
        key: logic::row_key(&account.id, &thread_key),
        thread_key,
        account_id: account.id.clone(),
        account_label: account.label.clone(),
        owner: t.owner.clone(),
        repo: t.repo.clone(),
        kind: t.kind,
        number: t.number,
        title: t.title.clone(),
        mentioner: by.map(|s| s.author.clone()),
        excerpt: by.map(|s| logic::excerpt(&s.body)),
        html_url,
        mentioned_at: at,
        marker,
        mapped: false,
        project_id: None,
        repo_id: None,
        run_id: None,
        run_project_id: None,
        muted: false,
        opened: false,
    }
}

/// The rows of one account's threads.
async fn account_rows(
    client: &Octocrab,
    account: &Account,
    threads: Vec<Thread>,
    own_logins: &HashSet<String>,
    memory: &FetchMemory,
    now: DateTime<Utc>,
) -> Vec<MentionRow> {
    let window_start = now - Duration::hours(logic::WINDOW_HOURS);
    let since = since_param(now);
    let in_window = |t: &Thread| {
        DateTime::parse_from_rfc3339(&t.updated_at).is_ok_and(|at| at.with_timezone(&Utc) >= window_start)
    };
    let mut rows: Vec<MentionRow> = threads
        .iter()
        .filter(|t| t.kind == MentionKind::Discussion && t.reason == "mention" && in_window(t))
        .map(|t| discussion_row(account, t))
        .collect();
    // Every issue / PR thread, whatever its reason: GitHub's reason priority can
    // hide a direct mention behind `assign` or `review_requested`.
    let mut candidates: Vec<Thread> = threads.into_iter().filter(|t| t.kind != MentionKind::Discussion).collect();
    candidates.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    candidates.truncate(MAX_THREADS);
    let read = futures_util::stream::iter(candidates)
        .map(|t| {
            let (key, since) = (t.key(), since.as_str());
            async move {
                let known = memory.memo(&account.id, &key);
                let fresh = match &known {
                    Some(m) if m.updated_at == t.updated_at => None,
                    _ => Some(read_sources(client, &t, &account.username, since).await),
                };
                let memo = match fresh {
                    None => known,
                    Some(Ok(sources)) => Some(Memo { updated_at: t.updated_at.clone(), sources }),
                    Some(Err(error)) => {
                        tracing::warn!(event = "github_mentions_thread_failed", thread = %key, %error);
                        known
                    }
                };
                (t, key, memo)
            }
        })
        .buffer_unordered(THREADS_IN_FLIGHT)
        .collect::<Vec<_>>()
        .await;
    let mut kept = Vec::new();
    for (t, key, memo) in read {
        let Some(memo) = memo else { continue };
        if let Some(s) = logic::pick_mention(&memo.sources, &account.username, own_logins, window_start) {
            let at = s.created_at.to_rfc3339_opts(SecondsFormat::Secs, true);
            rows.push(row(account, &t, Some(s), s.html_url.clone(), at, s.marker.clone()));
        }
        kept.push((key, memo));
    }
    memory.replace_memo(&account.id, kept);
    rows
}

#[derive(Debug)]
pub(super) enum AccountOutcome {
    /// No PAT stored: left out without a warning.
    Skipped,
    Failed(MentionAccountError),
    Fetched(Vec<MentionRow>),
}

fn account_error(account: &Account, code: Option<&str>, message: String) -> AccountOutcome {
    AccountOutcome::Failed(MentionAccountError {
        account_id: account.id.clone(),
        account_label: account.label.clone(),
        code: code.map(str::to_string),
        message,
    })
}

/// How a round reaches GitHub: the PAT check and the per-account client
/// (`secrets` / `github::client_for_account` in the app, a fake server in tests).
pub(super) struct Access<P, C> {
    pub has_pat: P,
    pub client_for: C,
}

/// What the blocking part of `fetch_one` found, in the order it checks.
enum Reach {
    NoPat,
    NoScope,
    Client(Result<Octocrab, String>),
}

async fn fetch_one<P, C>(
    account: Account,
    own_logins: &HashSet<String>,
    memory: &FetchMemory,
    now: DateTime<Utc>,
    access: &Access<P, C>,
) -> AccountOutcome
where
    P: Fn(&str) -> bool + Clone + Send + 'static,
    C: Fn(&str) -> Result<Octocrab, String> + Clone + Send + 'static,
{
    // Scopes are re-read from the DB every round, so a Validate in Settings applies at once.
    let scoped = logic::has_notifications_scope(account.scopes.as_deref());
    let (id, has_pat, client_for) = (account.id.clone(), access.has_pat.clone(), access.client_for.clone());
    // The PAT check and the client read the Keychain, which waits behind a macOS prompt: on an async
    // worker the round's deadline could not fire while the refresh lock stays held.
    let reach = tokio::task::spawn_blocking(move || match has_pat(&id) {
        false => Reach::NoPat,
        true if !scoped => Reach::NoScope,
        true => Reach::Client(client_for(&id)),
    })
    .await;
    let client = match reach {
        Ok(Reach::NoPat) => return AccountOutcome::Skipped,
        Ok(Reach::NoScope) => {
            return account_error(&account, Some(SCOPE_CODE), "The token lacks the notifications scope".to_string())
        }
        Ok(Reach::Client(Ok(c))) => c,
        Ok(Reach::Client(Err(e))) => return account_error(&account, None, e),
        Err(e) => {
            tracing::warn!(event = "github_mentions_keychain_task_failed", account_id = %account.id, error = %e);
            return account_error(&account, None, "Reading the GitHub token did not finish".to_string());
        }
    };
    match read_threads(&client, &account.id, memory, now).await {
        Ok(threads) => AccountOutcome::Fetched(account_rows(&client, &account, threads, own_logins, memory, now).await),
        Err(r) => account_error(&account, r.code, r.message),
    }
}

/// Validated accounts (username present) with their stored scopes, oldest first.
pub(super) async fn load_accounts(db: &Db) -> Result<Vec<Account>, String> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, label, username, scopes FROM github_accounts \
         WHERE username IS NOT NULL AND username != '' ORDER BY created_at ASC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|(id, label, username, scopes)| Account { id, label, username, scopes }).collect())
}

/// Fill `mapped`, `project_id`, `repo_id`: the first tracked repo of a live
/// project with that owner/repo (case-insensitive), as the PR Inbox does.
pub(super) fn map_projects(rows: &mut [MentionRow], repos: Vec<RepoRow>) {
    let mut by_name: HashMap<(String, String), RepoRow> = HashMap::new();
    for r in repos {
        by_name.entry((r.github_owner.to_lowercase(), r.github_repo.to_lowercase())).or_insert(r);
    }
    for row in rows {
        if let Some(r) = by_name.get(&(row.owner.to_lowercase(), row.repo.to_lowercase())) {
            row.mapped = true;
            row.project_id = Some(r.project_id.clone());
            row.repo_id = Some(r.id.clone());
        }
    }
}

/// Every account's mention rows (newest first, mapped to projects) and the
/// accounts that failed; a failing account never fails the round.
pub(super) async fn fetch_mentions<P, C>(
    db: &Db,
    memory: &FetchMemory,
    now: DateTime<Utc>,
    access: Access<P, C>,
) -> Result<MentionsResult, String>
where
    P: Fn(&str) -> bool + Clone + Send + 'static,
    C: Fn(&str) -> Result<Octocrab, String> + Clone + Send + 'static,
{
    let accounts = load_accounts(db).await?;
    memory.keep_accounts(&accounts.iter().map(|a| a.id.as_str()).collect());
    let own_logins: HashSet<String> = accounts.iter().map(|a| a.username.to_lowercase()).collect();
    let (own, access) = (&own_logins, &access);
    let outcomes: Vec<AccountOutcome> = futures_util::stream::iter(accounts)
        .map(|a| fetch_one(a, own, memory, now, access))
        .buffered(ACCOUNTS_IN_FLIGHT)
        .collect()
        .await;
    let mut result = MentionsResult::default();
    for outcome in outcomes {
        match outcome {
            AccountOutcome::Skipped => {}
            AccountOutcome::Failed(e) => result.errors.push(e),
            AccountOutcome::Fetched(rows) => result.rows.extend(rows),
        }
    }
    // RFC 3339 UTC strings compare in time order.
    result.rows.sort_by(|a, b| b.mentioned_at.cmp(&a.mentioned_at));
    if !result.rows.is_empty() {
        map_projects(&mut result.rows, crate::pr_inbox::link::load_repos(db).await?);
    }
    Ok(result)
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
pub(crate) mod tests;
