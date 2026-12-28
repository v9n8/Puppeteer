//! Which project a Claude or Codex session started outside Puppeteer belongs to.
//!
//! The folder the CLI ran in need not be a project's: `claude` / `codex` is
//! often started in a subfolder (`repo/tasks/#32`) or in a git worktree of the
//! repository, even one beside it (`../repo-123`). Claude files the transcript
//! under that folder (`~/.claude/projects/<encoded cwd>/`); Codex records it as
//! `session_meta.cwd` of a rollout filed by date. A session belongs to project
//! P when the first `cwd` its transcript records is
//! inside one of P's roots: P's folder, or the same place in any working tree of
//! P's repository (`files::worktrees::list`, which leaves out stale and
//! symlinked trees). Several projects can claim a folder (nested projects, a
//! worktree registered as a project of its own): the longest root wins; on a
//! tie a project's own folder beats a worktree root, then a project in the
//! repository's main working tree beats one in a linked tree. A session that already
//! has a run stays with that run's project, so a Conductor worker's session is
//! never mirrored a second time.
//!
//! Claude's encoded folder name only narrows the candidates: `encode_project_dir`
//! turns every non-alphanumeric into `-`, so `/x/app-tasks` and `/x/app/tasks`
//! share it. The decision is made on the recorded cwd, path component by
//! path component.
//!
//! A session imported from another folder keeps it in `runs.session_cwd`, and a
//! resume runs there ([`run_cwd`]): Claude only finds the transcript again
//! under that folder, and Codex goes on in the folder the thread worked in.

use super::claude_project_dir::{name_may_match, store_dirs};
use super::sessions::{upsert_claude_session_in, SyncOutcome};
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a project's roots are kept before git's metadata is read again.
const ROOTS_FRESH: Duration = Duration::from_secs(30);
/// A transcript no project claims re-reads roots older than this once, so a
/// worktree added since the last read is seen at its first session.
const ROOTS_RETRY: Duration = Duration::from_secs(5);

/// Roots per project folder, and when they were read. The watcher asks on
/// every transcript change; git's metadata is read at most once per window.
static ROOTS: LazyLock<Mutex<HashMap<String, (Instant, Vec<Root>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Debug, PartialEq)]
struct Root {
    path: PathBuf,
    /// The project's own folder (as given or resolved), not a worktree's copy of it.
    own: bool,
    /// The project sits in its repository's main working tree.
    main: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// The first `cwd` a transcript records: the folder the CLI ran in, which names
/// the folder the transcript is filed under.
pub(crate) fn transcript_cwd(file: &Path) -> Option<String> {
    let reader = std::io::BufReader::new(std::fs::File::open(file).ok()?);
    reader.lines().map_while(Result::ok).filter(|l| l.contains("\"cwd\"")).find_map(|line| {
        let v: serde_json::Value = serde_json::from_str(&line).ok()?;
        v.get("cwd")?.as_str().map(str::to_string)
    })
}

/// The `projects/` folders Claude files transcripts under: `~/.claude`'s and
/// every managed account's.
pub(crate) async fn store_roots(db: &sqlx::SqlitePool) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = crate::home::home_dir()
        .map(|home| home.join(".claude").join("projects"))
        .into_iter()
        .collect();
    roots.extend(
        crate::commands::claude_accounts::account_config_dirs(db).await.into_iter().map(|cfg| PathBuf::from(cfg).join("projects")),
    );
    roots
}

/// The existing transcript folders of a session started in `cwd`, in store order
/// (several in one store only for a name the CLI cut).
pub(crate) fn session_dirs(stores: &[PathBuf], cwd: &str) -> Vec<PathBuf> {
    stores.iter().flat_map(|s| store_dirs(s, cwd)).collect()
}

/// The folder a session of this run was started in, when it is not the project's.
pub(crate) async fn stored_cwd(db: &sqlx::SqlitePool, project_id: &str, session_id: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT session_cwd FROM runs WHERE project_id = ? AND session_id = ?")
        .bind(project_id)
        .bind(session_id)
        .fetch_optional(db)
        .await
        .map(Option::flatten)
        .map_err(|e| e.to_string())
}

/// The folder a run works in: a Conductor worker's worktree
/// (`conductor::worktree::run_dir`), else the folder its session was started in
/// while it still exists, else the project folder.
pub(crate) async fn run_cwd(
    project: &str,
    worktree: Option<String>,
    session_cwd: Option<String>,
    run_id: &str,
) -> Result<String, String> {
    if worktree.is_none() {
        if let Some(cwd) = session_cwd {
            if Path::new(&cwd).is_dir() {
                return Ok(cwd);
            }
            // A deleted folder or a removed worktree: the resume copies the
            // transcript into the project folder's store and goes on there.
            tracing::info!(event = "session_cwd_missing", run_id, cwd = %cwd);
        }
    }
    crate::conductor::worktree::run_dir(project, worktree, run_id).await
}

/// Where `project`'s sessions can run: its folder, as given and resolved, and
/// the same place in every working tree of its repository.
fn read_roots(project: &str) -> Vec<Root> {
    let given = PathBuf::from(project);
    let mut roots = vec![Root { path: given.clone(), own: true, main: false }];
    let Ok(real) = given.canonicalize() else {
        return roots;
    };
    if real != given {
        roots.push(Root { path: real.clone(), own: true, main: false });
    }
    let trees = crate::commands::files::worktrees::list(&real);
    // The project's working tree: the deepest tree holding it.
    let Some(home) = trees.iter().filter(|t| real.starts_with(t)).max_by_key(|t| t.components().count()) else {
        return roots;
    };
    let Ok(place) = real.strip_prefix(home) else {
        return roots;
    };
    // `list` already proved the tree; only the main one has a `.git` folder.
    let main = std::fs::symlink_metadata(home.join(".git")).is_ok_and(|m| m.is_dir());
    roots.iter_mut().for_each(|r| r.main = main);
    for tree in &trees {
        // `join("")` would add a trailing separator.
        let path = if place.as_os_str().is_empty() { tree.clone() } else { tree.join(place) };
        if !roots.iter().any(|r| r.path == path) {
            roots.push(Root { path, own: false, main });
        }
    }
    roots
}

fn roots_of(project: &str, max_age: Duration) -> Vec<Root> {
    let cached = ROOTS.lock().unwrap_or_else(|e| e.into_inner()).get(project).cloned();
    if let Some((_, roots)) = cached.filter(|(at, _)| at.elapsed() < max_age) {
        return roots;
    }
    let roots = read_roots(project);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner()).insert(project.to_string(), (Instant::now(), roots.clone()));
    roots
}

/// Every project with its roots, read again when older than `max_age`.
fn claimants(projects: &[Project], max_age: Duration) -> Vec<(&Project, Vec<Root>)> {
    projects.iter().map(|p| (p, roots_of(&p.path, max_age))).collect()
}

/// The project whose root holds `cwd`: the longest root; on a tie a project's
/// own folder over a worktree root, then a project in the main working tree
/// over one in a linked tree. `/` never claims anything.
fn pick<'a>(cwd: &Path, claimants: &[(&'a Project, Vec<Root>)]) -> Option<&'a Project> {
    if !cwd.is_absolute() {
        return None;
    }
    claimants
        .iter()
        .flat_map(|(p, roots)| roots.iter().map(move |r| (*p, r)))
        .filter(|(_, r)| r.path.parent().is_some() && starts_with_folded(cwd, &r.path, cfg!(windows)))
        .max_by_key(|(_, r)| (r.path.components().count(), r.own, r.main))
        .map(|(p, _)| p)
}

/// `path` is `root` or below it, comparing whole components like `Path::starts_with`; on
/// Windows (`fold`) ASCII case is ignored, as NTFS does (`c:\users\…` vs `C:\Users\…`).
fn starts_with_folded(path: &Path, root: &Path, fold: bool) -> bool {
    if !fold {
        return path.starts_with(root);
    }
    let mut parts = path.components();
    root.components().all(|r| {
        parts.next().is_some_and(|p| match (p.as_os_str().to_str(), r.as_os_str().to_str()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => p == r,
        })
    })
}

/// [`pick`] over every project, reading roots again once when none claims `cwd`.
pub(crate) fn owner<'a>(cwd: &str, projects: &'a [Project]) -> Option<&'a Project> {
    let cwd = Path::new(cwd);
    pick(cwd, &claimants(projects, ROOTS_FRESH)).or_else(|| pick(cwd, &claimants(projects, ROOTS_RETRY)))
}

/// [`may_hold`] for the roots of the project at `project`.
pub(crate) fn project_may_hold(dir_name: &str, project: &str) -> bool {
    may_hold(dir_name, &roots_of(project, ROOTS_FRESH))
}

/// Cheap pre-check on a transcript folder's name: it can only hold sessions of
/// a root whose encoded path it starts with. Never the decision (module docs).
fn may_hold(dir_name: &str, roots: &[Root]) -> bool {
    roots.iter().any(|r| r.path.to_str().is_some_and(|p| name_may_match(dir_name, p)))
}

pub(crate) async fn projects(db: &sqlx::SqlitePool) -> Result<Vec<Project>, String> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, path FROM projects").fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|(id, name, path)| Project { id, name, path }).collect())
}

/// The project a changed Claude transcript belongs to ([`owner_of_session`]).
pub(crate) async fn owner_of_file(db: &sqlx::SqlitePool, file: &Path, session_id: &str) -> Option<(Project, Option<String>)> {
    let dir_name = file.parent()?.file_name()?.to_str()?;
    let all = projects(db).await.ok()?;
    let held = |max_age| claimants(&all, max_age).iter().any(|(_, roots)| may_hold(dir_name, roots));
    if !held(ROOTS_FRESH) && !held(ROOTS_RETRY) {
        return None;
    }
    owner_of_session(db, session_id, || transcript_cwd(file)).await
}

/// The project a session belongs to, and the folder to mirror it with: `None`
/// when a run already holds the session (it knows its own). `cwd` reads the
/// folder the session was started in; it is only asked for a new session.
pub(crate) async fn owner_of_session(
    db: &sqlx::SqlitePool,
    session_id: &str,
    cwd: impl FnOnce() -> Option<String>,
) -> Option<(Project, Option<String>)> {
    let all = projects(db).await.ok()?;
    let run: Option<String> = sqlx::query_scalar("SELECT project_id FROM runs WHERE session_id = ? LIMIT 1")
        .bind(session_id)
        .fetch_optional(db)
        .await
        .ok()?;
    if let Some(project_id) = run {
        return all.into_iter().find(|p| p.id == project_id).map(|p| (p, None));
    }
    let cwd = cwd()?;
    let project = owner(&cwd, &all)?.clone();
    Some((project, Some(cwd)))
}

/// What a reconcile pass decides sessions on: every project, and the run
/// (project, stored cwd) already holding each session id.
pub(crate) struct Claims {
    projects: Vec<Project>,
    runs: HashMap<String, (String, Option<String>)>,
}

impl Claims {
    pub(crate) async fn load(db: &sqlx::SqlitePool) -> Result<Self, String> {
        let runs = sqlx::query_as::<_, (String, String, Option<String>)>(
            "SELECT session_id, project_id, session_cwd FROM runs WHERE session_id IS NOT NULL",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(sid, pid, cwd)| (sid, (pid, cwd)))
        .collect();
        Ok(Self { projects: projects(db).await?, runs })
    }

    /// The folder to mirror `session_id` into `project` with, when the session
    /// is `project`'s: the one its run stored (else the project folder) when a
    /// run holds it, else `cwd()` when `project` owns that folder.
    pub(crate) fn cwd_for(&self, project: &Project, session_id: &str, cwd: impl FnOnce() -> Option<String>) -> Option<String> {
        match self.runs.get(session_id) {
            Some((pid, stored)) => (*pid == project.id).then(|| stored.clone().unwrap_or_else(|| project.path.clone())),
            None => cwd().filter(|cwd| owner(cwd, &self.projects).is_some_and(|p| p.id == project.id)),
        }
    }
}

/// Mirror every Claude session of `project` found in the `stores`
/// ([`store_roots`]). Returns how many runs were imported or refreshed.
pub(crate) async fn reconcile(db: &sqlx::SqlitePool, project: &Project, stores: &[PathBuf]) -> Result<i64, String> {
    let claims = Claims::load(db).await?;
    let roots = roots_of(&project.path, ROOTS_FRESH);

    let mut seen: HashSet<String> = HashSet::new();
    let mut changed = 0i64;
    for store in stores {
        let Ok(dirs) = std::fs::read_dir(store) else { continue };
        for dir in dirs.flatten() {
            if !dir.file_name().to_str().is_some_and(|name| may_hold(name, &roots)) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(dir.path()) else { continue };
            for entry in entries.flatten() {
                let file = entry.path();
                if file.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let Some(session_id) = file.file_stem().and_then(|s| s.to_str()) else { continue };
                // A session id is unique across stores; the upsert picks the copy.
                if !seen.insert(session_id.to_string()) {
                    continue;
                }
                let Some(cwd) = claims.cwd_for(project, session_id, || transcript_cwd(&file)) else { continue };
                let dirs = session_dirs(stores, &cwd);
                let outcome = upsert_claude_session_in(
                    db, &project.id, &project.name, &project.path, &cwd, session_id, &dirs, None, true,
                )
                .await;
                if let Ok(SyncOutcome::Imported(_) | SyncOutcome::Updated(_)) = outcome {
                    changed += 1;
                }
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::super::claude_project_dir::encode_project_dir;
    use super::*;
    use std::fs;

    fn temp_root(name: &str) -> PathBuf {
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!("puppeteer-scope-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    /// A transcript of one exchange run in `cwd`, filed the way the CLI files it.
    fn transcript(store: &Path, cwd: &Path, session_id: &str) -> PathBuf {
        let user = serde_json::json!({"type": "user", "cwd": s(cwd), "message": {"role": "user", "content": "hello"}});
        let assistant = serde_json::json!({"type": "assistant", "cwd": s(cwd), "message": {"role": "assistant", "content": [{"type": "text", "text": "hi"}]}});
        let file = store.join(encode_project_dir(&s(cwd))).join(format!("{session_id}.jsonl"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("{user}\n{assistant}\n")).unwrap();
        file
    }

    async fn test_db(projects: &[(&str, &Path)]) -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (id, path) in projects {
            sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
                .bind(id)
                .bind(id)
                .bind(s(path))
                .execute(&db)
                .await
                .unwrap();
        }
        db
    }

    fn project(id: &str, path: &Path) -> Project {
        Project { id: id.into(), name: id.into(), path: s(path) }
    }

    /// (project id, session_cwd) of every run holding `session_id`.
    async fn runs_of(db: &sqlx::SqlitePool, session_id: &str) -> Vec<(String, Option<String>)> {
        sqlx::query_as("SELECT project_id, session_cwd FROM runs WHERE session_id = ?")
            .bind(session_id)
            .fetch_all(db)
            .await
            .unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        git(dir, &["init", "-q"]);
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "init"]);
    }

    #[tokio::test]
    async fn a_session_in_a_subfolder_mirrors_into_the_project() {
        let base = temp_root("sub");
        let (proj, cwd, store) = (base.join("entrust-cfk-metaverse"), base.join("entrust-cfk-metaverse/tasks/#32"), base.join("store"));
        fs::create_dir_all(&cwd).unwrap();
        let file = transcript(&store, &cwd, "s1");
        let db = test_db(&[("p1", &proj)]).await;

        assert_eq!(owner_of_file(&db, &file, "s1").await, Some((project("p1", &proj), Some(s(&cwd)))));
        assert_eq!(reconcile(&db, &project("p1", &proj), std::slice::from_ref(&store)).await, Ok(1));
        assert_eq!(runs_of(&db, "s1").await, [("p1".to_string(), Some(s(&cwd)))]);
        // Nothing new the second time; the run now answers for the session.
        assert_eq!(reconcile(&db, &project("p1", &proj), &[store]).await, Ok(0));
        assert_eq!(owner_of_file(&db, &file, "s1").await, Some((project("p1", &proj), None)));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_long_project_path_finds_the_folder_the_cli_cut() {
        let base = temp_root("long");
        let (proj, store) = (s(&base.join("a".repeat(240))), base.join("store"));
        // The CLI cuts a name over 200 and appends a hash this module does not recompute.
        let cut = format!("{}-abc123", &encode_project_dir(&proj)[..200]);
        fs::create_dir_all(store.join(&cut)).unwrap();

        assert_eq!(session_dirs(std::slice::from_ref(&store), &proj), [store.join(&cut)]);
        assert!(project_may_hold(&cut, &proj));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_cwd_under_a_root_ignores_ascii_case_only_with_windows_fold() {
        let root = Path::new("/Users/An/Repo");
        assert!(starts_with_folded(Path::new("/users/an/repo/sub"), root, true));
        assert!(!starts_with_folded(Path::new("/users/an/repo/sub"), root, false));
        assert!(starts_with_folded(Path::new("/users/an/repo"), root, true));
        // Whole components, not a string prefix.
        assert!(!starts_with_folded(Path::new("/users/an/repository"), root, true));
        assert!(!starts_with_folded(Path::new("/users/an"), root, true));
    }

    #[tokio::test]
    async fn a_sibling_folder_with_the_same_encoded_name_is_not_the_project() {
        let base = temp_root("sibling");
        let (proj, sibling, store) = (base.join("entrust-cfk-metaverse"), base.join("entrust-cfk-metaverse-tasks"), base.join("store"));
        let inside = proj.join("tasks");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        // Both encode to the same folder name; only the recorded cwd tells them apart.
        assert_eq!(encode_project_dir(&s(&sibling)), encode_project_dir(&s(&inside)));
        let foreign = transcript(&store, &sibling, "s1");
        transcript(&store, &inside, "s2");
        let db = test_db(&[("p1", &proj)]).await;

        assert_eq!(owner_of_file(&db, &foreign, "s1").await, None);
        assert_eq!(reconcile(&db, &project("p1", &proj), &[store]).await, Ok(1));
        assert!(runs_of(&db, "s1").await.is_empty());
        assert_eq!(runs_of(&db, "s2").await, [("p1".to_string(), Some(s(&inside)))]);
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn nested_projects_give_the_session_to_the_longest_match() {
        let base = temp_root("nested");
        let (outer, inner, store) = (base.join("x"), base.join("x/sub"), base.join("store"));
        let (deep, beside) = (inner.join("foo"), outer.join("other"));
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(&beside).unwrap();
        transcript(&store, &deep, "s1");
        transcript(&store, &beside, "s2");
        transcript(&store, &inner, "s3");
        let db = test_db(&[("outer", &outer), ("inner", &inner)]).await;

        assert_eq!(reconcile(&db, &project("outer", &outer), std::slice::from_ref(&store)).await, Ok(1));
        assert_eq!(reconcile(&db, &project("inner", &inner), &[store]).await, Ok(2));
        assert_eq!(runs_of(&db, "s1").await, [("inner".to_string(), Some(s(&deep)))]);
        assert_eq!(runs_of(&db, "s2").await, [("outer".to_string(), Some(s(&beside)))]);
        // Started in the project folder itself: nothing to remember.
        assert_eq!(runs_of(&db, "s3").await, [("inner".to_string(), None)]);
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn a_linked_worktree_beside_the_project_belongs_to_it() {
        let base = temp_root("worktree");
        let (main, store) = (base.join("repo"), base.join("store"));
        repo(&main);
        git(&main, &["worktree", "add", "-q", "-b", "side", "../repo-123"]);
        git(&main, &["worktree", "add", "-q", "-b", "own", "../repo-own"]);
        let in_tree = base.join("repo-123/sub");
        fs::create_dir_all(&in_tree).unwrap();
        transcript(&store, &in_tree, "s1");
        // A worktree registered as a project of its own keeps its sessions.
        let own = base.join("repo-own");
        transcript(&store, &own.join("x"), "s2");
        fs::create_dir_all(own.join("x")).unwrap();
        let db = test_db(&[("p1", &main), ("p2", &own)]).await;

        assert_eq!(reconcile(&db, &project("p1", &main), std::slice::from_ref(&store)).await, Ok(1));
        assert_eq!(runs_of(&db, "s1").await, [("p1".to_string(), Some(s(&in_tree)))]);
        assert!(runs_of(&db, "s2").await.is_empty());
        assert_eq!(reconcile(&db, &project("p2", &own), &[store]).await, Ok(1));
        assert_eq!(runs_of(&db, "s2").await, [("p2".to_string(), Some(s(&own.join("x"))))]);
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_stale_or_symlinked_worktree_does_not_belong_to_the_project() {
        use std::os::unix::fs::symlink;
        let base = temp_root("stale");
        let (main, other, store) = (base.join("repo"), base.join("other"), base.join("store"));
        repo(&main);
        repo(&other);
        // Removed without `git worktree prune`, then a plain folder made in its place.
        git(&main, &["worktree", "add", "-q", "-b", "gone", "../gone"]);
        fs::remove_dir_all(base.join("gone")).unwrap();
        fs::create_dir(base.join("gone")).unwrap();
        // Another repository's worktree linked into this one's metadata.
        git(&other, &["worktree", "add", "-q", "-b", "side", "../other-wt"]);
        symlink(other.join(".git/worktrees/other-wt"), main.join(".git/worktrees/evil")).unwrap();
        // A symlink to the project folder is not one of its trees either.
        symlink(&main, base.join("link")).unwrap();
        let files =
            [transcript(&store, &base.join("gone"), "s1"), transcript(&store, &base.join("other-wt"), "s2"), transcript(&store, &base.join("link"), "s3")];
        let db = test_db(&[("p1", &main)]).await;

        assert_eq!(reconcile(&db, &project("p1", &main), &[store]).await, Ok(0));
        for (file, sid) in files.iter().zip(["s1", "s2", "s3"]) {
            assert_eq!(owner_of_file(&db, file, sid).await, None, "{sid}");
            assert!(runs_of(&db, sid).await.is_empty(), "{sid}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn a_subfolder_session_resumes_in_its_folder_and_finds_its_transcript() {
        let base = temp_root("resume");
        let (proj, cwd, store, account) = (base.join("proj"), base.join("proj/tasks/#32"), base.join("store"), base.join("account"));
        fs::create_dir_all(&cwd).unwrap();
        let file = transcript(&store, &cwd, "s1");
        let db = test_db(&[("p1", &proj)]).await;
        reconcile(&db, &project("p1", &proj), &[store]).await.unwrap();
        let (run_id, worktree, session_cwd, tracked): (String, Option<String>, Option<String>, Option<String>) =
            sqlx::query_as("SELECT id, worktree_path, session_cwd, transcript_path FROM runs WHERE session_id = 's1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(tracked.as_deref(), Some(s(&file).as_str()));

        let dir = run_cwd(&s(&proj), worktree.clone(), session_cwd.clone(), &run_id).await.unwrap();
        assert_eq!(dir, s(&cwd));
        // The CLI looks for the session in the store folder of the cwd it runs
        // in: under an account, the resume puts the transcript right there.
        let dest = crate::commands::runs::mirror_claude_transcript_for_account(&db, &dir, "s1", tracked.as_deref(), account.to_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(dest, account.join("projects").join(encode_project_dir(&s(&cwd))).join("s1.jsonl"));
        assert_eq!(fs::read(&dest).unwrap(), fs::read(&file).unwrap());

        // The folder is gone: the run goes on in the project folder.
        fs::remove_dir_all(proj.join("tasks")).unwrap();
        assert_eq!(run_cwd(&s(&proj), worktree, session_cwd, &run_id).await.unwrap(), s(&proj));
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn a_conductor_worker_session_in_its_worktree_is_not_mirrored_twice() {
        let base = temp_root("worker");
        let (main, store) = (base.join("repo"), base.join("store"));
        repo(&main);
        let wt = base.join("app-data/worktrees/w1");
        fs::create_dir_all(wt.parent().unwrap()).unwrap();
        // Relative: git cannot take the `\\?\` form `canonicalize` gives `base` on Windows.
        git(&main, &["worktree", "add", "-q", "-b", "puppeteer/worker-w1", "../app-data/worktrees/w1"]);
        let file = transcript(&store, &wt, "s1");
        let db = test_db(&[("p1", &main)]).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, role, worktree_path, created_at)
             VALUES ('w1', 'p1', 'session', 'done', 'claude', 's1', 'worker', ?, 'c')",
        )
        .bind(s(&wt))
        .execute(&db)
        .await
        .unwrap();

        assert_eq!(owner_of_file(&db, &file, "s1").await, Some((project("p1", &main), None)));
        reconcile(&db, &project("p1", &main), &[store]).await.unwrap();
        assert_eq!(runs_of(&db, "s1").await, [("p1".to_string(), None)]);
        let _ = fs::remove_dir_all(&base);
    }

    /// A Codex rollout of one exchange run in `cwd`, in the dated store layout.
    fn rollout(store: &Path, cwd: &Path, thread: &str) -> PathBuf {
        let meta = serde_json::json!({"type": "session_meta", "payload": {"cwd": s(cwd), "id": thread}});
        let user = serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": "hello"}});
        let agent = serde_json::json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "hi"}});
        let file = store.join("2026/11/30").join(format!("rollout-2026-11-30T10-00-00-{thread}.jsonl"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("{meta}\n{user}\n{agent}\n")).unwrap();
        file
    }

    #[tokio::test]
    async fn a_codex_thread_in_a_subfolder_or_worktree_mirrors_into_the_project() {
        use crate::commands::codex_sessions::reconcile_codex_in;
        let base = temp_root("codex");
        let (main, store) = (base.join("app"), base.join("store"));
        repo(&main);
        git(&main, &["worktree", "add", "-q", "-b", "side", "../app-123"]);
        let (sub, in_tree, sibling) = (main.join("tasks/#32"), base.join("app-123/sub"), base.join("app-tasks"));
        for dir in [&sub, &in_tree, &sibling] {
            fs::create_dir_all(dir).unwrap();
        }
        rollout(&store, &sub, "t1");
        rollout(&store, &in_tree, "t2");
        rollout(&store, &sibling, "t3");
        rollout(&store, &main, "t4");
        let db = test_db(&[("p1", &main)]).await;

        assert_eq!(owner_of_session(&db, "t1", || Some(s(&sub))).await, Some((project("p1", &main), Some(s(&sub)))));
        assert_eq!(owner_of_session(&db, "t3", || Some(s(&sibling))).await, None);
        assert_eq!(reconcile_codex_in(&db, &project("p1", &main), std::slice::from_ref(&store)).await, Ok(3));
        assert_eq!(runs_of(&db, "t1").await, [("p1".to_string(), Some(s(&sub)))]);
        assert_eq!(runs_of(&db, "t2").await, [("p1".to_string(), Some(s(&in_tree)))]);
        assert!(runs_of(&db, "t3").await.is_empty());
        assert_eq!(runs_of(&db, "t4").await, [("p1".to_string(), None)]);
        // The runs now answer for their threads; nothing is imported twice.
        assert_eq!(owner_of_session(&db, "t1", || None).await, Some((project("p1", &main), None)));
        assert_eq!(reconcile_codex_in(&db, &project("p1", &main), &[store]).await, Ok(0));
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn a_codex_thread_goes_to_the_nested_project_and_a_worker_thread_stays_single() {
        use crate::commands::codex_sessions::reconcile_codex_in;
        let base = temp_root("codex-nested");
        let (outer, inner, store) = (base.join("x"), base.join("x/sub"), base.join("store"));
        let wt = base.join("app-data/worktrees/w1");
        for dir in [&inner, &wt] {
            fs::create_dir_all(dir).unwrap();
        }
        rollout(&store, &inner.join("foo"), "t1");
        // A Conductor worker's thread, run by Puppeteer in its own worktree.
        rollout(&store, &wt, "t2");
        let db = test_db(&[("outer", &outer), ("inner", &inner)]).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, role, worktree_path, created_at)
             VALUES ('w1', 'outer', 'session', 'done', 'codex', 't2', 'worker', ?, 'c')",
        )
        .bind(s(&wt))
        .execute(&db)
        .await
        .unwrap();

        assert_eq!(reconcile_codex_in(&db, &project("outer", &outer), std::slice::from_ref(&store)).await, Ok(0));
        assert_eq!(reconcile_codex_in(&db, &project("inner", &inner), &[store]).await, Ok(1));
        assert_eq!(runs_of(&db, "t1").await, [("inner".to_string(), Some(s(&inner.join("foo"))))]);
        assert_eq!(runs_of(&db, "t2").await, [("outer".to_string(), None)]);
        assert_eq!(owner_of_session(&db, "t2", || Some(s(&wt))).await, Some((project("outer", &outer), None)));
        let _ = fs::remove_dir_all(&base);
    }
}
