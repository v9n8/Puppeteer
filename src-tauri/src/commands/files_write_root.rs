//! Which folder the editor may save under. The webview sends the root with every save, so the
//! backend does not take it on trust: it must be a live Project's folder or the worktree of a
//! known run, and never the disk root or HOME (from there `write_allows` would reach any dotfile).

use super::write_confined;
use crate::db::Db;
use std::path::Path;

/// Coded (`<code>: <detail>`, src/lib/backendError.ts). One answer for every refusal, a DB
/// failure included (fail closed); the log keeps the DB error.
pub(crate) const WRITE_ROOT_NOT_ALLOWED: &str =
    "write_root_not_allowed: Files can only be saved inside a Project folder or a worker's worktree.";

/// [`write_confined`] once the root is one the editor may save under.
pub(super) async fn write_within(db: &Db, project_path: &str, file_path: &str, content: &str) -> Result<(), String> {
    let roots = write_roots(db).await.map_err(|e| {
        tracing::warn!(event = "write_root_lookup_failed", error = %e);
        WRITE_ROOT_NOT_ALLOWED.to_string()
    })?;
    let (project, file, content) = (project_path.to_owned(), file_path.to_owned(), content.to_owned());
    tokio::task::spawn_blocking(move || {
        let root = Path::new(&project).canonicalize().map_err(|e| format!("invalid project path: {e}"))?;
        if !root_allowed(&root, &project, &roots) {
            return Err(WRITE_ROOT_NOT_ALLOWED.to_string());
        }
        write_confined(&project, &file, &content)
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

/// Live Projects' folders and the worktrees of live runs of live Projects, as stored.
async fn write_roots(db: &Db) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        "SELECT path FROM projects WHERE deleted_at IS NULL
         UNION ALL
         SELECT r.worktree_path FROM runs r JOIN projects p ON p.id = r.project_id
          WHERE r.worktree_path IS NOT NULL AND r.deleted_at IS NULL AND p.deleted_at IS NULL",
    )
    .fetch_all(db)
    .await
}

/// The disk root and HOME first, whatever the DB says (a legacy row, a link to HOME), then the
/// live roots. Stored paths are raw (as the user gave them), so the folders are compared; the
/// raw-string hit only skips a lookup per row in the common case.
fn root_allowed(root: &Path, raw: &str, roots: &[String]) -> bool {
    if root.parent().is_none() || crate::commands::project_links::is_home(root) {
        return false;
    }
    roots.iter().any(|r| r == raw || Path::new(r).canonicalize().is_ok_and(|c| c == root))
}
