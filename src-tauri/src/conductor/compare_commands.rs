//! Tauri commands of "Compare across models" (`compare`). Desktop only: none
//! is offered to the remote controller.

use tauri::{AppHandle, Emitter, State};

use super::compare::{self, CompareMember, ComparePrep, CompareStarted, Member, MemberSpec};
use super::worktree::{self, MergeOutcome};
use crate::commands::runs::start_run_inner;
use crate::db::Db;
use crate::runs::RunRegistry;

/// Whether a group can start in the project, and whose quota each engine uses.
#[tauri::command]
pub async fn prepare_compare_group(db: State<'_, Db>, project_id: String) -> Result<ComparePrep, String> {
    compare::prepare(db.inner(), &project_id).await
}

/// Make the group's rows and worktrees, then set up and start the members in
/// the background: returns before any of them runs. Each settled member sends
/// [`compare::CHANGED_EVENT`].
#[tauri::command]
pub async fn start_compare_group(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    project_id: String,
    prompt: String,
    members: Vec<MemberSpec>,
) -> Result<CompareStarted, String> {
    let (group_id, members) =
        compare::create_group(db.inner(), &worktree::root(), &project_id, &prompt, &members).await?;
    let run_ids = members.iter().map(|m| m.id.clone()).collect();
    compare::mark_starting(&members);
    let (db, registry) = (db.inner().clone(), registry.inner().clone());
    let start = {
        let (app, db) = (app.clone(), db.clone());
        move |m: Member| {
            let (app, db, registry) = (app.clone(), db.clone(), registry.clone());
            async move { start_run_inner(app, db, registry, compare::payload(&m)).await }
        }
    };
    let gid = group_id.clone();
    tokio::spawn(async move {
        let settled = || {
            let _ = app.emit(compare::CHANGED_EVENT, serde_json::json!({ "group_id": gid }));
        };
        compare::start_all(&db, members, start, settled).await;
    });
    Ok(CompareStarted { group_id, run_ids })
}

#[tauri::command]
pub async fn get_compare_group(db: State<'_, Db>, group_id: String) -> Result<Vec<CompareMember>, String> {
    compare::group(db.inner(), &group_id).await
}

/// Merge the member's worktree into the project and archive the other members.
#[tauri::command]
pub async fn pick_compare_member(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
) -> Result<MergeOutcome, String> {
    compare::pick(db.inner(), registry.inner(), &run_id).await
}
