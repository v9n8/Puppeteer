use super::super::run_env::{RunCtx, ADDITIONAL_DIRS_ENV};
use super::super::test_support::{legacy_fixture, snapshot, ScopedRoot, TempTree};
use super::super::{DataRoot, DEBUG_ROOT, LEGACY_IDS, PROJECTS_DIR, RELEASE_ROOT};
use super::*;
use crate::gitlab::TaskLocation;
use crate::procs::dev_servers;
use std::fs;

const REPO: &str = "github-acme-web-abc123";

/// A Legacy root and a Home root (named `root_name`) in `base`, nothing created.
fn roots(base: &Path, root_name: &str) -> (DataRoot, DataRoot) {
    let legacy = base.join(LEGACY_IDS[0]);
    (DataRoot::legacy(legacy.clone()), DataRoot::home(base.join("home").join(root_name), legacy))
}

/// Today's per-project folder, joined part by part as every caller did before the layouts.
fn in_repo(project: &Path) -> PathBuf {
    project.join(".puppeteer")
}

#[test]
fn a_project_is_named_as_claude_names_its_session_folder() {
    assert_eq!(project_slug("/Users/WorkSpace/repos/Personal/Puppeteer"), "-Users-WorkSpace-repos-Personal-Puppeteer");
    assert_eq!(project_slug(r"C:\Users\x\my repo"), "C--Users-x-my-repo");
    assert_eq!(project_slug("/Users/x/caf\u{e9}"), "-Users-x-caf-");
    assert_eq!(project_slug("/a/b.c_d"), crate::commands::sessions::encode_project_dir("/a/b.c_d"));
}

#[test]
fn a_path_with_an_emoji_keeps_the_app_folder_name() {
    // Claude's folder name counts UTF-16 units and cuts past 200; the app's own folder must not
    // follow it, or an existing Home folder would be renamed.
    assert_eq!(project_slug("/a/\u{1f680}b"), "-a--b");
    assert_eq!(project_slug(&format!("/{}", "a".repeat(300))).len(), 301);
}

#[test]
fn a_project_path_as_typed_or_normalized_names_one_folder() {
    let tree = TempTree::new("projects");
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    let project = tree.path().join("proj");
    let plain = project.to_string_lossy().into_owned();
    let sep = std::path::MAIN_SEPARATOR;
    let want = home.root().join(PROJECTS_DIR).join(project_slug(&plain));
    for typed in [format!("{plain}{sep}"), format!("{plain}{sep}.{sep}"), format!("{plain}{sep}{sep}")] {
        assert_eq!(home.project_data_dir(&typed), want, "{typed}");
        assert_eq!(home.projects_mcp_env(&typed), home.projects_mcp_env(&plain), "{typed}");
    }
    // The screen's dev-server log (from the normalized path) and the agent's (from the env)
    // are one file.
    let _scope = ScopedRoot::new(home.clone());
    let typed = format!("{plain}{sep}");
    assert_eq!(dev_servers::log_path(&project, "web"), home.dev_server_log_dir(&typed).join("web.log"));
    // Legacy keeps joining onto the path as given, as before.
    assert_eq!(legacy.tasks_dir(&typed), Path::new(&typed).join(".puppeteer").join("tasks"));
}

#[test]
fn project_folders_follow_the_layout() {
    let tree = TempTree::new("projects");
    let project = tree.path().join("proj");
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let (legacy, home) = roots(tree.path(), name);
        assert_eq!(legacy.project_data_dir(&project), in_repo(&project));
        assert_eq!(legacy.tasks_dir(&project), in_repo(&project).join("tasks"));
        assert_eq!(legacy.exports_dir(&project), in_repo(&project).join("exports"));
        assert_eq!(legacy.dev_server_log_dir(&project), in_repo(&project).join("dev-servers"));
        assert_eq!(legacy.dev_server_log_base(&project), project);

        let data = home.root().join(PROJECTS_DIR).join(project_slug(&project.to_string_lossy()));
        assert_eq!(home.project_data_dir(&project), data);
        assert_eq!(home.tasks_dir(&project), data.join("tasks"));
        assert_eq!(home.exports_dir(&project), data.join("exports"));
        assert_eq!(home.dev_server_log_dir(&project), data.join("dev-servers"));
        assert_eq!(home.dev_server_log_base(&project), data);
        // A Windows project path names its folder by the same rule, on every OS.
        let windows = home.project_data_dir(r"C:\Users\x\my repo");
        assert_eq!(windows, home.root().join(PROJECTS_DIR).join("C--Users-x-my-repo"));
    }
}

#[test]
fn fetched_task_files_follow_the_layout() {
    let tree = TempTree::new("projects");
    let project = tree.path().join("proj");
    let project_path = project.to_string_lossy().into_owned();
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    let files = |root: &DataRoot| {
        let _scope = ScopedRoot::new(root.clone());
        let loc = |provider| TaskLocation { project_path: &project_path, repo_slug: REPO, provider };
        [loc("github").file("analyze_issue", 5), loc("github").file("review_pr", 5), loc("gitlab").file("review_pr", 5)]
    };
    let expected = |tasks: PathBuf| {
        let repo = tasks.join(REPO);
        [repo.join("issue-5").join("issue.md"), repo.join("pr-5").join("pr.md"), repo.join("mr-5").join("mr.md")]
    };
    assert_eq!(files(&legacy), expected(in_repo(&project).join("tasks")));
    let data = home.root().join(PROJECTS_DIR).join(project_slug(&project_path));
    assert_eq!(files(&home), expected(data.join("tasks")));
}

#[test]
fn an_analyze_runs_derived_input_follows_the_layout() {
    let tree = TempTree::new("projects");
    let project_path = tree.path().join("proj").to_string_lossy().into_owned();
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    // The expression the run's input fallback used before the layouts.
    let today = PathBuf::from(&project_path).join(".puppeteer").join("tasks").join(format!("issue-{}", 7)).join("issue.md");
    assert_eq!(legacy.issue_fallback_file(&project_path, 7).to_string_lossy(), today.to_string_lossy());
    let data = home.root().join(PROJECTS_DIR).join(project_slug(&project_path));
    assert_eq!(home.issue_fallback_file(&project_path, 7), data.join("tasks").join("issue-7").join("issue.md"));
}

#[test]
fn an_analyze_run_may_read_only_its_own_task_folder() {
    let tree = TempTree::new("projects");
    let project_path = tree.path().join("proj").to_string_lossy().into_owned();
    let (legacy, home) = roots(tree.path(), DEBUG_ROOT);
    let projects = home.root().join(PROJECTS_DIR);
    let data = projects.join(project_slug(&project_path));
    let ctx = |input: &Path| -> (String, String) { (project_path.clone(), input.to_string_lossy().into_owned()) };

    for folder in [data.join("tasks").join(REPO).join("issue-5"), data.join("tasks").join("issue-5")] {
        let (cwd, input) = ctx(&folder.join("issue.md"));
        let run = RunCtx { cwd: &cwd, run_id: "r1", input_path: Some(&input) };
        assert_eq!(home.projects_sdk_dirs(&run), [folder.clone()]);
        let env = home.sidecar_env(&run);
        let (_, dirs) = env.iter().find(|(k, _)| *k == ADDITIONAL_DIRS_ENV).expect("extra folders in Home");
        let dirs: Vec<String> = serde_json::from_str(&dirs.to_string_lossy()).unwrap();
        assert!(dirs.contains(&folder.to_string_lossy().into_owned()), "{dirs:?}");
        for wider in [&data, &projects, &home.root().to_path_buf(), &data.join("tasks")] {
            assert!(!dirs.contains(&wider.to_string_lossy().into_owned()), "{} in {dirs:?}", wider.display());
        }
        assert!(legacy.projects_sdk_dirs(&run).is_empty());
        assert!(legacy.sidecar_env(&run).iter().all(|(k, _)| *k != ADDITIONAL_DIRS_ENV));
    }

    let elsewhere = tree.path().join("proj").join("notes").join("issue.md");
    let not_a_task_folder = [
        elsewhere,
        data.join("issue.md"),
        data.join("tasks").join("issue.md"),
        data.join("exports").join("x").join("t.md"),
        data.join("tasks").join("..").join("..").join("other").join("x.md"),
    ];
    for input in not_a_task_folder {
        let (cwd, input) = ctx(&input);
        assert!(home.projects_sdk_dirs(&RunCtx { cwd: &cwd, run_id: "r1", input_path: Some(&input) }).is_empty(), "{input}");
    }
    assert!(home.projects_sdk_dirs(&RunCtx { cwd: &project_path, run_id: "r1", input_path: None }).is_empty());
    assert!(home.projects_sidecar_env(&RunCtx { cwd: &project_path, run_id: "r1", input_path: None }).is_empty());
}

#[test]
fn the_mcp_server_learns_the_log_folder_in_home_only() {
    let tree = TempTree::new("projects");
    let project_path = tree.path().join("proj").to_string_lossy().into_owned();
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    assert!(legacy.projects_mcp_env(&project_path).is_empty());
    let want = (DEV_SERVER_LOG_DIR_ENV, home.dev_server_log_dir(&project_path).to_string_lossy().into_owned());
    assert_eq!(home.projects_mcp_env(&project_path), [want.clone()]);
    assert!(home.mcp_env(&project_path).contains(&want));
}

#[test]
fn transcripts_are_exported_into_the_layouts_folder() {
    let tree = TempTree::new("projects");
    let project = tree.path().join("proj");
    let project_path = project.to_string_lossy().into_owned();
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-03T10:11:12Z").unwrap().with_timezone(&chrono::Utc);
    let name = "transcript-0123abcd-20261203-101112.md";
    for (root, dir) in [(&legacy, in_repo(&project).join("exports")), (&home, home.exports_dir(&project))] {
        let _scope = ScopedRoot::new(root.clone());
        assert_eq!(crate::runs::transcript::export_path(&project_path, "0123abcd-ffff-0000", now), dir.join(name));
    }
    assert!(home.exports_dir(&project).starts_with(home.root().join(PROJECTS_DIR)));
}

#[test]
fn dev_server_logs_follow_the_layout_and_the_config_stays_in_the_repo() {
    let tree = TempTree::new("projects");
    let project = tree.path().join("proj");
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    for (root, log) in [
        (&legacy, in_repo(&project).join("dev-servers").join("web.log")),
        (&home, home.dev_server_log_dir(&project).join("web.log")),
    ] {
        let _scope = ScopedRoot::new(root.clone());
        assert_eq!(dev_servers::log_path(&project, "web"), log);
        assert_eq!(dev_servers::config_path(&project), in_repo(&project).join("dev-servers.json"));
        assert_eq!(dev_server_log_base(&project), root.dev_server_log_base(&project));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_linked_log_folder_or_log_in_home_is_never_used() {
    let tree = TempTree::new("projects");
    let project = tree.path().join("proj");
    let outside = tree.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("web.log"), "GITHUB_TOKEN=keep-me\n").unwrap();
    let (_, home) = roots(tree.path(), RELEASE_ROOT);
    let _scope = ScopedRoot::new(home.clone());
    let entry = dev_servers::DevServer {
        name: "web".into(),
        command: "true".into(),
        args: vec![],
        cwd: ".".into(),
        port: None,
        description: None,
    };
    fs::create_dir_all(&project).unwrap();
    let logs = home.dev_server_log_dir(&project);
    let log = dev_servers::log_path(&project, "web");

    // The log folder is a link out of the root.
    fs::create_dir_all(home.project_data_dir(&project)).unwrap();
    std::os::unix::fs::symlink(&outside, &logs).unwrap();
    let base = dev_server_log_base(&project);
    assert!(dev_servers::assert_local_path(&base, &log).unwrap_err().contains("symbolic link"));
    assert!(dev_servers::read_log(&project, &entry).is_err());
    let servers = dev_servers::DevServers::default();
    assert!(servers.start(&project, &entry, vec![], None).await.unwrap_err().contains("symbolic link"));

    // The log itself is a link.
    fs::remove_file(&logs).unwrap();
    fs::create_dir_all(&logs).unwrap();
    std::os::unix::fs::symlink(outside.join("web.log"), &log).unwrap();
    assert!(dev_servers::read_log(&project, &entry).is_err());
    assert!(servers.start(&project, &entry, vec![], None).await.unwrap_err().contains("symbolic link"));
    assert_eq!(fs::read_to_string(outside.join("web.log")).unwrap(), "GITHUB_TOKEN=keep-me\n");
}

/// Fetch an issue, export a transcript and start a dev server in `project` under the current
/// root, writing where the app does.
#[cfg(unix)]
async fn use_the_project(project: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let project_path = project.to_string_lossy().into_owned();
    let issue = TaskLocation { project_path: &project_path, repo_slug: REPO, provider: "github" }.file("analyze_issue", 5);
    fs::create_dir_all(issue.parent().unwrap()).unwrap();
    fs::write(&issue, "# issue").unwrap();
    let now = chrono::Utc::now();
    let export = crate::runs::transcript::export_path(&project_path, "0123abcd-ffff-0000", now);
    fs::create_dir_all(export.parent().unwrap()).unwrap();
    fs::write(&export, "# transcript").unwrap();
    let config = dev_servers::load_config(project).unwrap();
    let env = dev_servers::clean_env(std::env::vars_os());
    dev_servers::DevServers::default().start(project, &config.servers[0], env, None).await.unwrap();
    (issue, export, dev_servers::log_path(project, "web"))
}

#[cfg(unix)]
fn project_with_dev_servers(dir: &Path) -> PathBuf {
    let project = dir.join("proj");
    fs::create_dir_all(project.join(".puppeteer")).unwrap();
    fs::write(project.join(".puppeteer").join("dev-servers.json"), r#"{"servers":[{"name":"web","command":"true"}]}"#)
        .unwrap();
    project
}

#[cfg(unix)]
#[tokio::test]
async fn home_leaves_the_repo_as_it_was_and_legacy_writes_where_it_did() {
    let tree = TempTree::new("projects");
    fs::create_dir_all(tree.path()).unwrap();
    let (user_home, legacy_app_data, _) = legacy_fixture(tree.path());
    let home = DataRoot::home(user_home.join(RELEASE_ROOT), legacy_app_data.clone());

    let project = project_with_dev_servers(&tree.path().join("home-layout"));
    let before = snapshot(&project);
    let (issue, export, log) = {
        let _scope = ScopedRoot::new(home.clone());
        use_the_project(&project).await
    };
    assert_eq!(snapshot(&project), before, "Home wrote into the repo");
    let data = home.project_data_dir(&project);
    for file in [&issue, &export, &log] {
        assert!(file.starts_with(&data) && file.is_file(), "{}", file.display());
    }

    let project = project_with_dev_servers(&tree.path().join("legacy-layout"));
    let home_before = snapshot(&user_home.join(RELEASE_ROOT));
    let (issue, export, log) = {
        let _scope = ScopedRoot::new(DataRoot::legacy(legacy_app_data));
        use_the_project(&project).await
    };
    let repo = in_repo(&project);
    assert_eq!(issue, repo.join("tasks").join(REPO).join("issue-5").join("issue.md"));
    assert!(export.parent() == Some(repo.join("exports").as_path()) && export.is_file());
    assert_eq!(log, repo.join("dev-servers").join("web.log"));
    assert!(issue.is_file() && log.is_file());
    assert_eq!(snapshot(&user_home.join(RELEASE_ROOT)), home_before, "Legacy wrote into the home root");
    assert!(!user_home.join(DEBUG_ROOT).exists());
}

#[test]
fn the_orphan_scan_walks_the_layouts_task_folders() {
    let tree = TempTree::new("projects");
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    let paths: Vec<String> = ["a", "b", "a"].iter().map(|p| tree.path().join(p).to_string_lossy().into_owned()).collect();
    // Legacy: each registered project's, as before (a path listed twice is listed twice).
    let today: Vec<PathBuf> = paths.iter().map(|p| Path::new(p).join(".puppeteer").join("tasks")).collect();
    assert_eq!(legacy.tasks_dirs_to_scan(&paths), today);

    // Home: every project folder under the root, registered or not; no root yet, none.
    assert!(home.tasks_dirs_to_scan(&paths).is_empty());
    let projects = home.root().join(PROJECTS_DIR);
    for dir in ["-gone", "-a"] {
        fs::create_dir_all(projects.join(dir).join("tasks")).unwrap();
    }
    fs::write(projects.join("stray.txt"), "x").unwrap();
    // A project folder with no task folder yet (only exports, say) has nothing to scan.
    fs::create_dir_all(projects.join("-exports-only").join("exports")).unwrap();
    #[cfg(unix)]
    {
        fs::create_dir_all(tree.path().join("elsewhere").join("tasks")).unwrap();
        std::os::unix::fs::symlink(tree.path().join("elsewhere"), projects.join("-linked")).unwrap();
        fs::create_dir_all(projects.join("-linked-tasks")).unwrap();
        std::os::unix::fs::symlink(tree.path().join("elsewhere").join("tasks"), projects.join("-linked-tasks").join("tasks"))
            .unwrap();
    }
    assert_eq!(home.tasks_dirs_to_scan(&paths), [projects.join("-a").join("tasks"), projects.join("-gone").join("tasks")]);
}

#[tokio::test]
async fn a_cleanup_in_home_takes_orphans_of_removed_projects() {
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, write};
    let tree = TempTree::new("projects");
    let app_data = tree.path().join("app-data");
    fs::create_dir_all(&app_data).unwrap();
    let db = crate::storage_cleanup::tests::test_db(&app_data).await;
    let project = tree.path().join("proj");
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(project.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    let home = DataRoot::home(tree.path().join("home").join(RELEASE_ROOT), app_data.clone());
    let kept = home.tasks_dir(&project).join(REPO).join("issue-1").join("issue.md");
    let gone = home.root().join(PROJECTS_DIR).join("-removed").join("tasks").join(REPO).join("issue-2").join("issue.md");
    let in_repo_file = in_repo(&project).join("tasks").join(REPO).join("issue-3").join("issue.md");
    // A task folder linked out of the root: old task files where it points are not the app's.
    let outside = tree.path().join("outside").join("tasks").join(REPO).join("issue-4").join("issue.md");
    for file in [&kept, &gone, &in_repo_file, &outside] {
        write(file);
        backdate(file, days_ago(90));
    }
    #[cfg(unix)]
    {
        let linked = home.root().join(PROJECTS_DIR).join("-linked-tasks");
        fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(tree.path().join("outside").join("tasks"), linked.join("tasks")).unwrap();
    }
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, input_path) VALUES ('r1', 'p1', 'analyze', 'c', ?)")
        .bind(kept.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();

    let _scope = ScopedRoot::new(home);
    let ctx = crate::storage_cleanup::Ctx {
        home: None,
        temp: app_data.join("no-tmp"),
        ..crate::storage_cleanup::Ctx::new(db.clone(), app_data.clone(), 30, crate::runs::new_registry(), None)
    };
    let plan = crate::storage_cleanup::plan(&ctx).await;
    let orphans: Vec<_> = plan.categories.into_iter().filter(|c| c.id == crate::storage_cleanup::CAT_TASK_ORPHANS).collect();
    let picked: Vec<PathBuf> = orphans[0].items.iter().map(crate::storage_cleanup::tests::picked_path).collect();
    assert_eq!(picked, [gone.clone()]);
    let outcome = crate::storage_cleanup::apply(&ctx, crate::storage_cleanup::Plan { categories: orphans }).await;
    assert_eq!((outcome.files, outcome.errors), (1, 0));
    assert!(!gone.exists() && kept.exists() && in_repo_file.exists() && outside.exists());
    db.close().await;
}

#[test]
fn the_fetched_files_row_names_the_layouts_folder() {
    let tree = TempTree::new("projects");
    let (legacy, home) = roots(tree.path(), RELEASE_ROOT);
    let text = |root: &DataRoot| crate::commands::storage::tasks_row_description(&root.storage_locations().tasks_in_text);
    // The text of the builds before the layouts, word for word.
    assert_eq!(
        text(&legacy),
        "Issue and PR markdown fetched into every project (.puppeteer/tasks/**), including full diffs — \
         usually the bulkiest part. Each file backs a run in History and is deleted with it."
    );
    assert!(text(&home).contains(&format!("(~/{RELEASE_ROOT}/{PROJECTS_DIR}/…/tasks/**)")), "{}", text(&home));
}

#[test]
fn secret_paths_deny_project_data_in_home() {
    let tree = TempTree::new("projects");
    let (user_home, legacy_app_data, _) = legacy_fixture(tree.path());
    let project = user_home.join("proj");
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let home = DataRoot::home(user_home.join(name), legacy_app_data.clone()).with_home(Some(user_home.clone()));
        let files = [
            home.exports_dir(&project).join("t.md"),
            home.tasks_dir(&project).join(REPO).join("issue-5").join("issue.md"),
            home.dev_server_log_dir(&project).join("web.log"),
        ];
        let policy = crate::secret_paths::SecretPaths::with_data_root(Some(&user_home), &home);
        for file in files {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "x").unwrap();
            let refused = policy.check(&file.to_string_lossy()).unwrap_err();
            assert!(refused.starts_with("permission denied"), "{}: {refused}", file.display());
        }
    }
}
