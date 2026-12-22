//! Tauri commands of the project's "Worktree scripts" section and of the
//! script runs (worker card, Processes screen). Desktop only: none is offered
//! to the remote controller, so a paired device can never plant a command.

use serde::Serialize;
use tauri::State;

use super::worktree_script_run::{self as script_run, ScriptLog, ScriptRunView};
use super::worktree_scripts::{self as wt_scripts, Phase, Script, ScriptInput};
use crate::db::Db;
use crate::runs::bin_locations::current_os;

/// The shell prefix shell mode uses on this machine, for the UI's preview.
#[derive(Debug, Serialize)]
pub struct ShellView {
    pub program: String,
    pub args: Vec<String>,
    /// `"posix"` or `"windows"`: how the preview quotes the line.
    pub quote: &'static str,
}

#[derive(Debug, Serialize)]
pub struct DefaultTimeouts {
    pub setup: u32,
    pub cleanup: u32,
}

#[derive(Debug, Serialize)]
pub struct WorktreeScriptsView {
    pub setup: Vec<Script>,
    pub cleanup: Vec<Script>,
    pub shell: ShellView,
    pub default_timeout_s: DefaultTimeouts,
    pub max_timeout_s: u32,
}

/// Looks for PowerShell 7 on the PATH the run uses ([`script_run::script_path`]),
/// so the preview names the shell that really runs.
fn shell_here() -> ShellView {
    let os = current_os();
    let (_, has_pwsh) = script_run::script_path();
    let (program, args) = script_run::shell_argv(os, has_pwsh);
    ShellView {
        program: program.to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
        quote: script_run::shell_quote(os),
    }
}

#[tauri::command]
pub async fn worktree_scripts_get(db: State<'_, Db>, project_id: String) -> Result<WorktreeScriptsView, String> {
    Ok(WorktreeScriptsView {
        setup: wt_scripts::load(db.inner(), &project_id, Phase::Setup).await?,
        cleanup: wt_scripts::load(db.inner(), &project_id, Phase::Cleanup).await?,
        shell: tokio::task::spawn_blocking(shell_here).await.map_err(|e| e.to_string())?,
        default_timeout_s: DefaultTimeouts {
            setup: Phase::Setup.default_timeout_s(),
            cleanup: Phase::Cleanup.default_timeout_s(),
        },
        max_timeout_s: wt_scripts::MAX_TIMEOUT_S,
    })
}

/// Replace a phase's list. Validated here (the UI only pre-checks); runs nothing.
#[tauri::command]
pub async fn worktree_scripts_save(
    db: State<'_, Db>,
    project_id: String,
    phase: Phase,
    scripts: Vec<ScriptInput>,
) -> Result<Vec<Script>, String> {
    wt_scripts::save(db.inner(), &project_id, phase, &scripts).await
}

/// Recent setup / cleanup runs, newest first.
#[tauri::command]
pub fn worktree_script_runs() -> Vec<ScriptRunView> {
    script_run::runs()
}

#[tauri::command]
pub async fn worktree_script_log(id: String) -> Result<ScriptLog, String> {
    tokio::task::spawn_blocking(move || script_run::read_log(&id))
        .await
        .map_err(|e| e.to_string())?
}
