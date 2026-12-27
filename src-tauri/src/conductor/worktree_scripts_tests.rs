// Real-process tests need a POSIX shell (and `ps`); Windows runs the pure ones and its own timeout test.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::*;
use crate::conductor::worktree;
use crate::conductor::worktree_script_run::{
    argv_for, log_path, logs_root, read_log, render_argv, runs, script_env, shell_argv, shell_quote, ScriptRunView,
};
use crate::runs::bin_locations::Os;

// ---- Fixtures ----------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// A temp git repo with one commit (`a.txt`); removed on drop.
struct Fx {
    dir: PathBuf,
    repo: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture() -> Fx {
    let dir = std::env::temp_dir().join(format!("puppeteer-wts-{}", uuid::Uuid::new_v4()));
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    Fx { dir, repo }
}

/// A worker id no other test uses (the run list is shared).
fn worker_id() -> String {
    format!("wts-{}", uuid::Uuid::new_v4())
}

/// A worktree under the app's root (`worktree::root()`, a temp folder in
/// tests): the hooks only remove folders directly under it.
fn new_worktree(f: &Fx, id: &str) -> PathBuf {
    worktree::create(&f.repo, &worktree::root(), id).unwrap().unwrap()
}

async fn test_db(project_id: &str, path: &Path) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'p', ?, 'c')")
        .bind(project_id)
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    db
}

async fn add_worker(db: &Db, id: &str, status: &str, worktree: Option<&Path>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, created_at, role, worktree_path) \
         VALUES (?, 'p1', 'session', ?, 'c', 'worker', ?)",
    )
    .bind(id)
    .bind(status)
    .bind(worktree.map(|w| w.to_string_lossy().to_string()))
    .execute(db)
    .await
    .unwrap();
}

fn input(program: &str, args: &[&str]) -> ScriptInput {
    ScriptInput { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), ..Default::default() }
}

fn shell(line: &str) -> ScriptInput {
    ScriptInput { program: line.into(), use_shell: true, ..Default::default() }
}

fn script(program: &str, args: &[&str], use_shell: bool) -> Script {
    Script {
        id: String::new(),
        position: 0,
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        use_shell,
        timeout_s: 10,
        ignore_error: false,
    }
}

fn latest(worker_id: &str, phase: Phase) -> Option<ScriptRunView> {
    runs().into_iter().find(|r| r.worker_id == worker_id && r.phase == phase)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

async fn wait_until(mut done: impl FnMut() -> bool, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

// ---- Storage and validation --------------------------------------------------

#[tokio::test]
async fn scripts_round_trip_in_order_and_go_with_their_project() {
    let db = test_db("p1", Path::new("/p")).await;
    sqlx::query("PRAGMA foreign_keys = ON").execute(&db).await.unwrap();
    let line = ScriptInput { timeout_s: Some(42), ignore_error: true, ..shell("make gen && make db") };
    let saved = save(&db, "p1", Phase::Setup, &[input("pnpm", &["install", "--frozen-lockfile"]), line]).await.unwrap();
    assert_eq!(load(&db, "p1", Phase::Setup).await.unwrap(), saved);
    assert_eq!((saved[0].position, saved[1].position), (0, 1));
    assert_eq!(saved[0].args, ["install", "--frozen-lockfile"]);
    assert!(saved[1].use_shell && saved[1].ignore_error && saved[1].args.is_empty());
    assert_eq!(saved[1].timeout_s, 42);
    assert!(load(&db, "p1", Phase::Cleanup).await.unwrap().is_empty());

    // A save replaces the phase's whole list.
    save(&db, "p1", Phase::Setup, &[input("npm", &["ci"])]).await.unwrap();
    assert_eq!(load(&db, "p1", Phase::Setup).await.unwrap().len(), 1);

    // A project in the Trash takes no new commands; purging it drops them.
    sqlx::query("UPDATE projects SET deleted_at = 'x' WHERE id = 'p1'").execute(&db).await.unwrap();
    assert!(save(&db, "p1", Phase::Setup, &[input("npm", &["ci"])]).await.is_err());
    sqlx::query("DELETE FROM projects WHERE id = 'p1'").execute(&db).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_worktree_scripts").fetch_one(&db).await.unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_new_command_gets_the_phase_defaults() {
    let setup = validate(Phase::Setup, &[input("pnpm", &["install"])]).unwrap();
    assert_eq!((setup[0].timeout_s, setup[0].ignore_error, setup[0].use_shell), (600, false, false));
    let cleanup = validate(Phase::Cleanup, &[input("rm", &["-rf", "dist"])]).unwrap();
    assert_eq!(cleanup[0].timeout_s, 120);
}

#[tokio::test]
async fn shell_characters_need_shell_mode_and_bad_commands_are_refused() {
    for c in ["|", "&", ";", "<", ">", "`", "$", "'", "\"", "\n"] {
        let e = validate(Phase::Setup, &[input(&format!("a{c}b"), &[])]).unwrap_err();
        assert!(e.contains("Run through shell") && e.starts_with("Setup command 1:"), "{c:?}: {e}");
        let e = validate(Phase::Cleanup, &[input("ok", &[]), input("echo", &[&format!("a{c}b")])]).unwrap_err();
        assert!(e.contains("Run through shell") && e.starts_with("Cleanup command 2:"), "{c:?}: {e}");
        if c != "\n" {
            assert!(validate(Phase::Setup, &[shell(&format!("echo a{c}b"))]).is_ok(), "{c:?} in shell mode");
        }
    }
    assert!(validate(Phase::Setup, &[shell("echo a\nrm -rf /")]).is_err(), "one line per command");
    for line in ["pnpm install", "./setup.sh --force", "scripts/x.sh -v"] {
        let e = validate(Phase::Setup, &[input(line, &[])]).unwrap_err();
        assert!(e.contains("whole command line"), "{line}: {e}");
    }
    assert!(validate(Phase::Setup, &[input("-x", &[])]).is_err());
    assert!(validate(Phase::Setup, &[input("  ", &[])]).is_err());
    assert!(validate(Phase::Setup, &[input(r"C:\Program Files\x\y.exe", &["--flag"])]).is_ok());
    assert!(validate(Phase::Setup, &[input("./scripts/setup.sh", &["a b"])]).is_ok(), "spaces in an argument are fine");
    assert!(validate(Phase::Setup, &[ScriptInput { args: vec!["x".into()], ..shell("echo") }]).is_err());
    for (timeout, ok) in [(0, false), (1, true), (900, true), (901, false)] {
        let s = ScriptInput { timeout_s: Some(timeout), ..input("pnpm", &[]) };
        assert_eq!(validate(Phase::Setup, &[s]).is_ok(), ok, "timeout {timeout}");
    }
    assert!(validate(Phase::Setup, &vec![input("true", &[]); MAX_PER_PHASE]).is_ok());
    assert!(validate(Phase::Setup, &vec![input("true", &[]); MAX_PER_PHASE + 1]).is_err());
    assert!(validate(Phase::Setup, &[input("x", &vec!["a"; 33])]).is_err());

    // A refused save writes nothing.
    let db = test_db("p1", Path::new("/p")).await;
    save(&db, "p1", Phase::Setup, &[input("pnpm", &["install"])]).await.unwrap();
    assert!(save(&db, "p1", Phase::Setup, &[input("npm", &["ci"]), input("a|b", &[])]).await.is_err());
    let kept = load(&db, "p1", Phase::Setup).await.unwrap();
    assert_eq!(kept.iter().map(|s| s.program.as_str()).collect::<Vec<_>>(), ["pnpm"]);
}

#[tokio::test]
async fn saving_runs_nothing() {
    let project = format!("p-{}", uuid::Uuid::new_v4());
    let db = test_db(&project, Path::new("/p")).await;
    save(&db, &project, Phase::Setup, &[shell("touch /tmp/never")]).await.unwrap();
    save(&db, &project, Phase::Cleanup, &[input("true", &[])]).await.unwrap();
    assert!(runs().iter().all(|r| r.project_id != project));
}

// ---- Launch: shell, argv, env (pure, every OS) -----------------------------------

#[test]
fn shell_mode_uses_sh_or_powershell_never_cmd() {
    assert_eq!(shell_argv(Os::Mac, false), ("sh", &["-c"][..]));
    assert_eq!(shell_argv(Os::Linux, true), ("sh", &["-c"][..]));
    assert_eq!(shell_argv(Os::Windows, true), ("pwsh", &["-NoProfile", "-Command"][..]));
    assert_eq!(shell_argv(Os::Windows, false), ("powershell", &["-NoProfile", "-Command"][..]));
    assert_eq!((shell_quote(Os::Windows), shell_quote(Os::Mac), shell_quote(Os::Linux)), ("windows", "posix", "posix"));
}

const EXTS: [&str; 3] = [".EXE", ".CMD", ""];
const PNPM_SHIM: &str = "@ECHO off\r\nSETLOCAL\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\pnpm\\bin\\pnpm.cjs\" %*\r\n";

/// An executable file (the mode bit matters off Windows).
fn exe(path: &Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path.to_path_buf()
}

#[test]
fn a_cmd_shim_runs_as_its_node_script_and_never_through_cmd() {
    let root = std::env::temp_dir().join(format!("puppeteer wts launch {}", uuid::Uuid::new_v4()));
    let exts: Vec<String> = EXTS.iter().map(|e| e.to_string()).collect();
    let npm = root.join("npm");
    exe(&npm.join("pnpm.CMD"), PNPM_SHIM);
    // One component per join: a `/` inside one stays as it is on Windows, the shim names `\`.
    let cjs = exe(&npm.join("node_modules").join("pnpm").join("bin").join("pnpm.cjs"), "");
    let node = exe(&root.join("nodejs/node.EXE"), "");
    let pwsh = exe(&root.join("ps7/pwsh.EXE"), "");
    let path = std::env::join_paths([&npm, &root.join("nodejs"), &root.join("ps7")]).unwrap();
    let wt = root.join("wt");

    let (program, args) = argv_for(&script("pnpm", &["install"], false), Os::Windows, Some(path.as_os_str()), &exts, true, &wt).unwrap();
    assert_eq!(program, node);
    assert_eq!(args, [cjs.into_os_string(), OsString::from("install")]);
    let line = "pnpm install && pnpm build";
    let (program, args) = argv_for(&script(line, &[], true), Os::Windows, Some(path.as_os_str()), &exts, true, &wt).unwrap();
    assert_eq!(program, pwsh);
    assert_eq!(args, ["-NoProfile", "-Command", line].map(OsString::from));
    // No PowerShell 7 and no Windows PowerShell on this PATH: an error, not a fallback to cmd.
    let e = argv_for(&script(line, &[], true), Os::Windows, Some(path.as_os_str()), &exts, false, &wt).unwrap_err();
    assert!(e.contains("`powershell`"), "{e}");
    for (program, args) in [
        argv_for(&script("pnpm", &["i"], false), Os::Windows, Some(path.as_os_str()), &exts, true, &wt).unwrap(),
        argv_for(&script(line, &[], true), Os::Windows, Some(path.as_os_str()), &exts, true, &wt).unwrap(),
    ] {
        for token in std::iter::once(program.into_os_string()).chain(args) {
            let token = token.to_string_lossy().to_ascii_lowercase();
            assert!(!token.ends_with("cmd.exe") && token != "cmd" && token != "/c" && token != "/s", "{token}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn programs_resolve_from_the_worktree_or_path() {
    let wt = Path::new("/w/t");
    let empty = std::env::temp_dir().join(format!("puppeteer-wts-empty-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&empty).unwrap();
    let path = std::env::join_paths([&empty]).unwrap();
    let exts = vec![String::new()];
    // A relative path with a separator is the worktree's file.
    let (program, args) = argv_for(&script("./scripts/x.sh", &["a"], false), Os::Linux, Some(path.as_os_str()), &exts, false, wt).unwrap();
    assert_eq!((program, args), (wt.join("./scripts/x.sh"), vec![OsString::from("a")]));
    let (program, _) = argv_for(&script("/usr/bin/env", &[], false), Os::Mac, Some(path.as_os_str()), &exts, false, wt).unwrap();
    assert_eq!(program, PathBuf::from("/usr/bin/env"));
    // A bare name not on PATH names itself.
    let e = argv_for(&script("pnpm", &[], false), Os::Linux, Some(path.as_os_str()), &exts, false, wt).unwrap_err();
    assert!(e.contains("`pnpm`"), "{e}");
    // A PATH without `sh` still has the POSIX shell.
    let (program, args) = argv_for(&script("echo hi", &[], true), Os::Linux, Some(path.as_os_str()), &exts, false, wt).unwrap();
    assert_eq!((program, args), (PathBuf::from("/bin/sh"), ["-c", "echo hi"].map(OsString::from).to_vec()));
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn the_environment_has_no_secret_and_says_where_the_worktree_is() {
    let parent: Vec<(OsString, OsString)> = [
        ("ANTHROPIC_API_KEY", "sk-1"),
        ("OPENAI_API_KEY", "sk-2"),
        ("GH_TOKEN", "ghp"),
        ("AWS_SECRET_ACCESS_KEY", "aws"),
        ("NODE_OPTIONS", "--require /x.js"),
        ("PUPPETEER_CONDUCTOR_TOKEN", "tok"),
        ("HOME", "/h"),
        ("PATH", "/bin"),
    ]
    .iter()
    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
    .collect();
    let env = script_env(parent.clone(), Some("/login/bin".into()), Path::new("/p"), Path::new("/wt"));
    let mut names: Vec<String> = env.iter().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["HOME", "PATH", "PUPPETEER_PROJECT_ROOT", "PUPPETEER_WORKTREE_ROOT"]);
    let get = |env: &[(OsString, OsString)], k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(get(&env, "PATH"), Some("/login/bin".into()));
    assert_eq!(get(&env, "PUPPETEER_WORKTREE_ROOT"), Some("/wt".into()));
    assert_eq!(get(&env, "PUPPETEER_PROJECT_ROOT"), Some("/p".into()));
    let env = script_env(parent, None, Path::new("/p"), Path::new("/wt"));
    assert_eq!(get(&env, "PATH"), Some("/bin".into()));
}

#[test]
fn logs_live_beside_the_worktrees_and_show_the_argv() {
    assert!(!log_path("w1", Phase::Setup, "r1").starts_with(worktree::root()));
    assert_eq!(log_path("w1", Phase::Cleanup, "r1"), logs_root().join("w1").join("cleanup-r1.log"));
    let line = render_argv(Path::new("/bin/sh"), &[OsString::from("-c"), OsString::from("echo \"hi\" x"), OsString::new()]);
    assert_eq!(line, r#"/bin/sh -c "echo \"hi\" x" """#);
}

#[test]
fn old_logs_are_pruned_by_their_own_time() {
    let logs = std::env::temp_dir().join(format!("puppeteer-wts-logs-{}", uuid::Uuid::new_v4()));
    let (busy, idle) = (logs.join("busy"), logs.join("idle"));
    let age = |path: &Path, days: u64| {
        let when = std::time::SystemTime::now() - Duration::from_secs(days * 24 * 3600);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(when).unwrap();
    };
    for (dir, file) in [(&busy, "setup-old.log"), (&busy, "setup-new.log"), (&idle, "cleanup-old.log")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(file), "x").unwrap();
    }
    age(&busy.join("setup-old.log"), 40);
    age(&idle.join("cleanup-old.log"), 40);
    // The folder's own time says nothing about its files.
    if let Ok(dir) = std::fs::File::open(&busy) {
        let _ = dir.set_modified(std::time::SystemTime::now() - Duration::from_secs(40 * 24 * 3600));
    }
    prune_logs(&logs);
    assert!(!busy.join("setup-old.log").exists());
    assert!(busy.join("setup-new.log").is_file(), "a recent log is kept");
    assert!(!idle.exists(), "a folder left empty goes");
    let _ = std::fs::remove_dir_all(&logs);
}

// ---- Source guards -----------------------------------------------------------

/// The body of `fn <name>` in `src`, up to the next top-level item.
fn body_of(src: &str, name: &str) -> String {
    // A CRLF checkout (Windows) has no "\n}\n", so the body would run to the end of the file.
    let src = src.replace("\r\n", "\n");
    let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("fn {name} is gone"));
    let rest = &src[start..];
    rest[..rest.find("\n}\n").map_or(rest.len(), |end| end + 2)].to_string()
}

#[test]
fn every_worktree_start_and_removal_goes_through_the_script_hooks() {
    let spawn = body_of(include_str!("tools.rs"), "session_spawn");
    let setup = spawn.find("worktree_scripts::run_setup(").expect("session_spawn runs setup");
    let start = spawn.find("start_run_inner(").expect("session_spawn starts the worker");
    assert!(setup < start, "setup runs before the worker starts");
    assert!(spawn.contains("Some(setup_deadline)"), "setup gets the spawn's deadline");
    assert!(spawn[setup..start].contains("release_failed_worker("), "a failed setup releases the worktree");

    let release = body_of(include_str!("worker_cleanup.rs"), "release_failed_worker");
    assert!(release.contains("worktree_scripts::remove_with_cleanup("), "a failed start's worktree is cleaned up");
    let storage = body_of(include_str!("../storage_cleanup/worktrees.rs"), "remove");
    assert!(storage.contains("remove_with_cleanup(") && storage.contains("Recheck::Idle"), "storage cleanup runs cleanup");
    let worktree_src = include_str!("worktree.rs");
    assert!(body_of(worktree_src, "sweep").contains("worktree_scripts::remove_orphans("), "the sweep runs cleanup");
    let run_dir = body_of(worktree_src, "run_dir");
    let wait = run_dir.find("wait_until_removed(").expect("run_dir waits for a removal");
    let rebuild = run_dir.find("after_rebuild(").expect("a rebuilt worktree is set up again");
    assert!(wait < rebuild);
    for src in [include_str!("worker_cleanup.rs"), include_str!("../storage_cleanup/worktrees.rs")] {
        assert!(!src.contains("worktree::remove("), "a plain removal skips the cleanup commands");
    }
}

#[test]
fn script_sources_never_go_through_cmd() {
    for src in [
        include_str!("worktree_scripts.rs"),
        include_str!("worktree_script_run.rs"),
        include_str!("worktree_scripts_commands.rs"),
    ] {
        assert!(!src.contains(&["cmd", ".exe"].concat()), "the cmd shell in the script launch path");
        for flag in ["\"/C\"", "\"/c\"", "\"/S\""] {
            assert!(!src.contains(flag), "a cmd switch in the script launch path");
        }
    }
}

#[test]
fn script_commands_are_not_offered_to_the_remote_controller() {
    for src in [include_str!("../remote/command.rs"), include_str!("../remote/handler.rs")] {
        assert!(!src.contains("worktree_script"), "worktree scripts must stay desktop-only");
    }
}

// ---- Project of a worktree ---------------------------------------------------

#[tokio::test]
async fn the_project_of_a_worktree_comes_from_its_run_then_git() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let path = f.repo.to_string_lossy().to_string();
    let want = Some(("p1".to_string(), path.clone()));
    let root = worktree::root();

    let elsewhere = root.join("elsewhere");
    add_worker(&db, "by-path", "cancelled", Some(elsewhere.as_path())).await;
    assert_eq!(project_of_worktree(&db, &elsewhere).await, want);
    add_worker(&db, "by-name", "cancelled", None).await;
    assert_eq!(project_of_worktree(&db, &root.join("by-name")).await, want);

    // No run row (purged): the one project inside the worktree's repository.
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    assert_eq!(project_of_worktree(&db, &wt).await, want);
    // Two projects in that repository: unknown, cleanup is skipped.
    std::fs::create_dir_all(f.repo.join("sub")).unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'sub', ?, 'c')")
        .bind(f.repo.join("sub").to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(project_of_worktree(&db, &wt).await, None);
    worktree::remove(&root, &wt);
    assert_eq!(project_of_worktree(&db, &root.join("nothing-here")).await, None);
}

// ---- Running (real processes) ---------------------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn setup_runs_in_order_in_the_worktree_and_files_in_the_repo_trigger_nothing() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "fetched", Some(wt.as_path())).await;
    // Files a repo could use to ask for commands: never read.
    std::fs::create_dir_all(wt.join(".puppeteer")).unwrap();
    std::fs::write(wt.join(".puppeteer/worktree.json"), r#"{"setup":["touch PWNED"],"cleanup":["touch PWNED"]}"#).unwrap();
    std::fs::write(wt.join("package.json"), r#"{"scripts":{"postinstall":"touch PWNED","prepare":"touch PWNED"}}"#).unwrap();
    run_setup(&db, &id, &wt, None).await.unwrap();
    assert!(latest(&id, Phase::Setup).is_none(), "no saved command, nothing ran");
    assert!(!wt.join("PWNED").exists());

    save(&db, "p1", Phase::Setup, &[shell("echo 1 >> order.txt"), shell("echo 2 >> order.txt; pwd > cwd.txt")]).await.unwrap();
    run_setup(&db, &id, &wt, None).await.unwrap();
    assert_eq!(read(&wt.join("order.txt")), "1\n2\n");
    assert_eq!(canonical(Path::new(read(&wt.join("cwd.txt")).trim())), canonical(&wt));
    assert!(!wt.join("PWNED").exists());
    let run = latest(&id, Phase::Setup).unwrap();
    assert_eq!((run.state, run.project_id.as_str()), (RunState::Done, "p1"));
    assert!(run.finished_at.is_some());
    worktree::remove(&worktree::root(), &wt);
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_setup_stops_unless_ignored_and_logs_the_exit_code() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "fetched", Some(wt.as_path())).await;

    save(&db, "p1", Phase::Setup, &[shell("exit 3"), shell("touch second.txt")]).await.unwrap();
    let e = run_setup(&db, &id, &wt, None).await.unwrap_err();
    assert!(e.contains("`exit 3` exited with code 3"), "{e}");
    assert!(!wt.join("second.txt").exists(), "the rest of setup is skipped");
    let run = latest(&id, Phase::Setup).unwrap();
    assert_eq!(run.state, RunState::Failed);
    assert!(run.summary.as_deref().is_some_and(|s| s.contains("code 3")));
    let log = read_log(&run.id).unwrap().text;
    assert!(log.contains("$ ") && log.contains("exit 3"), "{log}");
    let wt_value = format!("={}", wt.to_string_lossy());
    for env in ["PATH=", "PUPPETEER_WORKTREE_ROOT=", "PUPPETEER_PROJECT_ROOT=", wt_value.as_str()] {
        assert!(!log.contains(env), "the log never shows the environment ({env}): {log}");
    }
    let failed = run.id;

    let ignored = ScriptInput { ignore_error: true, ..shell("exit 3") };
    save(&db, "p1", Phase::Setup, &[ignored, shell("touch second.txt")]).await.unwrap();
    run_setup(&db, &id, &wt, None).await.unwrap();
    assert!(wt.join("second.txt").exists());
    let run = latest(&id, Phase::Setup).unwrap();
    assert_eq!(run.state, RunState::Done);
    assert!(read_log(&run.id).unwrap().text.contains("(error ignored)"));
    // Each run keeps its own log: the failed one still shows its failure.
    let old = read_log(&failed).unwrap().text;
    assert!(old.contains("exit 3"), "{old}");
    assert!(!old.contains("(error ignored)"), "{old}");
    worktree::remove(&worktree::root(), &wt);
}

#[cfg(unix)]
#[tokio::test]
async fn a_timed_out_setup_is_killed_with_its_children() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "fetched", Some(wt.as_path())).await;
    let slow = ScriptInput { timeout_s: Some(1), ..shell("sleep 30 & echo $! > child.pid; wait") };
    save(&db, "p1", Phase::Setup, &[slow]).await.unwrap();

    let started = Instant::now();
    let e = run_setup(&db, &id, &wt, None).await.unwrap_err();
    assert!(e.contains("timed out after 1 s"), "{e}");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert_eq!(latest(&id, Phase::Setup).unwrap().state, RunState::TimedOut);
    let pid = read(&wt.join("child.pid")).trim().to_string();
    assert!(!pid.is_empty());
    let alive = |pid: &str| Command::new("ps").args(["-p", pid]).output().is_ok_and(|o| o.status.success());
    assert!(wait_until(|| !alive(&pid), Duration::from_secs(5)).await, "the script's child {pid} survived");
    worktree::remove(&worktree::root(), &wt);
}

#[cfg(windows)]
#[tokio::test]
async fn a_timed_out_setup_is_killed_on_windows() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "fetched", Some(wt.as_path())).await;
    let slow = ScriptInput { timeout_s: Some(1), ..shell("Start-Sleep -Seconds 30") };
    save(&db, "p1", Phase::Setup, &[slow]).await.unwrap();
    let started = Instant::now();
    let e = run_setup(&db, &id, &wt, None).await.unwrap_err();
    assert!(e.contains("timed out after 1 s"), "{e}");
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    worktree::remove(&worktree::root(), &wt);
}

#[cfg(unix)]
#[tokio::test]
async fn a_rebuilt_worktree_is_set_up_again_and_removed_when_that_fails() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    attach_db(&db);
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "cancelled", Some(wt.as_path())).await;
    let (project, stored) = (f.repo.to_string_lossy().to_string(), Some(wt.to_string_lossy().to_string()));
    save(&db, "p1", Phase::Setup, &[shell("echo again >> setup.txt")]).await.unwrap();

    worktree::remove(&worktree::root(), &wt);
    worktree::run_dir(&project, stored.clone(), &id).await.unwrap();
    assert_eq!(read(&wt.join("setup.txt")), "again\n");
    // Still there: no second setup.
    worktree::run_dir(&project, stored.clone(), &id).await.unwrap();
    assert_eq!(read(&wt.join("setup.txt")), "again\n");

    save(&db, "p1", Phase::Setup, &[shell("exit 7")]).await.unwrap();
    worktree::remove(&worktree::root(), &wt);
    let e = worktree::run_dir(&project, stored, &id).await.unwrap_err();
    assert!(e.contains("code 7"), "{e}");
    assert!(!wt.exists(), "a half-set-up worktree is not kept");
}

#[cfg(unix)]
#[tokio::test]
async fn cleanup_runs_before_the_removal_and_never_blocks_it() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let root = worktree::root();
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "done", Some(wt.as_path())).await;
    let seen = f.dir.join("seen.txt");
    let seen_arg = seen.to_string_lossy().to_string();
    save(&db, "p1", Phase::Cleanup, &[input("cp", &["a.txt", seen_arg.as_str()])]).await.unwrap();
    remove_with_cleanup(&db, &root, &wt, Recheck::Idle).await;
    assert_eq!(read(&seen), "a", "cleanup ran in the worktree before it went");
    assert!(!wt.exists());

    // A failure and a timeout: the next command still runs, the worktree still goes.
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "done", Some(wt.as_path())).await;
    std::fs::remove_file(&seen).unwrap();
    let slow = ScriptInput { timeout_s: Some(1), ..input("sleep", &["5"]) };
    save(&db, "p1", Phase::Cleanup, &[input("false", &[]), slow, input("cp", &["a.txt", seen_arg.as_str()])]).await.unwrap();
    remove_with_cleanup(&db, &root, &wt, Recheck::Idle).await;
    assert!(seen.is_file(), "the third command ran");
    assert!(!wt.exists());
    let run = latest(&id, Phase::Cleanup).unwrap();
    assert_eq!(run.state, RunState::Failed);
    assert!(read_log(&run.id).unwrap().text.contains("timed out after 1 s"));

    // Outside the root: nothing runs, nothing is removed.
    let outside = f.dir.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    assert!(!remove_with_cleanup(&db, &root, &outside, Recheck::Owner).await);
    assert!(outside.is_dir());
}

#[cfg(unix)]
#[tokio::test]
async fn orphans_with_cleanup_go_in_the_background_unless_reclaimed() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let root = worktree::root();

    // No cleanup command anywhere: removed inline, as before.
    let plain = new_worktree(&f, &worker_id());
    assert_eq!(remove_orphans(&db, &root, vec![plain.clone()]).await, 1);
    assert!(!plain.exists());

    let seen = f.dir.join("seen.txt");
    let seen_arg = seen.to_string_lossy().to_string();
    save(&db, "p1", Phase::Cleanup, &[input("cp", &["a.txt", seen_arg.as_str()])]).await.unwrap();
    let (reclaimed_id, orphan_id) = (worker_id(), worker_id());
    let reclaimed = new_worktree(&f, &reclaimed_id);
    let orphan = new_worktree(&f, &orphan_id);
    add_worker(&db, &reclaimed_id, "running", Some(reclaimed.as_path())).await;
    add_worker(&db, &orphan_id, "cancelled", Some(orphan.as_path())).await;
    // The reclaimed one first: once the orphan is gone, it has been decided.
    assert_eq!(remove_orphans(&db, &root, vec![reclaimed.clone(), orphan.clone()]).await, 2);
    assert!(wait_until(|| !orphan.exists(), Duration::from_secs(10)).await, "the orphan was not removed");
    assert!(seen.is_file(), "its cleanup ran first");
    assert!(reclaimed.is_dir(), "a worktree a live worker owns again is kept");
    worktree::remove(&root, &reclaimed);
}

#[cfg(unix)]
#[tokio::test]
async fn a_worker_resumed_during_cleanup_keeps_its_worktree() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let root = worktree::root();
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "done", Some(wt.as_path())).await;
    save(&db, "p1", Phase::Cleanup, &[input("sleep", &["2"])]).await.unwrap();

    let removal = tokio::spawn({
        let (db, root, wt) = (db.clone(), root.clone(), wt.clone());
        async move { remove_with_cleanup(&db, &root, &wt, Recheck::Idle).await }
    });
    assert!(wait_until(|| is_removing(&wt), Duration::from_secs(5)).await);
    // Resumed while the cleanup runs.
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = ?").bind(&id).execute(&db).await.unwrap();
    assert!(!removal.await.unwrap(), "the removal was called off");
    assert!(wt.is_dir(), "the resumed worker keeps its folder");
    assert!(!is_removing(&wt));

    // An orphan reclaimed during its cleanup (interrupted, waiting for a resume): kept too.
    sqlx::query("UPDATE runs SET status = 'cancelled' WHERE id = ?").bind(&id).execute(&db).await.unwrap();
    let removal = tokio::spawn({
        let (db, root, wt) = (db.clone(), root.clone(), wt.clone());
        async move { remove_with_cleanup(&db, &root, &wt, Recheck::Orphan).await }
    });
    assert!(wait_until(|| is_removing(&wt), Duration::from_secs(5)).await);
    sqlx::query("UPDATE runs SET interrupted_pending = 1 WHERE id = ?").bind(&id).execute(&db).await.unwrap();
    assert!(!removal.await.unwrap());
    assert!(wt.is_dir());

    // A start meanwhile waits for the removal, then gets a fresh worktree.
    sqlx::query("UPDATE runs SET interrupted_pending = 0 WHERE id = ?").bind(&id).execute(&db).await.unwrap();
    std::fs::write(wt.join("stale.txt"), "x").unwrap();
    let removal = tokio::spawn({
        let (db, root, wt) = (db.clone(), root.clone(), wt.clone());
        async move { remove_with_cleanup(&db, &root, &wt, Recheck::Orphan).await }
    });
    assert!(wait_until(|| is_removing(&wt), Duration::from_secs(5)).await);
    let (project, stored) = (f.repo.to_string_lossy().to_string(), Some(wt.to_string_lossy().to_string()));
    worktree::run_dir(&project, stored, &id).await.unwrap();
    assert!(removal.await.unwrap(), "the orphan's removal went ahead");
    assert!(wt.is_dir() && !wt.join("stale.txt").exists(), "the start ran after the removal, in a new worktree");
    worktree::remove(&root, &wt);
}

#[cfg(unix)]
#[tokio::test]
async fn setup_stops_at_the_spawn_deadline_even_for_an_ignored_error() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "fetched", Some(wt.as_path())).await;
    let slow = ScriptInput { ignore_error: true, timeout_s: Some(60), ..input("sleep", &["30"]) };
    save(&db, "p1", Phase::Setup, &[slow, input("touch", &["after.txt"])]).await.unwrap();

    let started = Instant::now();
    let e = run_setup(&db, &id, &wt, Some(Instant::now() + Duration::from_secs(1))).await.unwrap_err();
    assert!(e.contains("ran out of the time a Conductor spawn may take"), "{e}");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert!(!wt.join("after.txt").exists(), "nothing runs past the deadline");
    let run = latest(&id, Phase::Setup).unwrap();
    assert_eq!(run.state, RunState::TimedOut);
    assert!(run.finished_at.is_some(), "the run view does not stay on running");

    // Already past the deadline (the spawn waited behind others): nothing starts.
    save(&db, "p1", Phase::Setup, &[input("touch", &["first.txt"])]).await.unwrap();
    assert!(run_setup(&db, &id, &wt, Some(Instant::now())).await.is_err());
    assert!(!wt.join("first.txt").exists());
    assert!(read_log(&latest(&id, Phase::Setup).unwrap().id).unwrap().text.contains("stopped:"));
    worktree::remove(&worktree::root(), &wt);
}

#[cfg(unix)]
#[tokio::test]
async fn nothing_runs_while_the_worktree_feature_is_off() {
    let f = fixture();
    let db = test_db("p1", &f.repo).await;
    let root = worktree::root();
    let id = worker_id();
    let wt = new_worktree(&f, &id);
    add_worker(&db, &id, "cancelled", Some(wt.as_path())).await;
    save(&db, "p1", Phase::Setup, &[input("touch", &["setup.txt"])]).await.unwrap();
    let seen = f.dir.join("seen.txt");
    let seen_arg = seen.to_string_lossy().to_string();
    save(&db, "p1", Phase::Cleanup, &[input("touch", &[seen_arg.as_str()])]).await.unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('feature.orchestration.conductor_worktree', 'false')")
        .execute(&db)
        .await
        .unwrap();

    run_setup(&db, &id, &wt, None).await.unwrap();
    assert!(!wt.join("setup.txt").exists());
    assert_eq!(remove_orphans(&db, &root, vec![wt.clone()]).await, 1);
    assert!(!wt.exists(), "removed inline, as before");
    assert!(!seen.exists(), "no cleanup command ran");
}
