//! "Check with AI": one `analyze_issue` / `review_pr` run per row, in the
//! project that tracks the repo, pinned to the tagged GitHub account and with
//! its task file fetched by that account. The run's engine is whatever the
//! existing rules give (project default, else the global `default_engine`);
//! the screen starts it with [`CHECK_PROMPT`] like any issue / PR run, so
//! Claude and Codex get the same first message.
//!
//! The row comes from the cache by its key only: account, project, repo and
//! number never come from the window.

use super::logic::CHECK_PROMPT;
use super::types::{MentionCheck, MentionKind, MentionRow};
use super::{rebroadcast, redecorate, store, GithubMentionsState, MentionsEvents, MENTIONS_FEATURE, NOT_FOUND};
use crate::commands::github_issue_markdown::build_issue_markdown;
use crate::db::Db;
use crate::features;
use octocrab::Octocrab;
use std::collections::HashSet;
use std::future::Future;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// The run a row asks for.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RunPlan {
    Issue { project_id: String, repo_id: String, number: u64, account_id: String },
    Pr { project_id: String, repo_id: String, number: u64, account_id: String, title: String },
}

impl RunPlan {
    fn project_id(&self) -> &str {
        match self {
            RunPlan::Issue { project_id, .. } | RunPlan::Pr { project_id, .. } => project_id,
        }
    }
}

/// `PR #12 · @alice · Fix the parser`, like a PR Inbox review.
fn pr_title(row: &MentionRow, number: u64) -> String {
    let who = row.mentioner.as_deref().map(|m| format!("@{m}"));
    [Some(format!("PR #{number}")), who, Some(row.title.trim().to_string())]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The run `row` asks for, or why it cannot have one.
pub(super) fn plan(row: &MentionRow) -> Result<RunPlan, String> {
    if row.kind == MentionKind::Discussion {
        return Err("discussion_no_ai: AI check is not available for discussions.".to_string());
    }
    let (Some(project_id), Some(repo_id), Some(number), true) = (row.project_id.clone(), row.repo_id.clone(), row.number, row.mapped)
    else {
        return Err("repo_not_mapped: This repo is not in any project.".to_string());
    };
    let account_id = row.account_id.clone();
    Ok(match row.kind {
        MentionKind::Pr => RunPlan::Pr { title: pr_title(row, number), project_id, repo_id, number, account_id },
        _ => RunPlan::Issue { project_id, repo_id, number, account_id },
    })
}

/// A row's place in the in-flight set, released when the start ends (also on error).
struct Checking<'a> {
    set: &'a Mutex<HashSet<String>>,
    key: String,
}

impl<'a> Checking<'a> {
    fn take(set: &'a Mutex<HashSet<String>>, key: &str) -> Option<Self> {
        set.lock().ok()?.insert(key.to_string()).then(|| Checking { set, key: key.to_string() })
    }
}

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        if let Ok(mut set) = self.set.lock() {
            set.remove(&self.key);
        }
    }
}

/// Check with AI on the cached row `key`: its linked live run (goal None), else
/// a new run from `create` (its id), linked before the goal is returned so a
/// start that fails leaves "View session" instead of a second run.
pub(super) async fn check_with<F, Fut>(
    state: &GithubMentionsState,
    events: &dyn MentionsEvents,
    db: &Db,
    key: &str,
    create: F,
) -> Result<MentionCheck, String>
where
    F: FnOnce(RunPlan) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    features::require(db, MENTIONS_FEATURE).await?;
    let _checking = Checking::take(&state.checking, key)
        .ok_or("check_in_progress: An AI check of this mention is already starting.")?;
    let row = redecorate(state, db).await?.and_then(|c| c.rows.into_iter().find(|r| r.key == key)).ok_or(NOT_FOUND)?;
    if let (Some(run_id), Some(project_id)) = (row.run_id.clone(), row.run_project_id.clone()) {
        store::mark_opened(db, &row.key, &row.marker).await?;
        rebroadcast(state, events, db).await?;
        return Ok(MentionCheck { run_id, project_id, goal: None });
    }
    let plan = plan(&row)?;
    let project_id = plan.project_id().to_string();
    let run_id = create(plan).await?;
    if let Err(error) = store::link_run(db, &row.key, &run_id).await {
        drop_unlinked(db, &run_id).await;
        return Err(error);
    }
    store::mark_opened(db, &row.key, &row.marker).await?;
    rebroadcast(state, events, db).await?;
    Ok(MentionCheck { run_id, project_id, goal: Some(CHECK_PROMPT.to_string()) })
}

/// Delete the run `create` just made when it could not be linked: kept, the next
/// click would make a second one. It is still `fetched`, so nothing uses it yet.
async fn drop_unlinked(db: &Db, run_id: &str) {
    let deleted = sqlx::query("DELETE FROM runs WHERE id = ? AND status = 'fetched'").bind(run_id).execute(db).await;
    if let Err(error) = deleted {
        tracing::warn!(event = "github_mentions_unlinked_run_kept", run_id, %error);
    }
}

/// Create the run of `plan` with the tagged account's token.
pub(super) async fn create_run(app: &AppHandle, db: &Db, plan: RunPlan) -> Result<String, String> {
    match plan {
        RunPlan::Issue { project_id, repo_id, number, account_id } => {
            let client = crate::github::client_for_account(&account_id).map_err(|e| e.to_string())?;
            create_issue_run(db, &client, &project_id, &repo_id, number, &account_id).await
        }
        RunPlan::Pr { project_id, repo_id, number, account_id, title } => {
            let pr = crate::commands::github::fetch_pr(
                app.state::<Db>(),
                project_id,
                repo_id,
                number,
                None,
                Some(true),
                Some(title),
                Some(account_id),
            );
            pr.await.map(|run| run.id)
        }
    }
}

/// An `analyze_issue` run like `fetch_issue`'s, but fetched with `client` (the
/// tagged account) and pinned to `account_id`. Returns its id.
pub(super) async fn create_issue_run(
    db: &Db,
    client: &Octocrab,
    project_id: &str,
    repo_id: &str,
    number: u64,
    account_id: &str,
) -> Result<String, String> {
    let project_path: String = sqlx::query_scalar("SELECT path FROM projects WHERE id = ? AND deleted_at IS NULL")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Project not found")?;
    let (owner, repo): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT github_owner, github_repo FROM repos WHERE id = ? AND project_id = ? AND deleted_at IS NULL")
            .bind(repo_id)
            .bind(project_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Repo not found")?;
    let (Some(owner), Some(repo)) = (owner, repo) else { return Err("Repo has no GitHub owner/repo configured".into()) };

    let md = build_issue_markdown(client, &owner, &repo, number).await?;
    let slug = crate::gitlab::repo_slug("github", &owner, &repo, repo_id);
    let file = crate::gitlab::TaskLocation { project_path: &project_path, repo_slug: &slug, provider: "github" }
        .file("analyze_issue", number);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, &md).map_err(|e| e.to_string())?;

    // The project's default engine, else the global one: Claude or Codex alike.
    let engine = crate::commands::session_defaults::default_engine(db, project_id).await;
    let run_id = uuid::Uuid::new_v4().to_string();
    let path = file.to_string_lossy().to_string();
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, input_path, output_path, created_at, github_account_id) \
         VALUES (?, ?, ?, 'analyze_issue', ?, 'fetched', ?, ?, ?, ?, ?)",
    )
    .bind(&run_id)
    .bind(project_id)
    .bind(repo_id)
    .bind(number as i64)
    .bind(&engine)
    .bind(&path)
    .bind(&path)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(account_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(run_id)
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
