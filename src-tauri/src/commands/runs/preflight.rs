//! The check every run of a project goes through before it spawns (start,
//! resume, a schedule's firing, a Conductor worker): a project in the Trash or
//! one whose folder is gone is refused with a coded error the UI translates,
//! instead of a raw OS error from the spawn or git.

use crate::db::Db;
use sqlx::Row;
use std::path::Path;

/// A project that can run: not in the Trash, its folder there.
pub(crate) struct ProjectReady {
    pub path: String,
}

/// Before any run of `project_id` spawns, and before anything is written for it.
pub(crate) async fn check_project_ready(db: &Db, project_id: &str) -> Result<ProjectReady, String> {
    let row = sqlx::query("SELECT name, path, deleted_at FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Project not found: {project_id}"))?;
    let name: String = row.get("name");
    let path: String = row.get("path");
    if row.get::<Option<String>, _>("deleted_at").is_some() {
        tracing::info!(event = "run_preflight_refused", project_id, code = "project_trashed");
        return Err(format!("project_trashed: project '{name}' is in the Trash. Restore it to run sessions."));
    }
    if !Path::new(&path).is_dir() {
        tracing::info!(event = "run_preflight_refused", project_id, code = "project_folder_missing");
        return Err(format!(
            "project_folder_missing: the project folder '{path}' no longer exists. Open the project settings to fix it."
        ));
    }
    Ok(ProjectReady { path })
}

#[cfg(test)]
#[path = "preflight_tests.rs"]
mod tests;
