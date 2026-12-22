use super::*;
use crate::commands::runs::{fetch_run_log_row, resolve_log_source, LogSource};
use crate::data_root::run_env::{RunCtx, ADDITIONAL_DIRS_ENV};
use crate::data_root::test_support::{legacy_fixture, snapshot, temp_base, ScopedRoot, TempTree};
use crate::data_root::{get, resolve, DEBUG_ROOT, LEGACY_IDS, RELEASE_ROOT};
use crate::secret_paths::SecretPaths;
use std::fs;

const RUN: &str = "0b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";

/// `dir` and `parts`, each after the platform separator, built as a string rather than with
/// `Path::join`.
fn spelled(dir: &Path, parts: &[&str]) -> OsString {
    let mut s = dir.as_os_str().to_owned();
    for part in parts {
        s.push(std::path::MAIN_SEPARATOR_STR);
        s.push(part);
    }
    s
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// What starting or resuming a run does with its log (`commands/runs.rs`), then a handoff's
/// transcript and a tool image of the same run: the files a run writes.
fn write_like_a_run(project: &Path) -> PathBuf {
    let root = get();
    let runs_dir = root.runs_dir(project);
    fs::create_dir_all(&runs_dir).unwrap();
    let log = runs_dir.join(format!("{RUN}.log"));
    fs::write(&log, "{}\n").unwrap();
    let context = root.handoff_context_file(project, RUN);
    fs::create_dir_all(context.parent().unwrap()).unwrap();
    fs::write(&context, "context").unwrap();
    write(&crate::runs::image_assets::images_dir(&log, RUN).join("0123456789abcdef.png"), "png");
    log
}

#[test]
fn legacy_run_paths_are_todays_byte_for_byte() {
    let base = temp_base("runs");
    let project = base.join("proj");
    let root = DataRoot::legacy(base.join(LEGACY_IDS[0]));
    let runs = [".puppeteer", "runs"];
    let at = |rest: &[&str]| spelled(&project, &[&runs[..], rest].concat());
    let log_name = format!("{RUN}.log");
    let context_name = format!("{RUN}.context.md");
    assert_eq!(root.runs_dir(&project).as_os_str(), at(&[]));
    assert_eq!(root.run_log(&project, RUN).as_os_str(), at(&[&log_name]));
    assert_eq!(root.run_dir(&project, RUN).as_os_str(), at(&[RUN]));
    let images = crate::runs::image_assets::images_dir(&root.run_log(&project, RUN), RUN);
    assert_eq!(images.as_os_str(), at(&[RUN, "images"]));
    assert_eq!(root.run_mcp_results_dir(&project, RUN).as_os_str(), at(&[RUN, "mcp-results"]));
    assert_eq!(root.handoff_context_file(&project, RUN).as_os_str(), at(&[&context_name]));
    assert_eq!(root.home_runs_dir(), None);
}

#[test]
fn home_run_paths_are_in_the_roots_runs_folder_whatever_the_project() {
    let base = temp_base("runs");
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = base.join("home").join(name);
        let root = DataRoot::home(r.clone(), base.join(LEGACY_IDS[1]));
        let log_name = format!("{RUN}.log");
        for project in [base.join("a"), base.join("b").join("c")] {
            assert_eq!(root.runs_dir(&project).as_os_str(), spelled(&r, &["runs"]));
            assert_eq!(root.run_log(&project, RUN).as_os_str(), spelled(&r, &["runs", &log_name]));
            assert_eq!(root.run_dir(&project, RUN).as_os_str(), spelled(&r, &["runs", RUN]));
            let images = crate::runs::image_assets::images_dir(&root.run_log(&project, RUN), RUN);
            assert_eq!(images.as_os_str(), spelled(&r, &["runs", RUN, "images"]));
            assert_eq!(root.run_mcp_results_dir(&project, RUN).as_os_str(), spelled(&r, &["runs", RUN, "mcp-results"]));
            assert_eq!(root.handoff_context_file(&project, RUN).as_os_str(), spelled(&r, &["runs", RUN, "context.md"]));
        }
        assert_eq!(root.home_runs_dir(), Some(r.join("runs")));
    }
}

#[test]
fn home_writes_a_run_into_the_root_and_nothing_into_the_project() {
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let tree = TempTree::new("runs");
        let project = tree.path().join("proj");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("a.txt"), "a").unwrap();
        let before = snapshot(&project);
        let r = tree.path().join("home").join(name);
        let _scope = ScopedRoot::new(DataRoot::home(r.clone(), tree.path().join(LEGACY_IDS[0])));
        // Started, then resumed.
        for _ in 0..2 {
            assert_eq!(write_like_a_run(&project), r.join("runs").join(format!("{RUN}.log")));
        }
        assert!(!project.join(".puppeteer").exists(), "{name}");
        assert_eq!(snapshot(&project), before, "{name}");
        let run = r.join("runs").join(RUN);
        assert!(run.join("context.md").is_file() && run.join("images").join("0123456789abcdef.png").is_file(), "{name}");
    }
}

#[test]
fn legacy_writes_a_run_into_the_project_and_nothing_under_home() {
    let tree = TempTree::new("runs");
    let (home, prod, _) = legacy_fixture(tree.path());
    let project = tree.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let root = resolve(Some(&home), &prod, false);
    assert_eq!(root.layout(), Layout::Legacy);
    let before = snapshot(&home);
    let _scope = ScopedRoot::new(root);
    for _ in 0..2 {
        assert_eq!(write_like_a_run(&project), project.join(".puppeteer").join("runs").join(format!("{RUN}.log")));
    }
    let runs = project.join(".puppeteer").join("runs");
    assert!(runs.join(format!("{RUN}.context.md")).is_file());
    assert!(runs.join(RUN).join("images").join("0123456789abcdef.png").is_file());
    assert_eq!(snapshot(&home), before);
    assert!(!home.join(RELEASE_ROOT).exists() && !home.join(DEBUG_ROOT).exists());
}

/// The files that used to join a project's `.puppeteer` and `runs` themselves: their non-test
/// code asks the data root instead.
#[test]
fn no_run_path_is_built_outside_the_data_root() {
    let sources = [
        ("commands/runs.rs", concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs"))),
        ("commands/runs/log_page.rs", include_str!("../commands/runs/log_page.rs")),
        ("commands/runs/log_records.rs", include_str!("../commands/runs/log_records.rs")),
        ("commands/runs/trash_ops.rs", include_str!("../commands/runs/trash_ops.rs")),
        ("commands/sessions.rs", include_str!("../commands/sessions.rs")),
        ("commands/storage.rs", include_str!("../commands/storage.rs")),
        ("conductor/nudge_reports.rs", include_str!("../conductor/nudge_reports.rs")),
        ("conductor/tools.rs", include_str!("../conductor/tools.rs")),
        ("runs/fork.rs", include_str!("../runs/fork.rs")),
        ("runs/fork_core.rs", include_str!("../runs/fork_core.rs")),
        ("runs/rewind.rs", include_str!("../runs/rewind.rs")),
        ("remote/forwarder.rs", include_str!("../remote/forwarder.rs")),
        ("storage_cleanup/trash.rs", include_str!("../storage_cleanup/trash.rs")),
        ("storage_cleanup/breakdown/orphans.rs", include_str!("../storage_cleanup/breakdown/orphans.rs")),
        ("asset_scope.rs", include_str!("../asset_scope.rs")),
    ];
    for (file, src) in sources {
        let src = src.replace("\r\n", "\n");
        let code = src.split("#[cfg(test)]\nmod ").next().unwrap();
        let code: String = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .flat_map(|l| l.chars().filter(|c| !c.is_whitespace()))
            .collect();
        assert!(!code.contains(r#".join(".puppeteer").join("runs")"#), "{file}");
        assert!(!code.contains(r#"".puppeteer/runs"#), "{file}");
        assert!(!code.contains(r#"Some(".puppeteer")"#), "{file}");
        assert!(!code.contains(r#"puppeteer_dirs(&ctx.db,"runs")"#), "{file}");
        assert!(!code.contains(r#"puppeteer_dirs(db.inner(),"runs")"#), "{file}");
    }
}

/// The file a run's log is read from, under `root`.
async fn log_source(db: &crate::db::Db, root: &DataRoot) -> Option<(LogSource, PathBuf)> {
    let _scope = ScopedRoot::new(root.clone());
    resolve_log_source(&fetch_run_log_row(db, RUN).await.unwrap(), RUN)
}

#[tokio::test]
async fn a_log_is_read_only_from_its_own_layouts_place() {
    let tree = TempTree::new("runs");
    fs::create_dir_all(tree.path()).unwrap();
    let db = crate::db::init_db(&tree.path().join("data.db")).await.unwrap();
    let project = tree.path().join("proj");
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(project.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, status) VALUES (?, 'p1', 'session', 'c', 'done')")
        .bind(RUN)
        .execute(&db)
        .await
        .unwrap();
    let legacy = DataRoot::legacy(tree.path().join(LEGACY_IDS[0]));
    let home = DataRoot::home(tree.path().join("home").join(DEBUG_ROOT), legacy.root().to_path_buf());
    let legacy_log = project.join(".puppeteer").join("runs").join(format!("{RUN}.log"));
    let home_log = home.root().join("runs").join(format!("{RUN}.log"));
    let line = r#"{"type":"user","message":{"role":"user","content":"hello there"}}"#.to_string() + "\n";

    write(&legacy_log, &line);
    assert_eq!(log_source(&db, &home).await, None, "Home ignores a log in the project");
    assert_eq!(log_source(&db, &legacy).await, Some((LogSource::Conventional, legacy_log.clone())));
    fs::remove_file(&legacy_log).unwrap();
    write(&home_log, &line);
    assert_eq!(log_source(&db, &legacy).await, None, "Legacy ignores a log in the home root");
    assert_eq!(log_source(&db, &home).await, Some((LogSource::Conventional, home_log.clone())));

    // The session-search index stores that path, in the column it always had.
    let _scope = ScopedRoot::new(home);
    crate::commands::session_search::refresh_run(&db, RUN).await;
    let stored: String = sqlx::query_scalar("SELECT log_path FROM session_search_runs WHERE run_id = ?")
        .bind(RUN)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(stored, home_log.to_string_lossy());
    db.close().await;
}

#[test]
fn the_sidecar_gets_the_runs_results_folder_and_in_home_only_its_run_folder() {
    let base = temp_base("runs");
    let cwd = base.join("proj");
    let cwd_str = cwd.to_string_lossy().into_owned();
    let ctx = RunCtx { cwd: &cwd_str, run_id: RUN, input_path: None };
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[0]));
    // The folder the hook joined on its own: `<project path>/.puppeteer/runs/<id>/mcp-results`.
    let today = spelled(&cwd, &[".puppeteer", "runs", RUN, "mcp-results"]);
    assert_eq!(legacy.runs_sidecar_env(&ctx), [(MCP_RESULTS_ENV, today.clone())]);
    assert!(legacy.sidecar_env(&ctx).contains(&(MCP_RESULTS_ENV, today)));
    assert!(legacy.runs_sdk_dirs(&ctx).is_empty());
    assert!(legacy.sidecar_env(&ctx).iter().all(|(k, _)| *k != ADDITIONAL_DIRS_ENV));
    assert!(legacy.runs_mcp_env(&cwd_str).is_empty());
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = base.join("home").join(name);
        let home = DataRoot::home(r.clone(), legacy.root().to_path_buf());
        let results = spelled(&r, &["runs", RUN, "mcp-results"]);
        assert_eq!(home.runs_sidecar_env(&ctx), [(MCP_RESULTS_ENV, results)]);
        let run_dir = r.join("runs").join(RUN);
        assert_eq!(home.runs_sdk_dirs(&ctx), [run_dir.clone()]);
        let env = home.sidecar_env(&ctx);
        let dirs: Vec<_> = env.iter().filter(|(k, _)| *k == ADDITIONAL_DIRS_ENV).map(|(_, v)| v.clone()).collect();
        let want = serde_json::to_string(&[run_dir.to_string_lossy()]).unwrap();
        assert_eq!(dirs, [OsString::from(want)], "{name}: the run's folder, not runs/ or the root");
        assert_eq!(home.runs_mcp_env(&cwd_str), [(RUNS_DIR_ENV, r.join("runs").to_string_lossy().into_owned())]);
    }
}

#[test]
fn storage_scans_each_projects_runs_in_legacy_and_the_roots_runs_in_home() {
    let base = temp_base("runs");
    let projects = [base.join("a"), base.join("b")].map(|p| p.to_string_lossy().into_owned());
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[0]));
    // What every project's `.puppeteer/runs` was, as listed before.
    let today: Vec<PathBuf> = projects.iter().map(|p| Path::new(p).join(".puppeteer").join("runs")).collect();
    assert_eq!(legacy.runs_dirs_to_scan(&projects), today);
    assert!(legacy.runs_dirs_to_scan(&[]).is_empty());
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = base.join("home").join(name);
        let home = DataRoot::home(r.clone(), legacy.root().to_path_buf());
        assert_eq!(home.runs_dirs_to_scan(&projects), [r.join("runs")]);
        assert_eq!(home.runs_dirs_to_scan(&[]), [r.join("runs")], "{name}: removed projects' runs too");
    }
}

#[test]
fn the_run_logs_row_names_its_layouts_folder() {
    let base = temp_base("runs");
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[0]));
    assert_eq!(
        legacy.run_logs_description(),
        "Log output of runs in every project (.puppeteer/runs/*.log), with the images their tools \
         returned (<id>/images). Removed together with the session when it is deleted in History."
    );
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let home = DataRoot::home(base.join("home").join(name), legacy.root().to_path_buf());
        assert_eq!(
            home.run_logs_description(),
            format!(
                "Log output of runs (~/{name}/runs/*.log), with the images their tools returned \
                 (<id>/images). Removed together with the session when it is deleted in History."
            )
        );
    }
}

#[test]
fn the_remote_replay_reads_the_layouts_log() {
    let base = temp_base("runs");
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[0]));
    let project = base.join("proj");
    let project_str = project.to_string_lossy();
    {
        let _scope = ScopedRoot::new(legacy.clone());
        let log = crate::remote::forwarder::run_log_path(&project_str, RUN);
        assert_eq!(log.as_os_str(), spelled(&project, &[".puppeteer", "runs", &format!("{RUN}.log")]));
    }
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = base.join("home").join(name);
        let _scope = ScopedRoot::new(DataRoot::home(r.clone(), legacy.root().to_path_buf()));
        assert_eq!(crate::remote::forwarder::run_log_path(&project_str, RUN), r.join("runs").join(format!("{RUN}.log")));
    }
}

#[test]
fn secret_paths_deny_home_run_data() {
    let tree = TempTree::new("runs");
    let (home, prod, _) = legacy_fixture(tree.path());
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = home.join(name);
        let root = DataRoot::home(r.clone(), prod.clone()).with_home(Some(home.clone()));
        let log = r.join("runs").join(format!("{RUN}.log"));
        let image = r.join("runs").join(RUN).join("images").join("x.png");
        write(&log, "{}");
        write(&image, "png");
        let policy = SecretPaths::with_data_root(Some(&home), &root);
        assert!(policy.denies(&log), "{name}");
        assert!(policy.denies(&image), "{name}");
    }
}

/// The SDK drops an extra folder that does not exist when the CLI starts, so Home makes the
/// run's folder before handing out the env; Legacy makes nothing.
#[tokio::test]
async fn the_runs_sdk_folder_exists_before_the_cli_starts_in_home_only() {
    let tree = TempTree::new("runs");
    let (home, prod, _) = legacy_fixture(tree.path());
    let db = crate::db::init_db(&tree.path().join("data.db")).await.unwrap();
    let project = tree.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let cwd = project.to_string_lossy().into_owned();

    let legacy = resolve(Some(&home), &prod, false);
    assert_eq!(legacy.layout(), Layout::Legacy);
    let (home_before, project_before) = (snapshot(&home), snapshot(&project));
    {
        let _scope = ScopedRoot::new(legacy);
        crate::data_root::run_env::run_env(&db, RUN, &cwd).await;
    }
    assert_eq!(snapshot(&home), home_before);
    assert_eq!(snapshot(&project), project_before);

    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = home.join(name);
        let _scope = ScopedRoot::new(DataRoot::home(r.clone(), prod.clone()));
        let env = crate::data_root::run_env::run_env(&db, RUN, &cwd).await;
        assert!(r.join("runs").join(RUN).is_dir(), "{name}");
        assert!(env.iter().any(|(k, _)| *k == ADDITIONAL_DIRS_ENV), "{name}");
        assert_eq!(snapshot(&project), project_before, "{name}");
        // A folder that cannot be made does not stop the run: the env still comes back.
        fs::remove_dir_all(r.join("runs")).unwrap();
        fs::write(r.join("runs"), "not a folder").unwrap();
        let env = crate::data_root::run_env::run_env(&db, RUN, &cwd).await;
        assert!(env.iter().any(|(k, _)| *k == MCP_RESULTS_ENV), "{name}");
    }
    db.close().await;
}
