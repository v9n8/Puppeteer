//! Auto-set Done (TU-12): after each poller round, when [`AUTO_DONE_KEY`] is
//! "true", runs whose GitHub PR ended get the Done flag — a review (or reading
//! guide) when its PR is merged or closed, a session when its PR is merged.
//! The user's own flag choice is never overridden (`decide`), and the round
//! tells every window what it changed ([`AUTO_DONE_EVENT`]) so one can offer Undo.
//!
//! A session's PR is the one created from the app's commit dialog
//! ([`link_created_pr`]), else the one GitHub lists for the branch its last
//! turn ended on (`branch`). GitHub only; GitLab is not supported yet.
//!
//! Not exposed to the phone controller: no remote path writes [`AUTO_DONE_KEY`].

mod accounts;
mod branch;
mod candidates;
mod decide;
mod github;
#[cfg(test)]
mod tests;

pub(crate) use branch::note_turn_end;

use crate::db::Db;
use candidates::Candidate;
use chrono::{DateTime, Utc};
use decide::{Decision, PrFacts};
use github::{Answer, Ask};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// "true" turns auto-Done on; anything else (or unset) is off. Portable.
pub const AUTO_DONE_KEY: &str = "pr_inbox.auto_done";
/// Broadcast with an [`AutoDone`] when a round tagged at least one run.
pub const AUTO_DONE_EVENT: &str = "pr-inbox://auto-done";
/// Cap on the GitHub calls of one pass (the HTTP client timeouts bound each
/// call). Only the calls: the writes that follow always finish and are announced.
const ASK_TIMEOUT: Duration = Duration::from_secs(120);

/// Kept for the app run, in `PrInboxState`.
#[derive(Default)]
pub(crate) struct AutoDoneState {
    /// Merged PRs by `owner/repo#n`: GitHub will not change them, so they are asked once.
    ended: std::sync::Mutex<HashMap<String, PrFacts>>,
    /// The missing Done flag is logged once per app run, not every round.
    warned_no_done: AtomicBool,
    /// Questions no account could answer, logged once per app run.
    warned_unseen: std::sync::Mutex<HashSet<String>>,
}

impl AutoDoneState {
    fn ended(&self) -> HashMap<String, PrFacts> {
        self.ended.lock().map(|m| m.clone()).unwrap_or_default()
    }

    fn remember(&self, known: &HashMap<String, PrFacts>) {
        if let Ok(mut ended) = self.ended.lock() {
            ended.extend(known.iter().filter(|(_, f)| f.is_final()).map(|(k, f)| (k.clone(), f.clone())));
        }
    }

    /// Warn once per question that no account could answer ([`accounts::unseen`]).
    fn warn_unseen(&self, unseen: &[&Ask]) {
        for question in unseen {
            let pr = question.label();
            let first = self.warned_unseen.lock().map(|mut w| w.insert(pr.clone())).unwrap_or(false);
            if first {
                tracing::warn!(event = "auto_done_pr_unseen", %pr, "no GitHub account of the project could read it");
            }
        }
    }
}

/// One run a round tagged, with its flag before (None = "No flag") for Undo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Applied {
    pub run_id: String,
    pub project_id: String,
    pub previous_flag_id: Option<String>,
}

/// What a round did: the [`AUTO_DONE_EVENT`] payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct AutoDone {
    pub done_flag_id: String,
    pub runs: Vec<Applied>,
}

fn pr_key(repo: &str, number: i64) -> String {
    format!("{}#{number}", repo.to_ascii_lowercase())
}

/// The question a run needs answered; None when its PR is already merged
/// (cached) or it has neither a PR nor a branch.
fn ask_of(run: &Candidate, known: &HashMap<String, PrFacts>) -> Option<Ask> {
    match (run.pr_number, run.git_branch.as_deref()) {
        (Some(number), _) if known.contains_key(&pr_key(&run.pr_repo, number)) => None,
        (Some(number), _) => Some(Ask::Pr { repo: run.pr_repo.clone(), number }),
        (None, Some(branch)) if !branch.is_empty() => Some(Ask::Branch { repo: run.pr_repo.clone(), branch: branch.to_string() }),
        (None, _) => None,
    }
}

async fn is_on(db: &Db) -> bool {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(AUTO_DONE_KEY)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    raw.as_deref() == Some("true")
}

/// [`run_round`] when the setting is on; off asks GitHub nothing and changes nothing.
pub(crate) async fn round_if_on<A, Fut>(db: &Db, state: &AutoDoneState, ask: A, now: DateTime<Utc>) -> Result<Option<AutoDone>, String>
where
    A: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if !is_on(db).await {
        return Ok(None);
    }
    run_round(db, state, ask, now).await
}

/// One pass: load the candidates, ask GitHub (`ask(account_id, payload)`),
/// link the sessions whose branch PR was found, then tag every eligible run
/// (all runs of one PR in the same pass). None when the Done flag is gone.
pub(crate) async fn run_round<A, Fut>(db: &Db, state: &AutoDoneState, ask: A, now: DateTime<Utc>) -> Result<Option<AutoDone>, String>
where
    A: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let Some(done) = candidates::done_flag_id(db).await? else {
        if !state.warned_no_done.swap(true, Ordering::Relaxed) {
            tracing::warn!(event = "auto_done_no_done_flag", "no Done flag (deleted): nothing is auto-set until it is restored");
        }
        return Ok(None);
    };
    let mut runs = candidates::load(db, &done, now).await?;
    let mut known = state.ended();
    let mut enabled: HashMap<String, Vec<String>> = HashMap::new();
    let mut questions: BTreeMap<Ask, Vec<String>> = BTreeMap::new();
    for run in &runs {
        let Some(question) = ask_of(run, &known) else { continue };
        if !enabled.contains_key(&run.project_id) {
            let ids = match crate::runs::broker::token::github_accounts_for(db, &run.project_id, None).await {
                Ok(accounts) => accounts.into_iter().map(|a| a.id).collect(),
                Err(error) => {
                    tracing::warn!(event = "auto_done_accounts_failed", project_id = %run.project_id, %error);
                    Vec::new()
                }
            };
            enabled.insert(run.project_id.clone(), ids);
        }
        let others = enabled.get(&run.project_id).map(Vec::as_slice).unwrap_or_default();
        let order = accounts::account_order(run.pinned_account.as_deref(), run.default_account.as_deref(), others);
        accounts::merge(questions.entry(question).or_default(), order.iter().map(String::as_str));
    }
    let (mut answers, mut tried) = (HashMap::new(), HashMap::new());
    let asking = accounts::ask_with_fallback(&ask, &questions, &mut answers, &mut tried);
    let timed_out = tokio::time::timeout(ASK_TIMEOUT, asking).await.is_err();
    if timed_out {
        tracing::warn!(event = "auto_done_github_timed_out", answered = answers.len(), asked = questions.len());
    }
    state.warn_unseen(&accounts::unseen(&questions, &answers, &tried, timed_out));
    for run in runs.iter_mut() {
        let Some(question) = ask_of(run, &known) else { continue };
        match answers.get(&question) {
            Some(Answer::Pr(facts)) => {
                known.insert(pr_key(&run.pr_repo, facts.number), facts.clone());
            }
            Some(Answer::Branch { default_branch, nodes }) => {
                let Some(facts) = decide::pick_branch_pr(run, default_branch.as_deref(), nodes) else { continue };
                if let Err(error) = candidates::link(db, &run.id, facts.number, &facts.url).await {
                    tracing::warn!(event = "auto_done_link_failed", run_id = %run.id, %error);
                    continue;
                }
                run.pr_number = Some(facts.number);
                known.insert(pr_key(&run.pr_repo, facts.number), facts);
            }
            None => {}
        }
    }
    state.remember(&known);

    let mut applied = Vec::new();
    for run in &runs {
        let pr = run.pr_number.and_then(|n| known.get(&pr_key(&run.pr_repo, n)));
        if decide::decide(run, pr, &done) != Decision::Tag {
            continue;
        }
        match candidates::tag_done(db, run, &done).await {
            Ok(true) => applied.push(Applied {
                run_id: run.id.clone(),
                project_id: run.project_id.clone(),
                previous_flag_id: run.flag_id.clone(),
            }),
            Ok(false) => {}
            Err(error) => tracing::warn!(event = "auto_done_tag_failed", run_id = %run.id, %error),
        }
    }
    Ok(Some(AutoDone { done_flag_id: done, runs: applied }))
}

/// One GraphQL call as `account_id`, through the PR Inbox's client.
async fn ask_github(account_id: String, payload: Value) -> Result<Value, String> {
    let client = crate::github::client_for_account(&account_id).map_err(|e| e.to_string())?;
    client.graphql::<Value>(&payload).await.map_err(|e| e.to_string())
}

/// Poller hook, after each round: tag, log and broadcast. Never fails the round.
pub(crate) async fn after_round(app: &AppHandle, db: &Db, state: &AutoDoneState) {
    match round_if_on(db, state, ask_github, Utc::now()).await {
        Ok(Some(done)) if !done.runs.is_empty() => {
            tracing::info!(event = "auto_done_applied", count = done.runs.len());
            let _ = app.emit(AUTO_DONE_EVENT, &done);
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(event = "auto_done_failed", %error),
    }
}

/// The PR the commit dialog just created for session `run_id`: its exact link,
/// stored whatever the setting (the Board shows it). Never fails the command.
pub(crate) async fn link_created_pr(db: &Db, run_id: &str, repo: &str, number: u64, url: &str, branch: &str) {
    let Ok(number) = i64::try_from(number) else { return };
    let stored = sqlx::query(
        "UPDATE runs SET pr_repo = ?, pr_number = ?, pr_url = ?, git_branch = ? WHERE id = ? AND type = 'session'",
    )
    .bind(repo)
    .bind(number)
    .bind(url)
    .bind(branch)
    .bind(run_id)
    .execute(db)
    .await;
    if let Err(error) = stored {
        tracing::warn!(event = "auto_done_link_created_failed", run_id = %run_id, %error);
    }
}
