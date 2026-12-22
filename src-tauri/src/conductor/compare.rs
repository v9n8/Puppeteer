//! Compare across models: one prompt on 2–4 engine / model pairs at once.
//!
//! Each member is a plain session (no Conductor role) with its own worktree
//! from the project's current `HEAD`, linked to the others by
//! `runs.compare_group_id`. Unlike a worker, a member never falls back to the
//! project folder: a project that cannot branch (not git, no commit yet) or the
//! worktree feature turned off refuses the whole group.
//!
//! The rows and worktrees are made up front, all or nothing ([`create_group`]);
//! each member then runs its project's Setup commands and starts on its own
//! ([`start_all`]), so one failure (kept in `runs.compare_error`) never stops
//! the others. Picking a member merges it like a worker ([`pick`]) and archives
//! the rest; the startup sweep then removes their worktrees
//! (`worktree::KEEPS_WORKTREE`).

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use super::worktree::{self, MergeOutcome};
use crate::commands::runs::StartRunPayload;
use crate::db::Db;
use crate::runs::RunRegistry;

pub(crate) const MIN_MEMBERS: usize = 2;
pub(crate) const MAX_MEMBERS: usize = 4;
/// Sent when a member's setup / start settled; payload `{ group_id }`.
pub const CHANGED_EVENT: &str = "compare:changed";

/// Members whose setup or start is under way, so the screen tells "starting"
/// from "never started" (the app quit meanwhile).
static STARTING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn starting() -> MutexGuard<'static, HashSet<String>> {
    STARTING.lock().unwrap_or_else(|e| e.into_inner())
}

fn err(e: sqlx::Error) -> String {
    e.to_string()
}

/// One engine / model pair the user asked for.
#[derive(Debug, Clone, Deserialize)]
pub struct MemberSpec {
    pub engine: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

/// A member made by [`create_group`], ready to start.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    pub id: String,
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub prompt: String,
    pub worktree: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct CompareAccounts {
    pub claude: Option<String>,
    pub codex: Option<String>,
}

/// What the start form needs before the user starts a group.
#[derive(Debug, Serialize)]
pub struct ComparePrep {
    /// `"feature_off"` or `"not_git"` (no commit yet included); None = can start.
    pub unavailable: Option<&'static str>,
    /// The label of the account each engine would start on; None = the CLI's own login.
    pub accounts: CompareAccounts,
}

#[derive(Debug, Serialize)]
pub struct CompareStarted {
    pub group_id: String,
    pub run_ids: Vec<String>,
}

/// One column of the Compare screen.
#[derive(Debug, Serialize)]
pub struct CompareMember {
    pub id: String,
    pub project_id: String,
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub status: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub archived_at: Option<String>,
    pub worktree_path: Option<String>,
    pub compare_error: Option<String>,
    pub starting: bool,
    /// None when no usage row has a price (a Codex run), never 0 for "unknown".
    pub cost_usd: Option<f64>,
    pub total_tokens: Option<i64>,
}

fn blank_to_none(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

pub(crate) fn check_members(prompt: &str, members: &[MemberSpec]) -> Result<(), String> {
    if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&members.len()) {
        return Err(format!("Pick {MIN_MEMBERS} to {MAX_MEMBERS} engine and model pairs to compare"));
    }
    if prompt.trim().is_empty() {
        return Err("Write the prompt every model gets".into());
    }
    if let Some(bad) = members.iter().find(|m| m.engine != "claude" && m.engine != "codex") {
        return Err(format!("Unknown engine '{}'", bad.engine));
    }
    Ok(())
}

/// Why a group cannot start in the project at `project_path`, or None.
pub(crate) async fn unavailable(db: &Db, project_path: &str) -> Option<&'static str> {
    if !crate::features::is_on(db, worktree::FEATURE).await {
        return Some("feature_off");
    }
    let path = PathBuf::from(project_path);
    let can = tokio::task::spawn_blocking(move || worktree::can_branch(&path)).await.unwrap_or(false);
    (!can).then_some("not_git")
}

fn not_git_error() -> String {
    "Compare across models needs a git project with at least one commit: each model works in its own worktree".into()
}

async fn project_path(db: &Db, project_id: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT path FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(err)?
        .ok_or_else(|| "project not found".to_string())
}

/// The label of the account `engine` resolves to by the usual rules (run pick
/// → project → default); None for the CLI's own login.
async fn account_label(db: &Db, engine: &str, project_id: &str) -> Option<String> {
    let id = crate::commands::runs::session_selection::resolved_account(db, engine, project_id, None)
        .await
        .ok()
        .flatten()?;
    let table = if engine == "codex" { "codex_accounts" } else { "claude_accounts" };
    sqlx::query_scalar(&format!("SELECT label FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
}

pub(crate) async fn prepare(db: &Db, project_id: &str) -> Result<ComparePrep, String> {
    let path = project_path(db, project_id).await?;
    Ok(ComparePrep {
        unavailable: unavailable(db, &path).await,
        accounts: CompareAccounts {
            claude: account_label(db, "claude", project_id).await,
            codex: account_label(db, "codex", project_id).await,
        },
    })
}

/// Rows and worktrees of a new group, all or nothing: on any failure the
/// worktrees made so far are removed and the rows deleted.
pub(crate) async fn create_group(
    db: &Db,
    root: &Path,
    project_id: &str,
    prompt: &str,
    specs: &[MemberSpec],
) -> Result<(String, Vec<Member>), String> {
    check_members(prompt, specs)?;
    crate::features::require(db, worktree::FEATURE).await?;
    let project = project_path(db, project_id).await?;
    match unavailable(db, &project).await {
        Some("feature_off") => return Err(format!("feature_disabled: {}", worktree::FEATURE)),
        Some(_) => return Err(not_git_error()),
        None => {}
    }
    let group_id = uuid::Uuid::new_v4().to_string();
    let mut made = Vec::new();
    let result = make_members(db, root, project_id, &project, prompt, specs, &group_id, &mut made).await;
    if let Err(e) = result {
        for m in made {
            let root = root.to_path_buf();
            let _ = tokio::task::spawn_blocking(move || worktree::remove(&root, &m.worktree)).await;
        }
        let _ = sqlx::query("DELETE FROM runs WHERE compare_group_id = ?").bind(&group_id).execute(db).await;
        return Err(e);
    }
    Ok((group_id, made))
}

#[allow(clippy::too_many_arguments)]
async fn make_members(
    db: &Db,
    root: &Path,
    project_id: &str,
    project: &str,
    prompt: &str,
    specs: &[MemberSpec],
    group_id: &str,
    made: &mut Vec<Member>,
) -> Result<(), String> {
    for spec in specs {
        let id = uuid::Uuid::new_v4().to_string();
        let (model, effort) = (blank_to_none(&spec.model), blank_to_none(&spec.effort));
        // Model and effort stored now: a member that never starts still names its pair.
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, model, effort, compare_group_id, created_at)
             VALUES (?, ?, 'session', 'fetched', ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(project_id)
        .bind(&spec.engine)
        .bind(&model)
        .bind(&effort)
        .bind(group_id)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(db)
        .await
        .map_err(err)?;
        let (project_dir, root_dir, wid) = (PathBuf::from(project), root.to_path_buf(), id.clone());
        let created = tokio::task::spawn_blocking(move || worktree::create(&project_dir, &root_dir, &wid))
            .await
            .map_err(|e| e.to_string())??;
        // `None`: the project stopped being a git project since the check.
        let path = created.ok_or_else(not_git_error)?;
        made.push(Member {
            id: id.clone(),
            engine: spec.engine.clone(),
            model,
            effort,
            prompt: prompt.to_string(),
            worktree: path.clone(),
        });
        sqlx::query("UPDATE runs SET worktree_path = ? WHERE id = ?")
            .bind(path.to_string_lossy().to_string())
            .bind(&id)
            .execute(db)
            .await
            .map_err(err)?;
    }
    Ok(())
}

/// The start of a member: its own engine, model and effort, the account the
/// usual rules pick (no new account logic), the group's prompt.
pub(crate) fn payload(m: &Member) -> StartRunPayload {
    StartRunPayload {
        run_id: m.id.clone(),
        engine_override: Some(m.engine.clone()),
        permission_mode_override: None,
        prompt_override: Some(m.prompt.clone()),
        expected_account_id: None,
        model_override: m.model.clone(),
        effort_override: m.effort.clone(),
        style_override: None,
        images: Vec::new(),
        override_budget: false,
        append_system_prompt: None,
        conductor_token: None,
        unattended: false,
    }
}

/// Mark members as starting before [`start_all`] runs in the background, so
/// the first read of the group already says so.
pub(crate) fn mark_starting(members: &[Member]) {
    starting().extend(members.iter().map(|m| m.id.clone()));
}

/// Set up and start every member, each on its own: a failure is kept on that
/// member (`compare_error`) and never touches the others. `settled` runs after
/// each member's outcome is stored. The caller marks the members first
/// ([`mark_starting`]), before this runs in the background.
pub(crate) async fn start_all<F, Fut, S>(db: &Db, members: Vec<Member>, start: F, settled: S)
where
    F: Fn(Member) -> Fut + Clone + Send + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
    S: Fn() + Send,
{
    let mut set = tokio::task::JoinSet::new();
    for m in members {
        let (db, start) = (db.clone(), start.clone());
        set.spawn(async move {
            let id = m.id.clone();
            if let Err(e) = start_member(&db, m, start).await {
                tracing::warn!(event = "compare_member_start_failed", run_id = %id, error = %e);
                let stored = sqlx::query("UPDATE runs SET compare_error = ? WHERE id = ?")
                    .bind(&e)
                    .bind(&id)
                    .execute(&db)
                    .await;
                if let Err(e) = stored {
                    tracing::warn!(event = "compare_error_not_stored", run_id = %id, error = %e);
                }
            }
            starting().remove(&id);
        });
    }
    while set.join_next().await.is_some() {
        settled();
    }
}

/// A setup failure as a member's column shows it: the setup's own text names
/// a worker card, which a member does not have.
fn setup_error(e: String) -> String {
    let head = e.split_once(". The worker was not started").map_or(e.as_str(), |(head, _)| head);
    format!("{head}. This run was not started; its setup log opens from the setup line in its column.")
}

/// The project's Setup commands in the member's worktree, then its start.
async fn start_member<F, Fut>(db: &Db, m: Member, start: F) -> Result<(), String>
where
    F: Fn(Member) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    super::worktree_scripts::run_setup(db, &m.id, &m.worktree, None).await.map_err(setup_error)?;
    // Picked against while its setup ran: archived, so it must not start (a
    // start would unarchive it and spend quota on a discarded answer).
    let archived: Option<Option<String>> = sqlx::query_scalar("SELECT archived_at FROM runs WHERE id = ?")
        .bind(&m.id)
        .fetch_optional(db)
        .await
        .map_err(err)?;
    if archived.flatten().is_some() {
        return Ok(());
    }
    start(m).await
}

/// The members of a group, oldest first, with their usage so far.
pub(crate) async fn group(db: &Db, group_id: &str) -> Result<Vec<CompareMember>, String> {
    use sqlx::Row;
    let rows = sqlx::query(
        "SELECT r.id, r.project_id, r.engine, r.model, r.effort, r.status, r.started_at, r.finished_at,
                r.archived_at, r.worktree_path, r.compare_error,
                (SELECT CAST(SUM(u.cost_usd) AS REAL) FROM run_usage u WHERE u.run_id = r.id) AS cost_usd,
                (SELECT SUM(u.total_tokens) FROM run_usage u WHERE u.run_id = r.id) AS total_tokens
         FROM runs r WHERE r.compare_group_id = ? AND r.deleted_at IS NULL
         ORDER BY r.created_at, r.rowid",
    )
    .bind(group_id)
    .fetch_all(db)
    .await
    .map_err(err)?;
    let starting = starting();
    Ok(rows
        .iter()
        .map(|row| {
            let id: String = row.get("id");
            CompareMember {
                starting: starting.contains(&id),
                id,
                project_id: row.get("project_id"),
                engine: row.get("engine"),
                model: row.get("model"),
                effort: row.get("effort"),
                status: row.get("status"),
                started_at: row.get("started_at"),
                finished_at: row.get("finished_at"),
                archived_at: row.get("archived_at"),
                worktree_path: row.get("worktree_path"),
                compare_error: row.get("compare_error"),
                cost_usd: row.get("cost_usd"),
                total_tokens: row.get("total_tokens"),
            }
        })
        .collect())
}

/// Keep `run_id`'s answer: merge its worktree like a worker's (refused while
/// it runs; a conflict is aborted and reported), then archive the other
/// members. A conflict or a failed merge archives nothing.
pub(crate) async fn pick(db: &Db, registry: &RunRegistry, run_id: &str) -> Result<MergeOutcome, String> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT compare_group_id, archived_at FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .map_err(err)?;
    let (group_id, archived_at) = row.unwrap_or_default();
    let group_id = group_id.ok_or_else(|| "This session is not part of a comparison".to_string())?;
    // A stale Compare screen (another window) must not merge a run over the pick.
    if archived_at.is_some() {
        return Err("This run is archived: another run of the comparison was picked, or it was archived by hand".into());
    }
    let outcome = worktree::worker_merge(db, run_id).await?;
    if matches!(outcome, MergeOutcome::Merged { .. }) {
        archive_others(db, registry, &group_id, run_id).await;
    }
    Ok(outcome)
}

/// Archive every member but `picked`; one still running is stopped first so it
/// stops spending quota. One whose turn already ended keeps its status and
/// finish time: only its idle session process is closed. A failure is logged
/// and the others still go.
async fn archive_others(db: &Db, registry: &RunRegistry, group_id: &str, picked: &str) {
    let others: Vec<(String, String)> = match sqlx::query_as(
        "SELECT id, status FROM runs
         WHERE compare_group_id = ? AND id != ? AND archived_at IS NULL AND deleted_at IS NULL",
    )
    .bind(group_id)
    .bind(picked)
    .fetch_all(db)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(event = "compare_archive_failed", group_id = %group_id, error = %e);
            return;
        }
    };
    let now = chrono::Utc::now().to_rfc3339();
    for (id, status) in others {
        if status == "running" {
            if let Err(e) = crate::commands::runs::cancel_run_inner(registry, db, &id, false).await {
                tracing::warn!(event = "compare_stop_failed", run_id = %id, error = %e);
            }
        } else if registry.lock().await.contains_key(&id) {
            crate::commands::runs::graceful_stop(registry, &id, crate::commands::runs::STOP_GRACE).await;
        }
        if let Err(e) = crate::commands::run_archive::archive_tree(db, registry, &id, &now).await {
            tracing::warn!(event = "compare_archive_failed", run_id = %id, error = %e);
        }
    }
    crate::commands::run_archive::notify_lists_changed();
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
