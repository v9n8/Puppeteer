//! The runs auto-Done looks at, and its writes: the PR link it found, and the
//! Done flag, written only if nothing changed the flag since it was read.

use super::decide::parse_time;
use crate::db::Db;
use chrono::{DateTime, Duration, Utc};

/// A session not linked to a PR yet is looked up by branch while its last
/// activity is this recent.
pub(crate) const LINK_WINDOW_DAYS: i64 = 30;

/// A `review_pr` run or a session with a known GitHub repo, not on Done yet.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct Candidate {
    pub id: String,
    pub project_id: String,
    /// `runs.type`: `review_pr` or `session`.
    pub kind: String,
    pub status: String,
    pub flag_id: Option<String>,
    pub flag_set_at: Option<String>,
    /// `owner/repo` on GitHub.
    pub pr_repo: String,
    pub pr_number: Option<i64>,
    pub git_branch: Option<String>,
    /// The run's own GitHub account (a review's reviewer), tried first.
    pub pinned_account: Option<String>,
    /// The project's default GitHub account, tried next (then its other enabled ones).
    pub default_account: Option<String>,
    pub created_at: String,
    pub last_activity: String,
}

/// Live runs only: not trashed, no side chat, no worker, in a live project.
const LIVE: &str = "r.deleted_at IS NULL AND r.side_of_run_id IS NULL AND r.conductor_run_id IS NULL
    AND p.deleted_at IS NULL AND (r.flag_id IS NULL OR r.flag_id <> ?)";
const ACTIVITY: &str = "COALESCE(r.last_activity_at, r.finished_at, r.started_at, r.created_at)";

/// The Done flag, found by its key: the user may have renamed it. One in the Trash is none.
pub(crate) async fn done_flag_id(db: &Db) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT id FROM session_flags WHERE builtin_key = 'done' AND deleted_at IS NULL")
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}

/// Review runs of tracked GitHub repos (a GitLab repo has no `github_owner`),
/// linked sessions, and recent sessions with a branch to look up.
pub(crate) async fn load(db: &Db, done: &str, now: DateTime<Utc>) -> Result<Vec<Candidate>, String> {
    let reviews = format!(
        "SELECT r.id, r.project_id, r.type AS kind, r.status, r.flag_id, r.flag_set_at,
                rp.github_owner || '/' || rp.github_repo AS pr_repo, r.ref_number AS pr_number,
                NULL AS git_branch, r.github_account_id AS pinned_account, p.github_account_id AS default_account,
                r.created_at, {ACTIVITY} AS last_activity
         FROM runs r JOIN projects p ON p.id = r.project_id JOIN repos rp ON rp.id = r.repo_id
         WHERE r.type = 'review_pr' AND rp.provider = 'github' AND rp.github_owner IS NOT NULL
           AND rp.github_repo IS NOT NULL AND rp.deleted_at IS NULL AND r.ref_number IS NOT NULL AND {LIVE}"
    );
    let sessions = format!(
        "SELECT r.id, r.project_id, r.type AS kind, r.status, r.flag_id, r.flag_set_at, r.pr_repo,
                r.pr_number, r.git_branch, r.github_account_id AS pinned_account, p.github_account_id AS default_account,
                r.created_at, {ACTIVITY} AS last_activity
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.type = 'session' AND r.pr_repo IS NOT NULL
           AND (r.pr_number IS NOT NULL OR (r.git_branch IS NOT NULL AND r.git_branch <> '')) AND {LIVE}"
    );
    let mut out: Vec<Candidate> =
        sqlx::query_as(&reviews).bind(done).fetch_all(db).await.map_err(|e| e.to_string())?;
    let found: Vec<Candidate> = sqlx::query_as(&sessions).bind(done).fetch_all(db).await.map_err(|e| e.to_string())?;
    let since = now - Duration::days(LINK_WINDOW_DAYS);
    out.extend(
        found.into_iter().filter(|c| c.pr_number.is_some() || parse_time(&c.last_activity).is_some_and(|t| t >= since)),
    );
    Ok(out)
}

/// Store the PR found for a session's branch; a link already there wins.
pub(crate) async fn link(db: &Db, run_id: &str, number: i64, url: &str) -> Result<(), String> {
    sqlx::query("UPDATE runs SET pr_number = ?, pr_url = ? WHERE id = ? AND pr_number IS NULL")
        .bind(number)
        .bind(url)
        .bind(run_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Tag `run` with Done when its project may use the flag (`tag_run`'s rule: a
/// shared flag the project does not hide, or the project's own). Not
/// `tag_run` itself: the write only lands if the flag and its change time are
/// still the ones read and the run did not start meanwhile, so a change the
/// user makes during the round (even A → B → A) is never overwritten. Returns
/// whether the run was tagged.
pub(crate) async fn tag_done(db: &Db, run: &Candidate, done: &str) -> Result<bool, String> {
    let usable: Option<i64> = sqlx::query_scalar(
        "SELECT (f.project_id IS NULL OR f.project_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM project_hidden_flags h WHERE h.project_id = ?1 AND h.flag_id = f.id)
         FROM session_flags f WHERE f.id = ?2 AND f.deleted_at IS NULL",
    )
    .bind(&run.project_id)
    .bind(done)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    if usable != Some(1) {
        tracing::info!(event = "auto_done_flag_hidden", run_id = %run.id, project_id = %run.project_id);
        return Ok(false);
    }
    let written = sqlx::query(
        "UPDATE runs SET flag_id = ? WHERE id = ? AND flag_id IS ? AND flag_set_at IS ? AND status <> 'running'",
    )
    .bind(done)
    .bind(&run.id)
    .bind(run.flag_id.as_deref())
    .bind(run.flag_set_at.as_deref())
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(written.rows_affected() == 1)
}
