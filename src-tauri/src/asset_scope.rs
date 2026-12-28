//! Folders the `asset:` protocol serves beyond the static list in
//! `tauri.conf.json` (`assetProtocol.scope`). With a `**` scope, any script
//! that reached a webview could read every file of the machine with one
//! `fetch(asset://…)`; the static list now holds only the temp dirs. The data
//! root's media folders (`DataRoot::asset_dirs`) depend on the layout chosen
//! at startup, and project folders live anywhere on disk (often outside HOME)
//! and change while the app runs, so both are allowed here: at startup and
//! each time the project list is read.
//!
//! Tauri's scope never matches a path component that starts with a dot
//! (`.ssh`, `.git`, `.env`), and that default is kept: the runs folder (a
//! project's `.puppeteer/runs/`, or the home root's `runs/`) holds each
//! session's full stream log (tool outputs, files the agent read) and its MCP
//! result copies, none of which the webview may read. Only the tool-result
//! images split into `runs/<run id>/images/` are allowed, folder by folder.
//! Tauri cannot take a folder back: a project moved to the Trash stays served
//! until the next start.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, Runtime};

use crate::data_root::DataRoot;
use crate::db::Db;

/// Folders to serve for these project / repo roots: each root and every git
/// working tree of its repository (`trees_of`). A root that would open the
/// whole disk or other users' homes (`/`, `/Users`) is dropped, as for remote
/// desktops; so is HOME itself when it only shows up as the git tree of a
/// dotfiles repository above a project.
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
        let trees = trees_of(root).into_iter();
        dirs.extend(trees.filter(|t| !too_wide(t) && Some(t.as_path()) != home));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// A run id as the app names run folders (a UUID): hex digits and dashes
/// only, so never `..`, a dotfile or a glob.
pub(crate) fn is_run_id(name: &str) -> bool {
    (8..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// `dir`, canonical, when it is an existing run images folder of the data
/// root's layout (`<project>/.puppeteer/runs/<run id>/images`, or
/// `<home root>/runs/<run id>/images`) whose folders below the project / root
/// are real folders, not symlinks: a link there could point the allowed folder
/// anywhere on disk.
pub(crate) fn run_images_dir(dir: &Path) -> Option<PathBuf> {
    run_images_dir_in(&crate::data_root::get(), dir)
}

fn run_images_dir_in(root: &DataRoot, dir: &Path) -> Option<PathBuf> {
    run_subdir_in(root, dir, "images")
}

/// `dir`, canonical, when it is the existing folder `sub` of a run, under the
/// same rule as [`run_images_dir`].
fn run_subdir_in(root: &DataRoot, dir: &Path, sub: &str) -> Option<PathBuf> {
    let run = dir.parent()?;
    let id = run.file_name()?.to_str()?;
    // Legacy: the project, three folders above the run folder; Home ignores it.
    let project = run.parent()?.parent()?.parent()?;
    if !is_run_id(id) || dir != root.run_dir(project, id).join(sub) {
        return None;
    }
    let real = dir.canonicalize().ok()?;
    let expected = root.real_run_dir(project, id)?.join(sub);
    (real == expected && real.is_dir()).then_some(real)
}

/// `dir`, canonical, when it is the existing folder of a run that holds the
/// HTML pages rendered from its answers (`<runs>/<run id>/inline-html`), under
/// the same rule as [`run_images_dir`]. Never the run folder around it.
pub(crate) fn run_inline_html_dir(dir: &Path) -> Option<PathBuf> {
    run_inline_html_dir_in(&crate::data_root::get(), dir)
}

pub(crate) fn run_inline_html_dir_in(root: &DataRoot, dir: &Path) -> Option<PathBuf> {
    run_subdir_in(root, dir, crate::commands::inline_html::INLINE_HTML_DIR)
}

/// The image folder of every run in the runs folder `runs` (see [`run_images_dir`]).
fn run_images_in(root: &DataRoot, runs: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(runs) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(event = "asset_scope_runs_unreadable", path = %runs.display(), %error);
            }
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_run_id))
        .filter_map(|entry| run_images_dir_in(root, &entry.path().join("images")))
        .collect()
}

/// What [`refresh`] allows: whole folders, and run image folders (each only
/// itself, never the run folder around it).
#[derive(Debug, PartialEq)]
pub(crate) struct Served {
    pub folders: Vec<PathBuf>,
    pub run_images: Vec<PathBuf>,
}

/// The folders of the live projects and their repos (none from the Trash),
/// and the run image folders in them. Home keeps every run in one folder, so
/// there only the runs of live projects are taken, as Legacy finds them.
pub(crate) async fn collect(db: &Db, home: Option<PathBuf>) -> Result<Served, String> {
    let roots = live_project_roots(db).await?;
    let data_root = crate::data_root::get();
    let live_runs = match data_root.home_runs_dir() {
        Some(_) => Some(live_project_runs(db).await?),
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        // Canonical: git's metadata names canonical trees, and Tauri matches
        // canonical paths. A missing folder stays as written.
        let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let roots: Vec<PathBuf> = roots.iter().map(|r| canonical(Path::new(r))).collect();
        let home = home.as_deref().map(canonical);
        let folders = asset_dirs(&roots, home.as_deref(), crate::commands::files::worktrees::list);
        // Legacy: a session in a git working tree writes its runs under that
        // tree. Home: every run is in the root's runs folder.
        let runs_dirs = match data_root.home_runs_dir() {
            Some(runs) => vec![runs],
            None => folders.iter().map(|d| data_root.runs_dir(d)).collect(),
        };
        let mut run_images: Vec<PathBuf> = runs_dirs.iter().flat_map(|runs| run_images_in(&data_root, runs)).collect();
        if let Some(live) = &live_runs {
            let run_id = |images: &Path| images.parent().and_then(|r| r.file_name()).and_then(|n| n.to_str()).map(str::to_owned);
            run_images.retain(|images| run_id(images).is_some_and(|id| live.contains(&id)));
        }
        run_images.sort();
        run_images.dedup();
        Served { folders, run_images }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Folders of the live projects and of their repos (none from the Trash).
pub(crate) async fn live_project_roots(db: &Db) -> Result<Vec<String>, String> {
    sqlx::query_scalar(
        "SELECT path FROM projects WHERE deleted_at IS NULL \
         UNION SELECT r.path FROM repos r JOIN projects p ON p.id = r.project_id \
         WHERE p.deleted_at IS NULL AND r.deleted_at IS NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

/// Ids of the runs of projects not in the Trash.
async fn live_project_runs(db: &Db) -> Result<std::collections::HashSet<String>, String> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT r.id FROM runs r JOIN projects p ON p.id = r.project_id WHERE p.deleted_at IS NULL")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(ids.into_iter().collect())
}

/// Allow the data root's media folders and the folders of [`collect`] in the
/// asset scope. Never fails the caller: a folder left out only blanks its
/// images, logged here. Allowing a folder again is a no-op (Tauri keeps a set).
pub(crate) async fn refresh<R: Runtime>(app: &AppHandle<R>, db: &Db) {
    // At runtime, not in `tauri.conf.json`: the root is either the app data
    // dir or a home root, and `$HOME/.puppeteer*` cannot be written there.
    for dir in crate::data_root::get().asset_dirs() {
        allow(app, &dir);
    }
    let served = match collect(db, app.path().home_dir().ok()).await {
        Ok(served) => served,
        Err(error) => {
            tracing::warn!(event = "asset_scope_refresh_failed", %error);
            return;
        }
    };
    for dir in &served.folders {
        allow(app, dir);
    }
    for dir in &served.run_images {
        allow_run_images(app, dir);
    }
}

/// Serve one run's tool-result images, for a folder made after the last
/// [`refresh`] (the next refresh finds it too). Call it once `dir` exists;
/// it must be the images folder of a run in the layout's runs folder (see
/// [`run_images_dir`]), else it is refused and logged. Backend use only (no IPC
/// command): the caller names the folder of its own run.
pub(crate) fn allow_run_images<R: Runtime>(app: &AppHandle<R>, dir: &Path) {
    match run_images_dir(dir) {
        Some(dir) => {
            allow(app, &dir);
        }
        None => tracing::warn!(event = "asset_scope_run_images_refused", path = %dir.display()),
    }
}

/// Serve one run's rendered HTML pages (see [`run_inline_html_dir`]). False
/// when `dir` is not that folder (logged) or the scope refused it: the caller
/// then shows an error instead of a frame that cannot load.
pub(crate) fn allow_run_inline_html<R: Runtime>(app: &AppHandle<R>, dir: &Path) -> bool {
    match run_inline_html_dir(dir) {
        Some(dir) => allow(app, &dir),
        None => {
            tracing::warn!(event = "asset_scope_inline_html_refused", path = %dir.display());
            false
        }
    }
}

fn allow<R: Runtime>(app: &AppHandle<R>, dir: &Path) -> bool {
    match app.asset_protocol_scope().allow_directory(dir, true) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(event = "asset_scope_allow_failed", path = %dir.display(), %error);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_root::test_support::{ScopedRoot, TempTree};
    use crate::data_root::{DEBUG_ROOT, RELEASE_ROOT};

    const RUN: &str = "0b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";

    /// `s` as an absolute path of this OS: Windows needs a drive for
    /// `/w/p` to be absolute.
    fn p(s: &str) -> PathBuf {
        if cfg!(windows) && s.starts_with('/') {
            PathBuf::from(format!("C:{s}"))
        } else {
            PathBuf::from(s)
        }
    }

    fn no_trees(_: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// What Tauri's asset scope does with a folder allowed recursively: it
    /// serves a file below it unless a component past the folder starts with
    /// a dot.
    fn served(dirs: &[PathBuf], file: &Path) -> bool {
        dirs.iter().any(|d| {
            file.strip_prefix(d).is_ok_and(|rest| {
                rest.components().all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
            })
        })
    }

    /// A temp folder removed on drop; `root` is canonical, as Tauri matches.
    struct Tmp {
        base: PathBuf,
        root: PathBuf,
    }

    impl Tmp {
        fn new(project: &str) -> Self {
            let base = std::env::temp_dir().join(format!("puppeteer-asset-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(base.join(project)).unwrap();
            let root = base.join(project).canonicalize().unwrap();
            Self { base, root }
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn write(file: &Path) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"x").unwrap();
    }

    fn runs(root: &Path) -> PathBuf {
        root.join(".puppeteer").join("runs")
    }

    /// The image folders the current layout finds for the project `root`.
    fn run_image_dirs(root: &Path) -> Vec<PathBuf> {
        let data_root = crate::data_root::get();
        run_images_in(&data_root, &data_root.runs_dir(root))
    }

    fn fill_runs(root: &Path) {
        fill_runs_at(&runs(root));
    }

    /// A run folder as the app leaves it: the stream log, split images, MCP
    /// result copies, a run with no images, and a folder that is no run id.
    fn fill_runs_at(runs: &Path) {
        write(&runs.join(format!("{RUN}.log")));
        write(&runs.join(RUN).join("images").join("1f2e3d4c5b6a7980.png"));
        write(&runs.join(RUN).join("mcp-results").join("r1.json"));
        std::fs::create_dir_all(runs.join("9a8b7c6d-0000-4000-8000-000000000000")).unwrap();
        write(&runs.join("not.a.run").join("images").join("a.png"));
    }

    fn served_for(root: &Path) -> Vec<PathBuf> {
        let mut dirs = asset_dirs(&[root.to_path_buf()], None, no_trees);
        dirs.extend(run_image_dirs(root));
        dirs
    }

    fn only_run_images_are_served(root: &Path) {
        fill_runs(root);
        let runs = runs(root);
        let images = runs.join(RUN).join("images");
        assert_eq!(run_image_dirs(root), [images.clone()]);
        let dirs = served_for(root);
        assert!(served(&dirs, &images.join("1f2e3d4c5b6a7980.png")));
        assert!(served(&dirs, &root.join("docs").join("shot.png")));
        assert!(!served(&dirs, &runs.join(format!("{RUN}.log"))));
        assert!(!served(&dirs, &runs.join(RUN).join("mcp-results").join("r1.json")));
        assert!(!served(&dirs, &runs.join("not.a.run").join("images").join("a.png")));
        assert!(!served(&dirs, &images.join(".1f2e.tmp")));
        assert!(!served(&dirs, &root.join(".env")));
    }

    #[test]
    fn a_root_gives_itself_not_its_run_folder() {
        let dirs = asset_dirs(&[p("/w/p")], Some(&p("/Users/me")), no_trees);
        assert_eq!(dirs, [p("/w/p")]);
        assert!(!served(&dirs, &p(&format!("/w/p/.puppeteer/runs/{RUN}.log"))));
        assert!(!served(&dirs, &p("/w/p/.git/config")));
        assert!(!served(&dirs, &p("/w/other/a.png")));
    }

    #[test]
    fn only_a_run_s_images_are_served_not_its_log_or_mcp_results() {
        let tmp = Tmp::new("p");
        only_run_images_are_served(&tmp.root);
    }

    #[test]
    fn a_project_inside_a_dot_folder_is_served_the_same_way() {
        let tmp = Tmp::new(".work/p");
        only_run_images_are_served(&tmp.root);
    }

    #[test]
    fn a_new_image_folder_is_accepted_only_in_its_exact_place() {
        let tmp = Tmp::new("p");
        let run = runs(&tmp.root).join(RUN);
        let images = run.join("images");
        // Not made yet: nothing to serve.
        assert_eq!(run_images_dir(&images), None);
        std::fs::create_dir_all(&images).unwrap();
        assert_eq!(run_images_dir(&images), Some(images.clone()));
        std::fs::create_dir_all(run.join("mcp-results")).unwrap();
        assert_eq!(run_images_dir(&run.join("mcp-results")), None);
        assert_eq!(run_images_dir(&run), None);
        assert_eq!(run_images_dir(&runs(&tmp.root)), None);
        assert_eq!(run_images_dir(&images.join("..")), None);
        let elsewhere = tmp.root.join("x").join("runs").join(RUN).join("images");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(run_images_dir(&elsewhere), None);
        let bad_id = runs(&tmp.root).join("..x").join("images");
        std::fs::create_dir_all(&bad_id).unwrap();
        assert_eq!(run_images_dir(&bad_id), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_cannot_point_run_images_out_of_the_project() {
        use std::os::unix::fs::symlink;
        let tmp = Tmp::new("p");
        let out = tmp.base.join("out");
        std::fs::create_dir_all(out.join("images")).unwrap();
        std::fs::create_dir_all(runs(&tmp.root)).unwrap();
        // The images folder is a link.
        let linked_images = runs(&tmp.root).join(RUN).join("images");
        std::fs::create_dir_all(linked_images.parent().unwrap()).unwrap();
        symlink(out.join("images"), &linked_images).unwrap();
        // The run folder is a link to a folder holding `images`.
        let linked_run = runs(&tmp.root).join("9a8b7c6d-0000-4000-8000-000000000000");
        symlink(&out, &linked_run).unwrap();
        assert_eq!(run_images_dir(&linked_images), None);
        assert_eq!(run_images_dir(&linked_run.join("images")), None);
        assert_eq!(run_image_dirs(&tmp.root), Vec::<PathBuf>::new());

        // `.puppeteer` itself is a link to another project's.
        let other = Tmp::new("q");
        std::fs::create_dir_all(runs(&other.root).join(RUN).join("images")).unwrap();
        let tmp2 = Tmp::new("p2");
        symlink(other.root.join(".puppeteer"), tmp2.root.join(".puppeteer")).unwrap();
        assert_eq!(run_image_dirs(&tmp2.root), Vec::<PathBuf>::new());
    }

    #[test]
    fn only_a_run_s_inline_html_folder_is_accepted_and_served() {
        let tmp = Tmp::new("p");
        fill_runs(&tmp.root);
        let runs = runs(&tmp.root);
        let run = runs.join(RUN);
        let html = run.join("inline-html");
        // Not made yet: nothing to serve.
        assert_eq!(run_inline_html_dir(&html), None);
        std::fs::create_dir_all(&html).unwrap();
        assert_eq!(run_inline_html_dir(&html), Some(html.clone()));
        // Never the run folder, its other folders or the runs folder.
        assert_eq!(run_inline_html_dir(&run), None);
        assert_eq!(run_inline_html_dir(&run.join("mcp-results")), None);
        assert_eq!(run_inline_html_dir(&run.join("images")), None);
        assert_eq!(run_inline_html_dir(&runs), None);
        assert_eq!(run_inline_html_dir(&html.join("..")), None);
        // And the pages folder is no images folder.
        assert_eq!(run_images_dir(&html), None);
        let bad_id = runs.join("..x").join("inline-html");
        std::fs::create_dir_all(&bad_id).unwrap();
        assert_eq!(run_inline_html_dir(&bad_id), None);
        let elsewhere = tmp.root.join("x").join("runs").join(RUN).join("inline-html");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(run_inline_html_dir(&elsewhere), None);
        // Served: the run's pages only, not its log, MCP results or another run's pages.
        let mut dirs = asset_dirs(std::slice::from_ref(&tmp.root), None, no_trees);
        dirs.push(html.clone());
        assert!(served(&dirs, &html.join("0123456789abcdef.html")));
        assert!(!served(&dirs, &runs.join(format!("{RUN}.log"))));
        assert!(!served(&dirs, &run.join("mcp-results").join("r1.json")));
        let sibling = runs.join("9a8b7c6d-0000-4000-8000-000000000000").join("inline-html");
        assert!(!served(&dirs, &sibling.join("0123456789abcdef.html")));
    }

    #[test]
    fn home_accepts_inline_html_only_in_the_root_s_runs_folder() {
        for name in [RELEASE_ROOT, DEBUG_ROOT] {
            let tree = TempTree::new("asset-home-html");
            let (data_root, home_runs, project) = home_root(&tree, name);
            let html = home_runs.join(RUN).join("inline-html");
            let in_project = runs(&project).join(RUN).join("inline-html");
            std::fs::create_dir_all(&html).unwrap();
            std::fs::create_dir_all(&in_project).unwrap();
            let _scope = ScopedRoot::new(data_root);
            assert_eq!(run_inline_html_dir(&html), Some(html.canonicalize().unwrap()), "{name}");
            assert_eq!(run_inline_html_dir(&in_project), None, "{name}: not the project's");
            assert_eq!(run_inline_html_dir(&home_runs.join(RUN)), None, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_cannot_point_inline_html_out_of_the_project() {
        use std::os::unix::fs::symlink;
        let tmp = Tmp::new("p");
        let out = tmp.base.join("out");
        std::fs::create_dir_all(out.join("inline-html")).unwrap();
        // The pages folder is a link.
        let linked = runs(&tmp.root).join(RUN).join("inline-html");
        std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
        symlink(out.join("inline-html"), &linked).unwrap();
        assert_eq!(run_inline_html_dir(&linked), None);
        // The run folder is a link to a folder holding `inline-html`.
        let linked_run = runs(&tmp.root).join("9a8b7c6d-0000-4000-8000-000000000000");
        symlink(&out, &linked_run).unwrap();
        assert_eq!(run_inline_html_dir(&linked_run.join("inline-html")), None);
    }

    #[test]
    fn git_working_trees_of_a_root_are_added() {
        let trees = |root: &Path| {
            assert_eq!(root, p("/w/repo"));
            vec![p("/w/repo"), p("/w/repo-123")]
        };
        let dirs = asset_dirs(&[p("/w/repo")], None, trees);
        assert_eq!(dirs, [p("/w/repo"), p("/w/repo-123")]);
    }

    #[test]
    fn the_disk_root_and_home_ancestors_are_dropped() {
        let home = p("/Users/me");
        let dirs = asset_dirs(&[p("/"), p("/Users"), p("/Work/p"), p("relative")], Some(&home), no_trees);
        // A project outside HOME is still served.
        assert_eq!(dirs, [p("/Work/p")]);
    }

    #[test]
    fn a_dotfiles_repository_at_home_does_not_open_home() {
        let home = p("/Users/me");
        let trees = |_: &Path| vec![p("/Users/me"), p("/"), p("/Users")];
        let dirs = asset_dirs(&[p("/Users/me/notes")], Some(&home), trees);
        assert_eq!(dirs, [p("/Users/me/notes")]);
    }

    #[test]
    fn duplicates_collapse() {
        let trees = |_: &Path| vec![p("/w/p")];
        let dirs = asset_dirs(&[p("/w/p"), p("/w/p")], None, trees);
        assert_eq!(dirs, [p("/w/p")]);
    }

    async fn db_with(projects: &[(&str, &Path, bool)]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (id, path, trashed) in projects {
            sqlx::query("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES (?, ?, ?, 'c', ?)")
                .bind(id)
                .bind(id)
                .bind(path.to_string_lossy().to_string())
                .bind(trashed.then_some("d"))
                .execute(&db)
                .await
                .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn trashed_projects_are_not_served() {
        let db = db_with(&[("p1", &p("/w/live"), false), ("p2", &p("/w/gone"), true)]).await;
        sqlx::query(
            "INSERT INTO repos (id, project_id, name, path, created_at) VALUES \
             ('r1', 'p1', 'api', ?, 'c'), ('r2', 'p2', 'api', ?, 'c')",
        )
        .bind(p("/w/live-api").to_string_lossy().to_string())
        .bind(p("/w/gone-api").to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
        let served = collect(&db, None).await.unwrap();
        assert_eq!(served, Served { folders: vec![p("/w/live"), p("/w/live-api")], run_images: vec![] });
    }

    #[tokio::test]
    async fn projects_in_the_trash_are_not_roots() {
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
             ('r1', 'p1', 'api', '/w/live/api', 'c'), ('r2', 'p2', 'api', '/w/gone/api', 'c')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let mut roots = live_project_roots(&db).await.unwrap();
        roots.sort();
        assert_eq!(roots, ["/w/live", "/w/live/api"]);
    }

    #[tokio::test]
    async fn a_refresh_serves_the_run_images_of_live_projects_only() {
        let live = Tmp::new("live");
        let gone = Tmp::new("gone");
        fill_runs(&live.root);
        fill_runs(&gone.root);
        let db = db_with(&[("p1", &live.root, false), ("p2", &gone.root, true)]).await;
        let served = collect(&db, None).await.unwrap();
        assert_eq!(served.folders, [live.root.clone()]);
        assert_eq!(served.run_images, [runs(&live.root).join(RUN).join("images")]);
    }

    /// A home root of each name beside a project; `p` holds the project.
    fn home_root(tree: &TempTree, name: &str) -> (DataRoot, PathBuf, PathBuf) {
        let root = tree.path().join("home").join(name);
        let project = tree.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        (DataRoot::home(root.clone(), tree.path().join("app-data")), root.join("runs"), project)
    }

    #[tokio::test]
    async fn home_serves_a_run_s_images_from_the_root_s_runs_folder_only() {
        for name in [RELEASE_ROOT, DEBUG_ROOT] {
            let tree = TempTree::new("asset-home");
            let (data_root, home_runs, project) = home_root(&tree, name);
            fill_runs_at(&home_runs);
            // The same run in the project's folder, as Legacy would have it.
            fill_runs(&project);
            let images = home_runs.join(RUN).join("images");
            let db = db_with(&[("p1", &project, false), ("p2", &tree.path().join("gone"), true)]).await;
            // A run of a project in the Trash, and a folder no run owns: not served.
            let (gone, orphan) = ("1a2b3c4d-0000-4000-8000-000000000001", "1a2b3c4d-0000-4000-8000-000000000002");
            sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES (?, 'p1', 'session', 'c'), (?, 'p2', 'session', 'c')")
                .bind(RUN)
                .bind(gone)
                .execute(&db)
                .await
                .unwrap();
            for id in [gone, orphan] {
                write(&home_runs.join(id).join("images").join("1f2e3d4c5b6a7980.png"));
            }
            {
                let _scope = ScopedRoot::new(data_root);
                assert_eq!(run_images_dir(&images), Some(images.canonicalize().unwrap()), "{name}");
                assert_eq!(run_images_dir(&runs(&project).join(RUN).join("images")), None, "{name}: not the project's");
                assert_eq!(run_images_dir(&home_runs.join(RUN).join("mcp-results")), None, "{name}");
                let served_now = collect(&db, None).await.unwrap();
                assert_eq!(served_now.run_images, [images.canonicalize().unwrap()], "{name}");
                let mut dirs = served_now.folders.clone();
                dirs.extend(served_now.run_images);
                let real_runs = home_runs.canonicalize().unwrap();
                assert!(served(&dirs, &real_runs.join(RUN).join("images").join("1f2e3d4c5b6a7980.png")), "{name}");
                assert!(!served(&dirs, &real_runs.join(format!("{RUN}.log"))), "{name}");
                assert!(!served(&dirs, &real_runs.join(RUN).join("mcp-results").join("r1.json")), "{name}");
            }
            // Legacy never looks in the home root.
            let _scope = ScopedRoot::new(DataRoot::legacy(tree.path().join("app-data")));
            let legacy = collect(&db, None).await.unwrap();
            assert_eq!(legacy.run_images, [runs(&project.canonicalize().unwrap()).join(RUN).join("images")], "{name}");
            db.close().await;
        }
    }

    #[cfg(unix)]
    #[test]
    fn home_refuses_run_images_behind_a_symlink() {
        use std::os::unix::fs::symlink;
        for name in [RELEASE_ROOT, DEBUG_ROOT] {
            let tree = TempTree::new("asset-home-link");
            let (data_root, home_runs, _) = home_root(&tree, name);
            let _scope = ScopedRoot::new(data_root);
            let out = tree.path().join("out");
            std::fs::create_dir_all(out.join(RUN).join("images")).unwrap();
            // The runs folder is a link.
            std::fs::create_dir_all(home_runs.parent().unwrap()).unwrap();
            symlink(&out, &home_runs).unwrap();
            assert_eq!(run_images_dir(&home_runs.join(RUN).join("images")), None, "{name}");
            assert_eq!(run_images_in(&crate::data_root::get(), &home_runs), Vec::<PathBuf>::new(), "{name}");
            std::fs::remove_file(&home_runs).unwrap();
            // The run folder is a link.
            std::fs::create_dir_all(&home_runs).unwrap();
            symlink(out.join(RUN), home_runs.join(RUN)).unwrap();
            assert_eq!(run_images_dir(&home_runs.join(RUN).join("images")), None, "{name}");
            // The images folder is a link.
            let other = "9a8b7c6d-0000-4000-8000-000000000000";
            std::fs::create_dir_all(home_runs.join(other)).unwrap();
            symlink(out.join(RUN).join("images"), home_runs.join(other).join("images")).unwrap();
            assert_eq!(run_images_dir(&home_runs.join(other).join("images")), None, "{name}");
            assert_eq!(run_images_in(&crate::data_root::get(), &home_runs), Vec::<PathBuf>::new(), "{name}");
        }
    }
}
