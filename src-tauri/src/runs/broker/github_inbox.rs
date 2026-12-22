//! The built-in MCP server's GitHub lists: `pr_inbox_list`, `pr_review_history`
//! and `mentions_list` (`sidecar-mcp/lib/github-inbox-tools.mjs`).
//!
//! The lists are the app's PR Inbox and Mentions caches, fetched with the
//! user's tokens inside the app; a reply carries only the rows of the run's own
//! project's repos, never a token. Read-only. A list older than [`MAX_AGE`] is
//! fetched again through the screens' own single-flight round, waited on for
//! at most [`AGENT_WAIT`]; a round that failed less than [`MAX_AGE`] ago is not
//! retried for an agent. Admission (a live run, its own secret, its own
//! project) is `run_secret::admit`, done before this; the switches are checked
//! again here, since the server's tool groups are only a client-side filter.
//!
//! Account labels go out only for the accounts linked to the project; any other
//! account reads as [`ANOTHER_ACCOUNT`]. Deny reasons are fixed texts: an
//! internal error is logged and answered with [`APP_DATA_UNREADABLE`]. Every
//! request is audited.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{audit, BrokerRequest, BrokerResponse};
use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use crate::features;
use crate::github_mentions::{self, CachedMentions, GithubMentionsState, MENTIONS_FEATURE};
use crate::pr_inbox::for_project::{self, ProjectInbox, NOT_A_PROJECT_REPO};
use crate::pr_inbox::{self, CachedPrInbox, PrInboxState};

pub const PR_INBOX_LIST: &str = "pr_inbox_list";
pub const PR_REVIEW_HISTORY: &str = "pr_review_history";
pub const MENTIONS_LIST: &str = "mentions_list";

/// The `argv` flag of `pr_inbox_list` that also lists PRs reviewed elsewhere.
pub const INCLUDE_REVIEWED_ELSEWHERE: &str = "include_reviewed_elsewhere";

/// A list older than this is fetched again (the poller's default period), and
/// a failed round is not retried for an agent before it.
const MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// How long an agent waits on a round; the sidecar gives up after 40 s.
const AGENT_WAIT: Duration = Duration::from_secs(30);
/// Rows per reply: one result stays far below the hosts' result limits.
const MAX_ROWS: usize = 50;

const APP_NOT_AVAILABLE: &str = "app not available";
pub(crate) const APP_DATA_UNREADABLE: &str = "the app could not read its data, try again";
pub(crate) const NOT_A_LIST_TOOL: &str = "not a GitHub list tool";
pub(crate) const PR_INBOX_OFF: &str = "PR Inbox is turned off in Settings → Features.";
pub(crate) const MENTIONS_OFF: &str = "Mentions are turned off in Settings → Features.";
pub(crate) const BAD_ARGS: &str = "repo must be owner/name and number a positive integer";
pub(crate) const STILL_LOADING: &str = "the list is still loading, try again in a minute";
pub(crate) const SLOW_NOTE: &str =
    "The refresh is taking long, so this is the last list; ask again in a minute.";
/// Stands for the label of an own account not linked to the run's project.
pub(crate) const ANOTHER_ACCOUNT: &str = "another of your accounts";

/// Whether `tool` is served here rather than by the command-policy path.
pub fn handles(tool: &str) -> bool {
    matches!(tool, PR_INBOX_LIST | PR_REVIEW_HISTORY | MENTIONS_LIST)
}

/// A list (None: no round succeeded yet) and a note when it is not a fresh one.
pub(crate) type Listed<T> = (Option<T>, Option<String>);

/// How long ago the last round ended, and its outcome (None: no round yet).
type LastRound = Option<(Duration, Result<(), String>)>;

/// Where the lists come from: the app's caches and rounds; a fake in tests.
#[async_trait]
pub(crate) trait Lists: Send + Sync {
    async fn pr_inbox(&self) -> Result<Listed<CachedPrInbox>, String>;
    async fn mentions(&self) -> Result<Listed<CachedMentions>, String>;
}

struct AppLists<'a> {
    app: &'a AppHandle,
    db: &'a Db,
}

#[async_trait]
impl Lists for AppLists<'_> {
    async fn pr_inbox(&self) -> Result<Listed<CachedPrInbox>, String> {
        let state = self.app.try_state::<PrInboxState>().ok_or(APP_NOT_AVAILABLE)?;
        let (cached, last) = (state.cached(), state.last_round());
        let (app, db) = (self.app.clone(), self.db.clone());
        let round = async move { pr_inbox::agent_round(&app, &db).await };
        latest(cached, last, round, AGENT_WAIT).await
    }

    async fn mentions(&self) -> Result<Listed<CachedMentions>, String> {
        let state = self.app.try_state::<GithubMentionsState>().ok_or(APP_NOT_AVAILABLE)?;
        let last = state.last_round();
        // With the mute flags saved since the round, as the screen reads it.
        let cached = github_mentions::read_cache(self.db, state.inner())
            .await
            .map_err(unreadable)?;
        let (app, db) = (self.app.clone(), self.db.clone());
        let round = async move { github_mentions::app_round(&app, &db).await };
        latest(cached, last, round, AGENT_WAIT).await
    }
}

/// The note for a failed round: the error can carry GitHub's text, so it goes
/// out as data (fenced by the sidecar), never as the deny reason.
fn failed_note(had_list: bool, error: &dyn std::fmt::Display) -> String {
    match had_list {
        true => format!("The refresh failed, so this is the last list: {error}"),
        false => format!("The list could not be fetched: {error}"),
    }
}

/// The list to serve. Within [`MAX_AGE`] of the last round no new round runs:
/// a success serves `cached`; a failure serves `cached` (None before any
/// success) with its error as the note, so a failing GitHub is not hit on
/// every agent call. Else a new `round`, spawned so a slow one is not cancelled
/// for the screens: past `wait`, the last list with a note, or "still loading"
/// without one; a failure, the last list (or None) with the note.
async fn latest<T: Send + 'static>(
    cached: Option<T>,
    last_round: LastRound,
    round: impl Future<Output = Result<T, String>> + Send + 'static,
    wait: Duration,
) -> Result<Listed<T>, String> {
    let had_list = cached.is_some();
    match last_round {
        Some((age, Err(error))) if age < MAX_AGE => return Ok((cached, Some(failed_note(had_list, &error)))),
        Some((age, Ok(()))) if age < MAX_AGE && had_list => return Ok((cached, None)),
        _ => {}
    }
    match tokio::time::timeout(wait, tokio::spawn(round)).await {
        Ok(Ok(Ok(fresh))) => Ok((Some(fresh), None)),
        Ok(Ok(Err(error))) => Ok((cached, Some(failed_note(had_list, &error)))),
        Ok(Err(join)) => Ok((cached, Some(failed_note(had_list, &join)))),
        Err(_) if had_list => Ok((cached, Some(SLOW_NOTE.to_string()))),
        Err(_) => Err(STILL_LOADING.to_string()),
    }
}

/// An internal error (database, task) is logged; the reply gets one fixed text.
fn unreadable(error: impl std::fmt::Display) -> String {
    tracing::warn!(event = "github_inbox_failed", %error);
    APP_DATA_UNREADABLE.to_string()
}

/// `label` when `account_id` is linked to the project, else [`ANOTHER_ACCOUNT`].
fn account_label<'a>(linked: &HashMap<String, String>, account_id: &str, label: &'a str) -> &'a str {
    if linked.contains_key(account_id) {
        label
    } else {
        ANOTHER_ACCOUNT
    }
}

/// Errors of the accounts linked to the project, by label and message; the
/// other accounts' failures only counted (the list may miss their PRs).
fn account_errors<'a>(
    errors: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
    linked: &HashMap<String, String>,
) -> (Vec<Value>, usize) {
    let mut listed = Vec::new();
    let mut others = 0;
    for (id, label, message) in errors {
        match linked.contains_key(id) {
            true => listed.push(json!({ "account": label, "message": message })),
            false => others += 1,
        }
    }
    (listed, others)
}

pub async fn process(req: BrokerRequest, db: &Db, app: Option<&AppHandle>) -> BrokerResponse {
    let outcome = match app {
        Some(app) => answer(&req, db, &AppLists { app, db }).await,
        None => Err(APP_NOT_AVAILABLE.to_string()),
    };
    let run_id = req.run_id.as_deref().unwrap_or("?");
    match outcome {
        Ok(data) => {
            audit::audit_request(run_id, &req.tool, &req.argv, "allow", None);
            BrokerResponse { decision: "allow".into(), data: Some(data), ..Default::default() }
        }
        Err(reason) => {
            audit::audit_request(run_id, &req.tool, &req.argv, "deny", Some(&reason));
            BrokerResponse::deny(reason)
        }
    }
}

/// The reply's `data` for an admitted request. `listed: false` means no list
/// could be fetched yet: nothing is known, which is not an empty list.
pub(crate) async fn answer(req: &BrokerRequest, db: &Db, lists: &dyn Lists) -> Result<Value, String> {
    if !features::is_on(db, PR_INBOX_FEATURE).await {
        return Err(PR_INBOX_OFF.to_string());
    }
    let project = req.project_id.as_str();
    match req.tool.as_str() {
        PR_INBOX_LIST => {
            let include = req.argv.iter().any(|a| a == INCLUDE_REVIEWED_ELSEWHERE);
            let (cached, note) = lists.pr_inbox().await?;
            let listed = cached.is_some();
            let (items, errors, fetched_at) = match cached {
                Some(c) => (c.result.items, c.result.errors, Some(c.fetched_at)),
                None => (Vec::new(), Vec::new(), None),
            };
            let inbox = for_project::inbox_for_project(db, project, items, include)
                .await
                .map_err(unreadable)?;
            let linked = for_project::project_accounts(db, project).await.map_err(unreadable)?;
            let errors = account_errors(
                errors.iter().map(|e| (&*e.account_id, &*e.account_label, &*e.message)),
                &linked,
            );
            let mut data = pr_inbox_data(inbox, &linked, errors);
            data["listed"] = listed.into();
            data["fetched_at"] = json!(fetched_at);
            data["note"] = json!(note);
            Ok(data)
        }
        PR_REVIEW_HISTORY => {
            let (owner, name, number) = history_args(&req.argv).ok_or(BAD_ARGS)?;
            let sessions = for_project::review_history(db, project, owner, name, number)
                .await
                .map_err(|e| if e == NOT_A_PROJECT_REPO { e } else { unreadable(e) })?;
            Ok(json!({ "repo": format!("{owner}/{name}"), "number": number, "sessions": sessions }))
        }
        MENTIONS_LIST => {
            if !features::is_on(db, MENTIONS_FEATURE).await {
                return Err(MENTIONS_OFF.to_string());
            }
            let (cached, note) = lists.mentions().await?;
            let listed = cached.is_some();
            let (rows, errors, fetched_at) = match cached {
                Some(c) => (c.rows, c.errors, Some(c.fetched_at)),
                None => (Vec::new(), Vec::new(), None),
            };
            let names = for_project::repo_names(db, project).await.map_err(unreadable)?;
            let linked = for_project::project_accounts(db, project).await.map_err(unreadable)?;
            let rows: Vec<Value> = rows
                .iter()
                .filter(|r| !r.muted && names.contains(&(r.owner.to_lowercase(), r.repo.to_lowercase())))
                .map(|r| {
                    let session = r.run_id.as_ref().filter(|_| r.run_project_id.as_deref() == Some(project));
                    json!({
                        "repo": format!("{}/{}", r.owner, r.repo),
                        "kind": r.kind,
                        "number": r.number,
                        "title": r.title,
                        "mentioner": r.mentioner,
                        "excerpt": r.excerpt,
                        "url": r.html_url,
                        "mentioned_at": r.mentioned_at,
                        "account": account_label(&linked, &r.account_id, &r.account_label),
                        "session_id": session,
                    })
                })
                .collect();
            let (errors, others) = account_errors(
                errors.iter().map(|e| (&*e.account_id, &*e.account_label, &*e.message)),
                &linked,
            );
            let (mentions, more) = capped(rows);
            Ok(json!({
                "listed": listed,
                "fetched_at": fetched_at,
                "note": note,
                "more": more,
                "errors": errors,
                "other_accounts_failed": others,
                "mentions": mentions,
            }))
        }
        _ => Err(NOT_A_LIST_TOOL.to_string()),
    }
}

fn pr_inbox_data(
    inbox: ProjectInbox,
    linked: &HashMap<String, String>,
    (errors, others): (Vec<Value>, usize),
) -> Value {
    // `reviewed_elsewhere_by` holds a label, not an id: shown only when it is
    // one of the project's own accounts.
    let labels: HashSet<&str> = linked.values().map(String::as_str).collect();
    let prs: Vec<Value> = inbox
        .items
        .iter()
        .map(|i| {
            let elsewhere = i.stats.reviewed_elsewhere_by.as_deref().map(|by| match labels.contains(by) {
                true => by,
                false => ANOTHER_ACCOUNT,
            });
            json!({
                "repo": format!("{}/{}", i.owner, i.repo),
                "number": i.number,
                "title": i.title,
                "author": i.author_login,
                "url": i.html_url,
                "draft": i.draft,
                "additions": i.stats.additions,
                "deletions": i.stats.deletions,
                "changed_files": i.stats.changed_files,
                "ci_state": i.stats.ci_state,
                "review_decision": i.stats.review_decision,
                "review_status": for_project::review_status(i),
                "session_id": i.existing_run_id,
                "reviewed_elsewhere_by": elsewhere,
            })
        })
        .collect();
    let (prs, more) = capped(prs);
    json!({
        "more": more,
        "held_back_reviewed_elsewhere": inbox.held_back,
        "errors": errors,
        "other_accounts_failed": others,
        "prs": prs,
    })
}

/// The first [`MAX_ROWS`] rows and how many were left out.
fn capped(mut rows: Vec<Value>) -> (Vec<Value>, usize) {
    let more = rows.len().saturating_sub(MAX_ROWS);
    rows.truncate(MAX_ROWS);
    (rows, more)
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// `["owner/name", "<n>"]` → its parts; anything else → None.
fn history_args(argv: &[String]) -> Option<(&str, &str, u64)> {
    let [repo, number] = argv else { return None };
    let (owner, name) = repo.split_once('/')?;
    let number: u64 = number.parse().ok().filter(|n| *n > 0)?;
    (is_name(owner) && is_name(name)).then_some((owner, name, number))
}

#[cfg(test)]
#[path = "github_inbox_tests.rs"]
mod tests;
