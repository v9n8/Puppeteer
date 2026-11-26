//! Folders the `asset:` protocol serves beyond the static list in
//! `tauri.conf.json` (`assetProtocol.scope`). With a `**` scope, any script
//! that reached a webview could read every file of the machine with one
//! `fetch(asset://…)`; the static list now holds only the app's own media
//! folders and the temp dirs. Project folders live anywhere on disk (often
//! outside HOME) and change while the app runs, so they are allowed here: at
//! startup and each time the project list is read.
//!
//! Tauri's scope never matches a path component that starts with a dot
//! (`.ssh`, `.git`, `.env`), and that default is kept. A project's run folder
//! sits under `.puppeteer/`, so it is allowed by name for the tool-result
//! images split into `runs/<id>/images/`; the MCP result copies beside them
//! are refused by the static `deny` list. Tauri cannot take a folder back: a
//! project moved to the Trash stays served until the next start.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, Runtime};

use crate::db::Db;

/// Folders to serve for these project / repo roots: each root, its run folder
/// and every git working tree of its repository (`trees_of`). A root that
/// would open the whole disk or other users' homes (`/`, `/Users`) is dropped,
/// as for remote desktops; so is HOME itself when it only shows up as the git
/// tree of a dotfiles repository above a project.
pub(crate) fn asset_dirs(
    roots: &[PathBuf],
    home: Option<&Path>,
    trees_of: impl Fn(&Path) -> Vec<PathBuf>,
) -> Vec<PathBuf> {
    let too_wide = |dir: &Path| {
        !dir.is_absolute()
            || dir.parent().is_none()
            || home.is_some_and(|h| h.ancestors().skip(1).any(|above| above == dir))
    };
    let mut dirs = Vec::new();
    for root in roots.iter().filter(|r| !too_wide(r)) {
        dirs.push(root.clone());
        dirs.push(root.join(".puppeteer").join("runs"));
        let trees = trees_of(root).into_iter();
        dirs.extend(trees.filter(|t| !too_wide(t) && Some(t.as_path()) != home));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// The folders of the live projects and their repos (none from the Trash).
pub(crate) async fn collect(db: &Db, home: Option<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let roots = crate::remote::fs_policy::live_project_roots(db).await?;
    tokio::task::spawn_blocking(move || {
        // Canonical: git's metadata names canonical trees, and Tauri matches
        // canonical paths. A missing folder stays as written.
        let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let roots: Vec<PathBuf> = roots.iter().map(|r| canonical(Path::new(r))).collect();
        let home = home.as_deref().map(canonical);
        asset_dirs(&roots, home.as_deref(), crate::commands::files::worktrees::list)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Allow the folders of [`collect`] in the asset scope. Never fails the
/// caller: a folder left out only blanks its images, logged here.
pub(crate) async fn refresh<R: Runtime>(app: &AppHandle<R>, db: &Db) {
    let dirs = match collect(db, app.path().home_dir().ok()).await {
        Ok(dirs) => dirs,
        Err(error) => {
            tracing::warn!(event = "asset_scope_refresh_failed", %error);
            return;
        }
    };
    let scope = app.asset_protocol_scope();
    for dir in dirs {
        if let Err(error) = scope.allow_directory(&dir, true) {
            tracing::warn!(event = "asset_scope_allow_failed", path = %dir.display(), %error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn no_trees(_: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// What Tauri's asset scope does with a folder allowed recursively: it
    /// serves a file below it unless a component past the folder starts with
    /// a dot.
    fn served(dirs: &[PathBuf], file: &str) -> bool {
        let file = Path::new(file);
        dirs.iter().any(|d| {
            file.strip_prefix(d).is_ok_and(|rest| {
                rest.components().all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
            })
        })
    }

    #[test]
    fn a_root_gives_itself_and_its_run_folder() {
        let dirs = asset_dirs(&[p("/w/p")], Some(Path::new("/Users/me")), no_trees);
        assert_eq!(dirs, [p("/w/p"), p("/w/p/.puppeteer/runs")]);
    }

    #[test]
    fn a_project_s_run_images_are_served_but_not_its_dotfiles() {
        let dirs = asset_dirs(&[p("/w/p")], Some(Path::new("/Users/me")), no_trees);
        assert!(served(&dirs, "/w/p/.puppeteer/runs/0b7c-run/images/1f2e3d4c5b6a7980.png"));
        assert!(served(&dirs, "/w/p/docs/shot.png"));
        assert!(!served(&dirs, "/w/p/.env"));
        assert!(!served(&dirs, "/w/p/.git/config"));
        assert!(!served(&dirs, "/w/p/.puppeteer/runs/0b7c-run/images/.1f2e.tmp"));
        assert!(!served(&dirs, "/w/other/a.png"));
    }

    #[test]
    fn git_working_trees_of_a_root_are_added() {
        let trees = |root: &Path| {
            assert_eq!(root, Path::new("/w/repo"));
            vec![p("/w/repo"), p("/w/repo-123")]
        };
        let dirs = asset_dirs(&[p("/w/repo")], None, trees);
        assert_eq!(dirs, [p("/w/repo"), p("/w/repo/.puppeteer/runs"), p("/w/repo-123")]);
    }

    #[test]
    fn the_disk_root_and_home_ancestors_are_dropped() {
        let home = Path::new("/Users/me");
        let dirs = asset_dirs(&[p("/"), p("/Users"), p("/Work/p"), p("relative")], Some(home), no_trees);
        // A project outside HOME is still served.
        assert_eq!(dirs, [p("/Work/p"), p("/Work/p/.puppeteer/runs")]);
    }

    #[test]
    fn a_dotfiles_repository_at_home_does_not_open_home() {
        let home = Path::new("/Users/me");
        let trees = |_: &Path| vec![p("/Users/me"), p("/"), p("/Users")];
        let dirs = asset_dirs(&[p("/Users/me/notes")], Some(home), trees);
        assert_eq!(dirs, [p("/Users/me/notes"), p("/Users/me/notes/.puppeteer/runs")]);
    }

    #[test]
    fn duplicates_collapse() {
        let trees = |_: &Path| vec![p("/w/p")];
        let dirs = asset_dirs(&[p("/w/p"), p("/w/p")], None, trees);
        assert_eq!(dirs, [p("/w/p"), p("/w/p/.puppeteer/runs")]);
    }

    #[tokio::test]
    async fn trashed_projects_are_not_served() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES \
             ('p1', 'live', '/w/live', 'c', NULL), ('p2', 'gone', '/w/gone', 'c', 'd')",
            "INSERT INTO repos (id, project_id, name, path, created_at) VALUES \
             ('r1', 'p1', 'api', '/w/live-api', 'c'), ('r2', 'p2', 'api', '/w/gone-api', 'c')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let dirs = collect(&db, None).await.unwrap();
        assert_eq!(
            dirs,
            [
                p("/w/live"),
                p("/w/live/.puppeteer/runs"),
                p("/w/live-api"),
                p("/w/live-api/.puppeteer/runs"),
            ]
        );
    }
}
