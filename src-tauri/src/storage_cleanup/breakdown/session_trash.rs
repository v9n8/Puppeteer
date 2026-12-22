//! The Sessions tab's one action: move the picked sessions to the Trash
//! (`trash_run_tree`, a conductor with its workers). Nothing is deleted here;
//! the Trash purges later. Each session is checked again when it goes, with
//! the bulk keep rule (`run_keep`): the list the frontend showed is never
//! trusted, and "every match of the filter" is resolved here.
//!
//! Local-only for Remote Control (`remote::guard`); one cleanup at a time
//! ([`LOCK`], shared with the auto-clean and the Storage tab).

use super::clean::{tree, Member};
use super::session_list::{kept_reason, workers, Query, SessionListFilter};
use super::sessions;
use crate::db::Db;
use crate::storage_cleanup::commands::{context, BUSY};
use crate::storage_cleanup::{Ctx, DEFAULT_DAYS, LOCK};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, State};
use tokio::sync::Mutex;

/// No session was picked.
pub const NO_SESSIONS: &str = "no_sessions";

/// What to move: the picked ids, or every session matching the filter now.
/// Both carry the filter the list was read with: a conductor goes only when
/// every worker it takes along matches it.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SessionTarget {
    Ids { ids: Vec<String>, filter: SessionListFilter },
    Filter { filter: SessionListFilter },
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct SessionTrashOutcome {
    /// Runs moved to the Trash, workers taken along included.
    pub moved: u64,
    /// Picked runs the check at the move holds: the keep rule, or a worker
    /// outside the filter. Picked means selectable when picked, in both modes:
    /// by ids, when the list was read; by filter, when the action runs, so a
    /// match already kept then is not picked and not counted here.
    pub kept: u64,
    /// Picked runs that could not move (active, or no longer in History).
    pub failed: u64,
    /// Every run moved, so the frontend forgets their tabs.
    pub moved_ids: Vec<String>,
}

/// Move `target` to the Trash. Refused with `busy` while a cleanup runs.
#[tauri::command]
pub async fn trash_storage_sessions(app: AppHandle, db: State<'_, Db>, target: SessionTarget) -> Result<SessionTrashOutcome, String> {
    let ctx = context(&app, db.inner(), DEFAULT_DAYS)?;
    let outcome = trash(&LOCK, &ctx, &target).await?;
    // The same notices a trash from History gives.
    if outcome.moved > 0 {
        crate::slack_threads::emit_all_changed(&app);
        crate::item_links::emit_changed(&app, None);
        crate::commands::runs::notify_trash_changed(&app);
    }
    Ok(outcome)
}

pub(super) async fn trash(lock: &Mutex<()>, ctx: &Ctx, target: &SessionTarget) -> Result<SessionTrashOutcome, String> {
    let (picked, filter) = match target {
        SessionTarget::Ids { ids, .. } if ids.is_empty() => return Err(NO_SESSIONS.into()),
        SessionTarget::Ids { ids, filter } => (Some(ids), filter),
        SessionTarget::Filter { filter } => (None, filter),
    };
    let query = Query::parse(filter)?;
    let Ok(_held) = lock.try_lock() else {
        return Err(BUSY.into());
    };
    let loaded = sessions::load(&ctx.db).await?;
    let workers = workers(&loaded);
    let ids: Vec<String> = match picked {
        // Once each: an id sent twice is one pick.
        Some(ids) => {
            let mut seen = HashSet::new();
            ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
        }
        // Only the matches the list would offer now (see `kept`).
        None => loaded.runs.iter().filter(|r| query.matches(r) && kept_reason(r, &query, &workers).is_none()).map(|r| r.id.clone()).collect(),
    };
    let shown: HashMap<&str, bool> = loaded.runs.iter().map(|r| (r.id.as_str(), query.matches(r))).collect();
    // A run `load` did not see (started since) is outside the filter.
    let in_filter = |id: &str| shown.get(id).copied().unwrap_or(false);
    let now = chrono::Utc::now().to_rfc3339();
    let mut outcome = SessionTrashOutcome::default();
    let mut moved: HashSet<String> = HashSet::new();
    for id in &ids {
        // A worker its conductor took along already.
        if moved.contains(id) {
            continue;
        }
        match check(ctx, id, &in_filter).await {
            Check::Goes => {}
            Check::Kept => {
                outcome.kept += 1;
                continue;
            }
            Check::Gone(error) => {
                tracing::warn!(event = "storage_sessions_trash_failed", run_id = %id, error = %error);
                outcome.failed += 1;
                continue;
            }
        }
        match crate::commands::runs::trash_run_tree(&ctx.db, &ctx.registry, ctx.conductor.as_ref(), id, &now).await {
            Ok(done) => {
                for run in done {
                    if moved.insert(run.clone()) {
                        outcome.moved_ids.push(run);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(event = "storage_sessions_trash_failed", run_id = %id, error = %error);
                outcome.failed += 1;
            }
        }
    }
    outcome.moved = outcome.moved_ids.len() as u64;
    tracing::info!(event = "storage_sessions_trashed", picked = ids.len(), moved = outcome.moved, kept = outcome.kept, failed = outcome.failed);
    Ok(outcome)
}

enum Check {
    Goes,
    /// A member of the tree is running, pinned, protected or archived now,
    /// or a worker it would take along is outside the filter.
    Kept,
    /// Not in History any more, or its project is in the Trash.
    Gone(String),
}

/// The keep rule for `id` and every run `trash_run_tree(id)` would move, as it
/// is now; `in_filter` says whether a worker is one the list shows.
async fn check(ctx: &Ctx, id: &str, in_filter: &impl Fn(&str) -> bool) -> Check {
    let members: Vec<Member> = match tree(&ctx.db, id).await {
        Ok(members) => members,
        Err(error) => return Check::Gone(error),
    };
    if !members.iter().any(|m| m.id == id) {
        return Check::Gone("not in History".into());
    }
    if members.iter().any(|m| m.project_trashed) {
        return Check::Gone("its project is in the Trash".into());
    }
    if members.iter().any(|m| m.kept_reason.is_some() || (m.id != id && !in_filter(&m.id))) {
        return Check::Kept;
    }
    Check::Goes
}

#[cfg(test)]
#[path = "session_trash_tests.rs"]
mod tests;
