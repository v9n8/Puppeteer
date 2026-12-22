//! The PR Inbox as one project sees it, for the built-in MCP server's
//! `pr_inbox_list` and `pr_review_history` (served by `runs::broker::github_inbox`).
//!
//! The cache links a repo to its first project only (`link`), so the PRs of the
//! project's repos are linked again against this project: a repo two projects
//! track shows each one its own review, with the run status the database has now.
//! The review status and the reviewed-elsewhere rule are the PR Inbox screen's
//! (`reviewStatusOf` in `src/lib/prInboxFilters.ts`, `splitReviewedElsewhere` in
//! `src/lib/prInboxStats.ts`).
//!
//! A project may hold two clones of one GitHub repo (two `repos` rows): both
//! tools then read the review runs of every clone, and `pr_inbox_list` links a
//! PR to the newest of them, which `pr_review_history` lists first.

use super::link::{self, RepoRow};
use super::rereview;
use super::types::PrInboxItem;
use crate::db::Db;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One deny text whether the repo is tracked by another project or by none, so
/// the reply never tells which repos exist elsewhere.
pub(crate) const NOT_A_PROJECT_REPO: &str = "owner/name is not a repo of this project";

fn lower(owner: &str, repo: &str) -> (String, String) {
    (owner.to_lowercase(), repo.to_lowercase())
}

/// The project's repos with a GitHub remote (none when the project is deleted).
async fn project_repos(db: &Db, project_id: &str) -> Result<Vec<RepoRow>, String> {
    let mut repos = link::load_repos(db).await?;
    repos.retain(|r| r.project_id == project_id);
    Ok(repos)
}

/// `(owner, repo)` of the project's repos, lower-cased.
pub(crate) async fn repo_names(db: &Db, project_id: &str) -> Result<HashSet<(String, String)>, String> {
    Ok(project_repos(db, project_id).await?.iter().map(|r| lower(&r.github_owner, &r.github_repo)).collect())
}

/// The GitHub accounts linked to the project (id → label): enabled for it, its
/// default, or its reviewer account.
pub(crate) async fn project_accounts(
    db: &Db,
    project_id: &str,
) -> Result<HashMap<String, String>, String> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, label FROM github_accounts WHERE id IN (
             SELECT account_id FROM project_github_accounts WHERE project_id = ?1
             UNION SELECT github_account_id FROM projects WHERE id = ?1
             UNION SELECT github_reviewer_account_id FROM projects WHERE id = ?1)",
    )
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().collect())
}

/// What the screen shows for a PR of the project: `not_reviewed`, `running`,
/// `reviewed` or `needs_rereview`.
pub(crate) fn review_status(item: &PrInboxItem) -> &'static str {
    if item.existing_run_id.is_none() {
        return "not_reviewed";
    }
    match item.existing_run_status.as_deref() {
        Some("running") => "running",
        // Fetched but never started: nothing was reviewed yet.
        Some("fetched") => "not_reviewed",
        _ if item.needs_rereview => "needs_rereview",
        _ => "reviewed",
    }
}

pub(crate) struct ProjectInbox {
    /// In the cache's order.
    pub items: Vec<PrInboxItem>,
    /// PRs another own account already reviewed, left out.
    pub held_back: usize,
}

/// The cached PRs of the project's repos, linked to this project's latest
/// review run. A PR another own account already reviewed is held back unless
/// `include_reviewed_elsewhere`, or when it has new commits since its review.
pub(crate) async fn inbox_for_project(
    db: &Db,
    project_id: &str,
    items: Vec<PrInboxItem>,
    include_reviewed_elsewhere: bool,
) -> Result<ProjectInbox, String> {
    let repos = project_repos(db, project_id).await?;
    let names: HashSet<_> = repos.iter().map(|r| lower(&r.github_owner, &r.github_repo)).collect();
    let mut items: Vec<PrInboxItem> =
        items.into_iter().filter(|i| names.contains(&lower(&i.owner, &i.repo))).collect();
    for item in &mut items {
        item.existing_run_id = None;
        item.existing_run_status = None;
        item.guide_run_id = None;
        item.reviewed_head_sha = None;
        item.needs_rereview = false;
    }
    // `link_with` links a PR to the first row of its repo; the runs of every
    // clone are filed under that row, so the newest review of any clone wins.
    let mut first: HashMap<(String, String), String> = HashMap::new();
    let canonical: HashMap<String, String> = repos
        .iter()
        .map(|r| {
            let id = first.entry(lower(&r.github_owner, &r.github_repo)).or_insert_with(|| r.id.clone());
            (r.id.clone(), id.clone())
        })
        .collect();
    let every_clone: Vec<String> = canonical.keys().cloned().collect();
    let runs = |_matched: Vec<String>| async move {
        let mut runs = link::load_review_runs(db, every_clone).await?;
        for run in &mut runs {
            if let Some(id) = canonical.get(&run.repo_id) {
                run.repo_id = id.clone();
            }
        }
        Ok(runs)
    };
    let files = link::link_with(&mut items, move || async move { Ok(repos) }, runs).await?;
    rereview::flag_new_commits(&mut items, files).await;
    let listed = items.len();
    if !include_reviewed_elsewhere {
        items.retain(|i| i.stats.reviewed_elsewhere_by.is_none() || i.needs_rereview);
    }
    Ok(ProjectInbox { held_back: listed - items.len(), items })
}

/// One review session of a PR. No transcript: `session_read` reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ReviewSession {
    pub session_id: String,
    pub status: String,
    pub engine: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// The PR head its task file was fetched at; None when the file is gone or
    /// older than the key.
    pub head_sha: Option<String>,
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: String,
    status: String,
    engine: String,
    created_at: String,
    started_at: Option<String>,
    finished_at: Option<String>,
    input_path: Option<String>,
}

/// The review sessions of `owner/name#number` in the project, newest first.
/// A repo the project does not track is refused ([`NOT_A_PROJECT_REPO`]).
pub(crate) async fn review_history(
    db: &Db,
    project_id: &str,
    owner: &str,
    name: &str,
    number: u64,
) -> Result<Vec<ReviewSession>, String> {
    let wanted = lower(owner, name);
    let repo_ids: Vec<String> = project_repos(db, project_id)
        .await?
        .into_iter()
        .filter(|r| lower(&r.github_owner, &r.github_repo) == wanted)
        .map(|r| r.id)
        .collect();
    if repo_ids.is_empty() {
        return Err(NOT_A_PROJECT_REPO.to_string());
    }
    // Same filters as `link::load_review_runs`: a side chat copies its main
    // session's PR fields but is not a review of its own. A reading guide is
    // not a review either.
    let placeholders = vec!["?"; repo_ids.len()].join(", ");
    let sql = format!(
        "SELECT id, status, engine, created_at, started_at, finished_at, input_path FROM runs
         WHERE type = 'review_pr' AND project_id = ? AND ref_number = ?
           AND deleted_at IS NULL AND side_of_run_id IS NULL AND pr_purpose IS NULL
           AND repo_id IN ({placeholders})
         ORDER BY created_at DESC, id DESC"
    );
    let mut query = sqlx::query_as::<_, SessionRow>(&sql).bind(project_id).bind(number as i64);
    for id in &repo_ids {
        query = query.bind(id);
    }
    let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
    // Task files are read off the async runtime, like the round's re-review flag.
    tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|r| ReviewSession {
                head_sha: r.input_path.as_deref().filter(|p| !p.is_empty()).and_then(|p| rereview::reviewed_head_sha(Path::new(p))),
                session_id: r.id,
                status: r.status,
                engine: r.engine,
                created_at: r.created_at,
                started_at: r.started_at,
                finished_at: r.finished_at,
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "for_project_tests.rs"]
mod tests;
