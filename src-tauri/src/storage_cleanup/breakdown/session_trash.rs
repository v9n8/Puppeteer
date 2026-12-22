//! The Sessions tab's one action: move the picked sessions to the Trash
//! (`trash_run_tree`, a conductor with its workers). Nothing is deleted here;
//! the Trash purges later. Each session is checked again when it goes, with
//! the bulk keep rule (`run_keep`): the list the frontend showed is never
//! trusted, and "every match of the filter" is resolved here.
//!
//! Local-only for Remote Control (`remote::guard`); one cleanup at a time
//! ([`LOCK`], shared with the auto-clean and the Storage tab).

use super::clean::{tree, Member};
use super::session_list::{Query, SessionListFilter};
use super::sessions;
use crate::db::Db;
use crate::storage_cleanup::commands::{context, BUSY};
use crate::storage_cleanup::{Ctx, DEFAULT_DAYS, LOCK};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::{AppHandle, State};
use tokio::sync::Mutex;

/// No session was picked.
pub const NO_SESSIONS: &str = "no_sessions";

/// What to move: the picked ids, or every session matching the filter now.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SessionTarget {
    Ids { ids: Vec<String> },
    Filter { filter: SessionListFilter },
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct SessionTrashOutcome {
    /// Runs moved to the Trash, workers taken along included.
    pub moved: u64,
    /// Picked runs the keep rule holds now.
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
    let picked = match target {
        SessionTarget::Ids { ids } if ids.is_empty() => return Err(NO_SESSIONS.into()),
        SessionTarget::Ids { ids } => Picked::Ids(ids),
        SessionTarget::Filter { filter } => Picked::Matching(Query::parse(filter)?),
    };
    let Ok(_held) = lock.try_lock() else {
        return Err(BUSY.into());
    };
    let ids: Vec<String> = match picked {
        Picked::Ids(ids) => ids.to_vec(),
        Picked::Matching(query) => sessions::load(&ctx.db).await?.runs.into_iter().filter(|r| query.matches(r)).map(|r| r.id).collect(),
    };
    let now = chrono::Utc::now().to_rfc3339();
    let mut outcome = SessionTrashOutcome::default();
    let mut moved: HashSet<String> = HashSet::new();
    for id in &ids {
        // A worker its conductor took along already.
        if moved.contains(id) {
            continue;
        }
        match check(ctx, id).await {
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

enum Picked<'a> {
    Ids(&'a [String]),
    /// Every session matching the filter when the action runs.
    Matching(Query),
}

enum Check {
    Goes,
    /// A member of the tree is running, pinned, protected or archived now.
    Kept,
    /// Not in History any more, or its project is in the Trash.
    Gone(String),
}

/// The keep rule for `id` and every run `trash_run_tree(id)` would move, as it is now.
async fn check(ctx: &Ctx, id: &str) -> Check {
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
    if members.iter().any(|m| m.kept_reason.is_some()) {
        return Check::Kept;
    }
    Check::Goes
}

#[cfg(test)]
#[path = "session_trash_tests.rs"]
mod tests;
