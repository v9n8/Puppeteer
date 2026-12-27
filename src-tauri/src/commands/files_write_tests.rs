//! Where the file viewer's editor may save: the project, its worktrees and the
//! system temp dir, never the rest of HOME (reads keep the wider preview roots).
//! The root itself must be a live Project or a known run's worktree (`write_root`).

use super::write_root::WRITE_ROOT_NOT_ALLOWED;
use super::*;
use crate::db::Db;

/// A fresh, empty folder under the system temp dir.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-write-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

/// A Project row whose path is `path` as given (not canonicalized, like `add_project`).
async fn project(db: &Db, id: &str, path: &str, trashed: bool) {
    sqlx::query("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES (?, ?, ?, 'c', ?)")
        .bind(id)
        .bind(id)
        .bind(path)
        .bind(trashed.then_some("d"))
        .execute(db)
        .await
        .unwrap();
}

async fn run(db: &Db, id: &str, project_id: &str, worktree: &str, trashed: bool) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, created_at, worktree_path, deleted_at) VALUES (?, ?, 'worker', 'c', ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(worktree)
    .bind(trashed.then_some("d"))
    .execute(db)
    .await
    .unwrap();
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// A folder holding `f.txt` = "keep".
fn folder_with_file(label: &str) -> PathBuf {
    let dir = scratch(label);
    std::fs::write(dir.join("f.txt"), "keep").unwrap();
    dir
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn refused() -> Result<(), String> {
    Err(WRITE_ROOT_NOT_ALLOWED.to_string())
}

/// HOME and a throwaway folder inside it (`~/.cache/puppeteer-tests/<uuid>`, holding `h.txt` =
/// "keep"), or None (skipped) where there is no HOME, it cannot be written, or it sits in
/// system temp (a write root anyway). Never a fake HOME: `home_dir()` reads the process-wide
/// `HOME`, and setting it here would race every other test thread that reads it.
fn home_folder() -> Option<(PathBuf, PathBuf)> {
    let Some(home) = crate::home::home_dir() else {
        eprintln!("skip: no home folder in this environment");
        return None;
    };
    let dir = home.join(".cache").join("puppeteer-tests").join(uuid::Uuid::new_v4().to_string());
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("skip: cannot create {}: {e}", dir.display());
        return None;
    }
    std::fs::write(dir.join("h.txt"), "keep").unwrap();
    if temp_root_allows(&dir.canonicalize().unwrap()) {
        eprintln!("skip: HOME is under the system temp dir");
        drop_home_folder(&dir);
        return None;
    }
    Some((home, dir))
}

fn drop_home_folder(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir(dir.parent().unwrap());
}

fn refused_all(results: &[(&'static str, Result<String, String>)]) {
    let wrong: Vec<_> = results.iter().filter(|(_, r)| *r != Err(WRITE_ROOT_NOT_ALLOWED.to_string())).collect();
    assert!(wrong.is_empty(), "not refused: {wrong:?}");
}

/// Every entry under `dir`, sorted: `rel/path=content` for a file, `rel/` for a folder.
fn listing(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                out.push(format!("{rel}/"));
                walk(base, &path, out);
            } else {
                out.push(format!("{rel}={}", read(&path)));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// The file tree's seven write commands on the folder `rel` of `root` (holding `f.txt` and
/// `sub/`), each tagged with its name; the import drops `outside/f.txt`. `delete_entry` gets a
/// missing entry: let through, it stops at "Not found" and never reaches the OS trash.
async fn every_command(db: &Db, root: &str, rel: &Path, outside: &Path) -> Vec<(&'static str, Result<String, String>)> {
    let root = root.to_string();
    let dir = s(rel).to_string();
    let at = |name: &str| s(&rel.join(name)).to_string();
    let dropped = vec![s(&outside.join("f.txt")).to_string()];
    vec![
        ("create_dir", create_dir_in(db, root.clone(), dir.clone(), "new-dir".into()).await),
        ("create_file", create_file_in(db, root.clone(), dir.clone(), "new.txt".into()).await),
        ("rename_entry", rename_entry_in(db, root.clone(), at("f.txt"), "renamed.txt".into()).await),
        ("delete_entry", delete_entry_in(db, root.clone(), at("missing.txt")).await.map(|()| String::new())),
        ("copy_entry", copy_entry_in(db, root.clone(), at("f.txt"), at("sub")).await),
        ("move_entry", move_entry_in(db, root.clone(), at("f.txt"), at("sub")).await),
        ("import_external_entries", import_external_entries_in(db, root, dropped, dir).await.map(|v| v.join(","))),
    ]
}

/// The project lives in the HOME folder too, outside temp, so the project root itself (not the
/// temp root) must allow its own save.
#[tokio::test]
async fn a_file_in_home_outside_the_project_is_not_written() {
    let Some((home, dir)) = home_folder() else { return };
    let home = home.canonicalize().unwrap();
    let file = dir.join("h.txt");
    let project_dir = dir.join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(project_dir.join("p.txt"), "old").unwrap();
    // A git working tree around the project that does not hold HOME (say, a repository at
    // `~/.cache`) is a write root, so the save would land.
    if worktrees::list(&project_dir.canonicalize().unwrap()).iter().any(|t| !home.starts_with(t)) {
        eprintln!("skip: a git working tree that does not hold HOME surrounds the project");
        drop_home_folder(&dir);
        return;
    }
    let db = db().await;
    project(&db, "p", s(&project_dir), false).await;

    let res = write_within(&db, s(&project_dir), s(&file), "x").await;
    let own = write_within(&db, s(&project_dir), "p.txt", "new").await;
    let after = (read(&file), read(&project_dir.join("p.txt")));
    drop_home_folder(&dir);

    assert_eq!(res, Err("Refusing to write a file outside the project".to_string()));
    assert_eq!(after.0, "keep");
    assert_eq!(own, Ok(()));
    assert_eq!(after.1, "new");
}

#[tokio::test]
async fn files_in_the_project_and_in_temp_are_still_written() {
    let project_dir = scratch("project");
    let outside = scratch("outside");
    std::fs::write(project_dir.join("p.txt"), "old").unwrap();
    std::fs::write(outside.join("t.txt"), "old").unwrap();
    let temp_file = outside.join("t.txt");
    let db = db().await;
    project(&db, "p", s(&project_dir), false).await;

    let in_project = write_within(&db, s(&project_dir), "p.txt", "new").await;
    let in_temp = write_within(&db, s(&project_dir), s(&temp_file), "new").await;
    let after = (read(&project_dir.join("p.txt")), read(&temp_file));
    let _ = std::fs::remove_dir_all(&project_dir);
    let _ = std::fs::remove_dir_all(&outside);

    assert_eq!(in_project, Ok(()));
    assert_eq!(in_temp, Ok(()));
    assert_eq!(after.0, "new");
    assert_eq!(after.1, "new");
}

/// HOME is not a Project: neither a file under it nor one in system temp (a write root of its
/// own) may be saved with HOME as the root.
#[tokio::test]
async fn home_as_the_root_is_refused() {
    let Some((home, dir)) = home_folder() else { return };
    let temp = folder_with_file("home-temp");
    let db = db().await;

    let in_home = write_within(&db, s(&home), s(&dir.join("h.txt")), "x").await;
    let in_temp = write_within(&db, s(&home), s(&temp.join("f.txt")), "x").await;
    let after = (read(&dir.join("h.txt")), read(&temp.join("f.txt")));
    drop_home_folder(&dir);
    let _ = std::fs::remove_dir_all(&temp);

    assert_eq!(in_home, refused());
    assert_eq!(in_temp, refused());
    assert_eq!(after, ("keep".to_string(), "keep".to_string()));
}

/// A legacy Project row at HOME does not make HOME a save root.
#[tokio::test]
async fn a_project_row_at_home_does_not_open_home() {
    let Some((home, dir)) = home_folder() else { return };
    let db = db().await;
    project(&db, "home", s(&home), false).await;

    let res = write_within(&db, s(&home), s(&dir.join("h.txt")), "x").await;
    let after = read(&dir.join("h.txt"));
    drop_home_folder(&dir);

    assert_eq!(res, refused());
    assert_eq!(after, "keep");
}

/// A Project whose folder is a link to HOME resolves to HOME: the stored string matching the
/// sent one does not beat the HOME rule.
#[cfg(unix)]
#[tokio::test]
async fn a_project_linked_to_home_is_refused() {
    let Some((home, dir)) = home_folder() else { return };
    let links = scratch("home-link");
    let link = links.join("home");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let db = db().await;
    project(&db, "link", s(&link), false).await;

    let res = write_within(&db, s(&link), s(&dir.join("h.txt")), "x").await;
    let after = read(&dir.join("h.txt"));
    drop_home_folder(&dir);
    let _ = std::fs::remove_dir_all(&links);

    assert_eq!(res, refused());
    assert_eq!(after, "keep");
}

#[tokio::test]
async fn the_disk_root_is_refused_whatever_the_db_says() {
    let disk = std::env::temp_dir().canonicalize().unwrap().ancestors().last().unwrap().to_path_buf();
    let dir = folder_with_file("disk");
    let db = db().await;
    project(&db, "disk", s(&disk), false).await;

    let res = write_within(&db, s(&disk), s(&dir.join("f.txt")), "x").await;
    let after = read(&dir.join("f.txt"));
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(res, refused());
    assert_eq!(after, "keep");
}

/// Stored paths are raw (`add_project` keeps what the user gave): the match is on the folder,
/// not the string, so a canonical root (macOS `/private/var/…` for `/var/…`) or a trailing
/// slash still finds its Project.
#[tokio::test]
async fn a_live_projects_folder_saves() {
    let dir = folder_with_file("live");
    let db = db().await;
    project(&db, "p", s(&dir), false).await;

    let raw = write_within(&db, s(&dir), "f.txt", "raw").await;
    let canonical = write_within(&db, s(&dir.canonicalize().unwrap()), "f.txt", "canonical").await;
    let slash = write_within(&db, &format!("{}/", s(&dir)), "f.txt", "slash").await;
    let after = read(&dir.join("f.txt"));
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!((raw, canonical, slash), (Ok(()), Ok(()), Ok(())));
    assert_eq!(after, "slash");
}

#[tokio::test]
async fn a_live_runs_worktree_saves() {
    let repo = scratch("repo");
    let tree = folder_with_file("tree");
    let db = db().await;
    project(&db, "p", s(&repo), false).await;
    run(&db, "r", "p", s(&tree), false).await;

    let res = write_within(&db, s(&tree), s(&tree.join("f.txt")), "new").await;
    let after = read(&tree.join("f.txt"));
    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&tree);

    assert_eq!(res, Ok(()));
    assert_eq!(after, "new");
}

/// A Project in the Trash is no save root; restored, it is one again.
#[tokio::test]
async fn a_trashed_projects_folder_is_refused() {
    let dir = folder_with_file("trashed");
    let db = db().await;
    project(&db, "p", s(&dir), true).await;

    let trashed = write_within(&db, s(&dir), "f.txt", "x").await;
    let kept = read(&dir.join("f.txt"));
    sqlx::query("UPDATE projects SET deleted_at = NULL").execute(&db).await.unwrap();
    let restored = write_within(&db, s(&dir), "f.txt", "new").await;
    let after = read(&dir.join("f.txt"));
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(trashed, refused());
    assert_eq!(kept, "keep");
    assert_eq!(restored, Ok(()));
    assert_eq!(after, "new");
}

/// Stands for `~/.ssh`: an existing folder that no Project or run owns. A Project's sub-folder
/// or parent folder is not the Project either (the match is exact, not a prefix), and a run
/// whose worktree is gone from disk is skipped, not an error.
#[tokio::test]
async fn a_folder_no_project_or_run_owns_is_refused() {
    let owned = folder_with_file("owned");
    std::fs::create_dir_all(owned.join("sub")).unwrap();
    std::fs::write(owned.join("sub").join("s.txt"), "keep").unwrap();
    let stray = folder_with_file("stray");
    let parent = scratch("parent");
    let child = parent.join("child");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("c.txt"), "keep").unwrap();
    let db = db().await;
    project(&db, "owned", s(&owned), false).await;
    project(&db, "child", s(&child), false).await;
    run(&db, "r", "owned", s(&owned.join("missing-tree")), false).await;

    let unowned = write_within(&db, s(&stray), "f.txt", "x").await;
    let sub = write_within(&db, s(&owned.join("sub")), "s.txt", "x").await;
    let above = write_within(&db, s(&parent), "child/c.txt", "x").await;
    let after = (read(&stray.join("f.txt")), read(&owned.join("sub").join("s.txt")), read(&child.join("c.txt")));
    for dir in [&owned, &stray, &parent] {
        let _ = std::fs::remove_dir_all(dir);
    }

    assert_eq!((unowned, sub, above), (refused(), refused(), refused()));
    assert_eq!(after, ("keep".to_string(), "keep".to_string(), "keep".to_string()));
}

/// Only runs that are live, of a live Project, lend their worktree.
#[tokio::test]
async fn a_trashed_run_or_a_run_of_a_trashed_project_is_refused() {
    let repo = scratch("repo");
    let trashed_repo = scratch("trashed-repo");
    let tree = folder_with_file("run-trashed");
    let orphan = folder_with_file("run-orphan");
    let db = db().await;
    project(&db, "p", s(&repo), false).await;
    project(&db, "gone", s(&trashed_repo), true).await;
    run(&db, "r1", "p", s(&tree), true).await;
    run(&db, "r2", "gone", s(&orphan), false).await;

    let trashed_run = write_within(&db, s(&tree), "f.txt", "x").await;
    let trashed_project = write_within(&db, s(&orphan), "f.txt", "x").await;
    let after = (read(&tree.join("f.txt")), read(&orphan.join("f.txt")));
    for dir in [&repo, &trashed_repo, &tree, &orphan] {
        let _ = std::fs::remove_dir_all(dir);
    }

    assert_eq!((trashed_run, trashed_project), (refused(), refused()));
    assert_eq!(after, ("keep".to_string(), "keep".to_string()));
}

/// No answer from the DB is no permission (fail closed).
#[tokio::test]
async fn a_db_error_refuses_the_save() {
    let dir = folder_with_file("db-error");
    let db = db().await;
    project(&db, "p", s(&dir), false).await;
    db.close().await;

    let res = write_within(&db, s(&dir), "f.txt", "x").await;
    let after = read(&dir.join("f.txt"));
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(res, refused());
    assert_eq!(after, "keep");
}

#[tokio::test]
async fn a_missing_root_keeps_its_own_error() {
    let dir = scratch("missing");
    let gone = dir.join("gone");
    let db = db().await;
    project(&db, "p", s(&gone), false).await;

    let res = write_within(&db, s(&gone), "f.txt", "x").await;
    let _ = std::fs::remove_dir_all(&dir);

    assert!(res.as_ref().is_err_and(|e| e.starts_with("invalid project path: ")), "{res:?}");
}

/// HOME is no root for the file tree either, a Project row at HOME included: every command is
/// refused before it touches the disk.
#[tokio::test]
async fn every_file_command_refuses_home_as_the_root() {
    let Some((home, dir)) = home_folder() else { return };
    std::fs::write(dir.join("f.txt"), "keep").unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    let outside = folder_with_file("home-outside");
    let db = db().await;
    project(&db, "home", s(&home), false).await;

    let before = listing(&dir);
    let results = every_command(&db, s(&home), dir.strip_prefix(&home).unwrap(), &outside).await;
    let after = (listing(&dir), listing(&outside));
    drop_home_folder(&dir);
    let _ = std::fs::remove_dir_all(&outside);

    refused_all(&results);
    assert_eq!(after.0, before);
    assert_eq!(after.1, ["f.txt=keep"]);
}

/// A folder above HOME (a Project at `/Users`) holds HOME's own entries: no write goes through it.
#[tokio::test]
async fn a_project_above_home_is_refused() {
    let Some((home, dir)) = home_folder() else { return };
    let Some(above) = home.parent().map(Path::to_path_buf) else {
        drop_home_folder(&dir);
        return;
    };
    std::fs::write(dir.join("f.txt"), "keep").unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    let outside = folder_with_file("above-outside");
    let db = db().await;
    project(&db, "above", s(&above), false).await;

    let before = listing(&dir);
    let results = every_command(&db, s(&above), dir.strip_prefix(&above).unwrap(), &outside).await;
    let save = write_within(&db, s(&above), s(&dir.join("h.txt")), "x").await;
    let after = (listing(&dir), listing(&outside));
    drop_home_folder(&dir);
    let _ = std::fs::remove_dir_all(&outside);

    refused_all(&results);
    assert_eq!(save, refused());
    assert_eq!(after.0, before);
    assert_eq!(after.1, ["f.txt=keep"]);
}

#[tokio::test]
async fn every_file_command_refuses_the_disk_root() {
    let disk = std::env::temp_dir().canonicalize().unwrap().ancestors().last().unwrap().to_path_buf();
    let dir = folder_with_file("disk-ops");
    std::fs::create_dir(dir.join("sub")).unwrap();
    let outside = folder_with_file("disk-outside");
    let db = db().await;
    project(&db, "disk", s(&disk), false).await;

    let before = listing(&dir);
    let rel = dir.canonicalize().unwrap().strip_prefix(&disk).unwrap().to_path_buf();
    let results = every_command(&db, s(&disk), &rel, &outside).await;
    let after = (listing(&dir), listing(&outside));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);

    refused_all(&results);
    assert_eq!(after.0, before);
    assert_eq!(after.1, ["f.txt=keep"]);
}

/// A live Project (its raw path, as stored) and a live run's worktree keep every command.
#[tokio::test]
async fn the_file_commands_work_in_a_live_project() {
    let dir = folder_with_file("ops");
    std::fs::create_dir(dir.join("sub")).unwrap();
    let outside = folder_with_file("ops-outside");
    let repo = scratch("ops-repo");
    let tree = scratch("ops-tree");
    let db = db().await;
    project(&db, "p", s(&dir), false).await;
    project(&db, "q", s(&repo), false).await;
    run(&db, "r", "q", s(&tree), false).await;

    let root = || s(&dir).to_string();
    let results = [
        create_dir_in(&db, root(), "".into(), "d".into()).await,
        create_file_in(&db, root(), "".into(), "n.txt".into()).await,
        rename_entry_in(&db, root(), "f.txt".into(), "r.txt".into()).await,
        copy_entry_in(&db, root(), "r.txt".into(), "d".into()).await,
        move_entry_in(&db, root(), "n.txt".into(), "d".into()).await,
        import_external_entries_in(&db, root(), vec![s(&outside.join("f.txt")).into()], "".into()).await.map(|v| v.join(",")),
        delete_entry_in(&db, root(), "missing.txt".into()).await.map(|()| String::new()),
        create_file_in(&db, s(&tree).into(), "".into(), "t.txt".into()).await,
    ];
    let after = (listing(&dir), listing(&tree));
    for d in [&dir, &outside, &repo, &tree] {
        let _ = std::fs::remove_dir_all(d);
    }

    let expected = [Ok("d"), Ok("n.txt"), Ok("r.txt"), Ok("d/r.txt"), Ok("d/n.txt"), Ok("f.txt"), Err("Not found: missing.txt"), Ok("t.txt")];
    assert_eq!(results, expected.map(|r| r.map(String::from).map_err(String::from)));
    assert_eq!(after.0, ["d/", "d/n.txt=", "d/r.txt=keep", "f.txt=keep", "r.txt=keep", "sub/"]);
    assert_eq!(after.1, ["t.txt="]);
}
