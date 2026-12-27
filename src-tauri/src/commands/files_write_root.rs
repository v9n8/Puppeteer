//! Which folder the editor and the file tree may write under. The webview sends the root with
//! every call, so the backend does not take it on trust: it must be a live Project's folder or the
//! worktree of a known run, and never the disk root, HOME or a folder above HOME (from there
//! `write_allows` would reach any dotfile, and the file tree's create / rename / delete / move
//! would act on HOME's own entries).

use super::{canonical_root, write_confined};
use crate::db::Db;
use std::path::{Path, PathBuf};

/// Coded (`<code>: <detail>`, src/lib/backendError.ts). One answer for every refusal, a DB
/// failure included (fail closed); the log keeps the DB error.
pub(crate) const WRITE_ROOT_NOT_ALLOWED: &str =
    "write_root_not_allowed: Files can only be saved inside a Project folder or a worker's worktree.";

/// Runs `op` on a blocking thread with `project_path`'s canonical root, once that root is one a
/// file command may write under; refused before any disk access otherwise. Every command of
/// `files.rs` that writes goes through here, so they all share one check.
pub(super) async fn with_write_root<T, F>(db: &Db, project_path: &str, op: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(PathBuf) -> Result<T, String> + Send + 'static,
{
    let roots = write_roots(db).await.map_err(|e| {
        tracing::warn!(event = "write_root_lookup_failed", error = %e);
        WRITE_ROOT_NOT_ALLOWED.to_string()
    })?;
    let project = project_path.to_owned();
    tokio::task::spawn_blocking(move || {
        let root = canonical_root(&project)?;
        if !root_allowed(&root, &project, &roots) {
            return Err(WRITE_ROOT_NOT_ALLOWED.to_string());
        }
        op(root)
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

/// [`write_confined`] once the root is one the editor may save under.
pub(super) async fn write_within(db: &Db, project_path: &str, file_path: &str, content: &str) -> Result<(), String> {
    let (project, file, content) = (project_path.to_owned(), file_path.to_owned(), content.to_owned());
    with_write_root(db, project_path, move |_| write_confined(&project, &file, &content)).await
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

/// The disk root, HOME and the folders above HOME first, whatever the DB says (a legacy row, a
/// link to HOME, a Project at `/Users`), then the live roots. Stored paths are raw (as the user
/// gave them), so the folders are compared; the raw-string hit only skips a lookup per row in the
/// common case.
fn root_allowed(root: &Path, raw: &str, roots: &[String]) -> bool {
    if root.parent().is_none() || holds_home(root) {
        return false;
    }
    roots.iter().any(|r| r == raw || Path::new(r).canonicalize().is_ok_and(|c| c == root))
}

/// The canonical `root` is HOME (what `project_links::is_home` checks) or a folder above it.
/// No HOME known: nothing is refused here.
fn holds_home(root: &Path) -> bool {
    crate::home::home_dir().and_then(|h| h.canonicalize().ok()).is_some_and(|h| h.starts_with(root))
}
