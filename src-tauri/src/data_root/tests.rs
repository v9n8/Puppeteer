use super::run_env::{add_mcp_env, run_env, RunCtx, ADDITIONAL_DIRS_ENV};
use super::test_support::{legacy_fixture, snapshot, temp_base, ScopedRoot, TempTree};
use super::*;
use crate::remote::guard::SecretPaths;
use std::ffi::OsString;
use std::fs;

/// Every folder or file the app keeps directly in its data root, as joined at startup and by the
/// commands that read the root.
const SUBPATHS: &[&str] = &[
    "agents",
    "azure-accounts",
    "azure-projects",
    "aws-projects",
    "background-processes.json",
    "claude-accounts",
    "codex-accounts",
    "commands",
    "data.db",
    "legacy-backups",
    "logs",
    "mcp-packages",
    "mcp-probe",
    "pastes",
    "rules",
    "server-keys",
    "skills",
    "slack-threads",
    "snapshots",
    "ssh-runs",
    "worktrees",
];

/// `dir` + the platform separator + `sub`, built as a string rather than with `Path::join`.
fn spelled(dir: &Path, sub: &str) -> OsString {
    let mut s = dir.as_os_str().to_owned();
    s.push(std::path::MAIN_SEPARATOR_STR);
    s.push(sub);
    s
}

#[test]
fn a_second_set_keeps_the_first_root() {
    let base = temp_base("data-root");
    let first = DataRoot::legacy(base.join("first"));
    let cell = OnceLock::new();
    set_in(&cell, first.clone());
    assert_eq!(get_in(&cell), Some(first.clone()));
    set_in(&cell, DataRoot::legacy(base.join("second")));
    assert_eq!(get_in(&cell), Some(first.clone()));
    assert_eq!(root_dir_in(&cell).unwrap(), base.join("first"));
}

#[test]
fn the_legacy_root_is_the_app_data_dir_byte_for_byte() {
    let app_data = temp_base("data-root").join("io.github.v9n8.puppeteer");
    let root = DataRoot::legacy(app_data.clone());
    assert_eq!(root.root().as_os_str(), app_data.as_os_str());
    assert_eq!(root.legacy_app_data().as_os_str(), app_data.as_os_str());

    let _scope = ScopedRoot::new(root);
    let dir = root_dir().unwrap();
    assert_eq!(dir.as_os_str(), app_data.as_os_str());
    for sub in SUBPATHS {
        assert_eq!(dir.join(sub).into_os_string(), spelled(&app_data, sub), "{sub}");
    }
    // The cloud sandboxes nest one level further.
    let aws = spelled(&app_data, "aws-projects");
    assert_eq!(crate::aws_sandbox::empty_aws_dir(&dir).into_os_string(), spelled(Path::new(&aws), "_empty"));
    assert_eq!(crate::aws_sandbox::project_aws_dir(&dir, "p1").into_os_string(), spelled(Path::new(&aws), "p1"));
    let azure = spelled(&app_data, "azure-projects");
    assert_eq!(crate::azure_sandbox::empty_azure_dir(&dir).into_os_string(), spelled(Path::new(&azure), "_empty"));
    let account = spelled(&app_data, "azure-accounts");
    assert_eq!(crate::azure_sandbox::account_dir(&dir, "a1").unwrap().into_os_string(), spelled(Path::new(&account), "a1"));
    // The helpers that read the root themselves.
    let claude = spelled(&app_data, "claude-accounts");
    assert_eq!(crate::commands::claude_accounts::account_config_dir("a1").unwrap().into_os_string(), spelled(Path::new(&claude), "a1"));
    let keys = spelled(&app_data, "server-keys");
    assert_eq!(crate::commands::vps_servers::server_key_dir_path("s1").unwrap().into_os_string(), spelled(Path::new(&keys), "s1"));
    assert_eq!(crate::import::commands::context().unwrap().library_root.as_os_str(), app_data.as_os_str());
    assert_eq!(crate::remote::fs_bridge::remote_fs_log_dir().unwrap(), spelled(&app_data, "logs").to_string_lossy());
}

#[test]
fn the_root_dir_is_the_scoped_root_and_an_error_when_unset() {
    let base = temp_base("data-root");
    let fresh = OnceLock::new();
    assert_eq!(get_in(&fresh), None);
    assert!(root_dir_in(&fresh).is_err());
    assert_eq!(Unset.to_string(), "data root not initialised");
    {
        let _outer = ScopedRoot::new(DataRoot::legacy(base.join("outer")));
        assert_eq!(root_dir().unwrap(), base.join("outer"));
        assert_eq!(root_dir_in(&fresh).unwrap(), base.join("outer"));
        {
            let _inner = ScopedRoot::new(DataRoot::legacy(base.join("inner")));
            assert_eq!(get().root(), base.join("inner"));
        }
        assert_eq!(root_dir().unwrap(), base.join("outer"));
    }
    assert!(root_dir_in(&fresh).is_err());
}

#[test]
fn only_the_data_root_module_asks_tauri_for_the_app_data_dir() {
    let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let own = [src.join("data_root.rs"), src.join("data_root")];
    let mut offenders = Vec::new();
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry.unwrap();
        let path = entry.path();
        if own.iter().any(|o| path.starts_with(o)) || path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        if fs::read_to_string(path).unwrap().contains("app_data_dir()") {
            offenders.push(path.display().to_string());
        }
    }
    assert!(offenders.is_empty(), "read the root through `data_root` instead: {offenders:?}");
}

#[test]
fn init_reads_home_through_crate_home() {
    // One HOME source app-wide (Windows: `USERPROFILE` when `HOME` is unset).
    let src = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/data_root.rs")).unwrap();
    assert!(src.contains("crate::home::home_dir()"));
    assert!(!src.contains("path().home_dir()"), "read HOME through `crate::home::home_dir()`");
}

#[test]
fn the_remote_policy_is_built_from_the_same_app_data_dir() {
    let tree = TempTree::new("data-root");
    let base = tree.path();
    let home = base.join("home");
    let support = home.join("Library").join("Application Support");
    let app_data = support.join("io.github.v9n8.puppeteer");
    let probes = [
        home.join(".ssh").join("k"),
        app_data.join("data.db"),
        app_data.join("logs").join("puppeteer.log"),
        app_data.join("slack-threads").join("f"),
        app_data.join("pastes").join("f"),
        support.join("io.github.v9n8.puppeteer.dev").join("x"),
    ];
    for p in &probes {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }

    let _scope = ScopedRoot::new(DataRoot::legacy(app_data.clone()));
    let through_root = SecretPaths::new(Some(&home), root_dir().ok().as_deref());
    let direct = SecretPaths::new(Some(&home), Some(&app_data));
    assert_eq!(format!("{through_root:?}"), format!("{direct:?}"));
    for p in &probes {
        assert_eq!(through_root.denies(p), direct.denies(p), "{}", p.display());
    }
    assert!(through_root.denies(&probes[0]));
    assert!(!through_root.denies(&probes[2]));

    let logs = crate::remote::fs_bridge::remote_fs_log_dir().unwrap();
    assert_eq!(logs, app_data.join("logs").to_string_lossy());
}

/// `home/Library/Application Support/<this build's id>`, created, with a `data.db` when `db`.
fn legacy_dir(home: &Path, debug: bool, db: bool) -> PathBuf {
    let dir = home.join("Library").join("Application Support").join(LEGACY_IDS[usize::from(debug)]);
    fs::create_dir_all(&dir).unwrap();
    if db {
        fs::write(dir.join("data.db"), b"db").unwrap();
    }
    dir
}

fn put_marker(home: &Path, root_name: &str) {
    fs::create_dir_all(home.join(root_name)).unwrap();
    fs::write(home.join(root_name).join(MARKER), b"").unwrap();
}

#[test]
fn the_layout_follows_the_marker_and_the_legacy_database() {
    for debug in [false, true] {
        let name = if debug { DEBUG_ROOT } else { RELEASE_ROOT };
        for (marker, db, want) in [
            (false, true, Layout::Legacy),
            (false, false, Layout::Home),
            (true, true, Layout::Home),
            (true, false, Layout::Home),
        ] {
            let tree = TempTree::new("data-root");
            let home = tree.path().join("home");
            let legacy = legacy_dir(&home, debug, db);
            if marker {
                put_marker(&home, name);
            }
            let got = resolve(Some(&home), &legacy, debug);
            let case = format!("debug={debug} marker={marker} db={db}");
            assert_eq!(got.layout(), want, "{case}");
            assert_eq!(got.legacy_app_data(), legacy, "{case}");
            match want {
                Layout::Legacy => {
                    assert_eq!(got.root().as_os_str(), legacy.as_os_str(), "{case}");
                    assert_eq!(got, DataRoot::legacy(legacy.clone()).with_home(Some(home.clone())), "{case}");
                }
                Layout::Home => assert_eq!(got.root(), home.join(name), "{case}"),
            }
        }
    }
}

#[test]
fn each_build_has_its_own_root_and_marker() {
    assert_eq!((home_root_name(false), home_root_name(true)), (".puppeteer", ".puppeteer-dev"));
    let tree = TempTree::new("data-root");
    let (home, prod, dev) = legacy_fixture(tree.path());
    put_marker(&home, DEBUG_ROOT);
    assert_eq!(resolve(Some(&home), &prod, false), DataRoot::legacy(prod.clone()).with_home(Some(home.clone())));
    assert_eq!(resolve(Some(&home), &dev, true), DataRoot::home(home.join(DEBUG_ROOT), dev.clone()).with_home(Some(home.clone())));
    fs::remove_dir_all(home.join(DEBUG_ROOT)).unwrap();
    put_marker(&home, RELEASE_ROOT);
    assert_eq!(resolve(Some(&home), &prod, false), DataRoot::home(home.join(RELEASE_ROOT), prod.clone()).with_home(Some(home.clone())));
    assert_eq!(resolve(Some(&home), &dev, true), DataRoot::legacy(dev).with_home(Some(home.clone())));
}

#[test]
fn a_marker_made_after_startup_changes_nothing_until_the_next_start() {
    let tree = TempTree::new("data-root");
    let (home, prod, _) = legacy_fixture(tree.path());
    let cell = OnceLock::new();
    set_in(&cell, resolve(Some(&home), &prod, false));
    put_marker(&home, RELEASE_ROOT);
    set_in(&cell, resolve(Some(&home), &prod, false));
    assert_eq!(get_in(&cell), Some(DataRoot::legacy(prod.clone()).with_home(Some(home.clone()))));
    assert_eq!(root_dir_in(&cell).unwrap(), prod);
}

#[test]
fn legacy_creates_nothing_under_home() {
    let tree = TempTree::new("data-root");
    let (home, prod, dev) = legacy_fixture(tree.path());
    let before = snapshot(&home);
    for (legacy, debug) in [(&prod, false), (&dev, true)] {
        let root = resolve(Some(&home), legacy, debug);
        assert_eq!(root.layout(), Layout::Legacy);
        prepare(&root).unwrap();
        // What startup and a run read from the root: plain values, nothing on disk.
        let ctx = RunCtx { cwd: "/p", run_id: "r1", input_path: None };
        let _ = (root.asset_dirs(), root.legacy_app_data_dirs(), root.storage_locations());
        let _ = (root.sidecar_env(&ctx), root.mcp_env("/p"));
    }
    assert_eq!(snapshot(&home), before);
    assert!(!home.join(RELEASE_ROOT).exists() && !home.join(DEBUG_ROOT).exists());
}

#[test]
fn legacy_never_opens_a_home_root_without_its_marker() {
    let tree = TempTree::new("data-root");
    let (home, _, dev) = legacy_fixture(tree.path());
    let root = home.join(DEBUG_ROOT);
    for rel in ["data.db", "logs/puppeteer.log", "runs/r1.log"] {
        let file = root.join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"copied").unwrap();
    }
    let before = snapshot(&root);
    // Locked so that a listing or a read would fail: only the marker lookup gets through.
    #[cfg(unix)]
    let locked = Locked::new(&root);
    let got = resolve(Some(&home), &dev, true);
    let prepared = prepare(&got);
    #[cfg(unix)]
    drop(locked);
    prepared.unwrap();
    assert_eq!(got, DataRoot::legacy(dev).with_home(Some(home.clone())));
    assert_eq!(snapshot(&root), before);
}

/// A tree with files 0o000 and folders 0o100 (enter only) until dropped, also when a test
/// fails, so the temp tree can still be removed.
#[cfg(unix)]
struct Locked(Vec<(PathBuf, bool)>);

#[cfg(unix)]
impl Locked {
    fn new(root: &Path) -> Self {
        let entries: Vec<(PathBuf, bool)> =
            walkdir::WalkDir::new(root).into_iter().map(|e| e.unwrap()).map(|e| (e.path().to_path_buf(), e.file_type().is_dir())).collect();
        let locked = Locked(entries);
        for (path, dir) in locked.0.iter().rev() {
            Self::set(path, if *dir { 0o100 } else { 0o000 });
        }
        locked
    }

    fn set(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        // Parents first: a folder must be readable again before its children can be reached.
        for (path, dir) in &self.0 {
            Self::set(path, if *dir { 0o755 } else { 0o644 });
        }
    }
}

#[cfg(unix)]
#[test]
fn home_creates_its_root_private_and_leaves_an_existing_one() {
    use std::os::unix::fs::PermissionsExt;
    let tree = TempTree::new("data-root");
    let home = tree.path().join("home");
    let legacy = home.join("Library").join("Application Support").join(LEGACY_IDS[0]);
    let root = resolve(Some(&home), &legacy, false);
    assert_eq!(root, DataRoot::home(home.join(RELEASE_ROOT), legacy.clone()).with_home(Some(home.clone())));
    assert!(!root.root().exists());
    prepare(&root).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(root.root()), 0o700);
    fs::set_permissions(root.root(), fs::Permissions::from_mode(0o750)).unwrap();
    prepare(&root).unwrap();
    assert_eq!(mode(root.root()), 0o750);
    assert!(!legacy.exists(), "the legacy app data is not created");
}

#[test]
fn no_home_keeps_legacy() {
    let tree = TempTree::new("data-root");
    let legacy = tree.path().join(LEGACY_IDS[1]);
    for debug in [false, true] {
        let root = resolve(None, &legacy, debug);
        assert_eq!(root, DataRoot::legacy(legacy.clone()));
        prepare(&root).unwrap();
    }
    assert!(!tree.path().exists(), "nothing created");
}

#[test]
fn asset_dirs_are_the_media_folders_and_never_the_database() {
    let base = temp_base("data-root");
    let legacy = base.join(LEGACY_IDS[0]);
    let dirs = DataRoot::legacy(legacy.clone()).asset_dirs().map(PathBuf::into_os_string);
    assert_eq!(dirs, ["slack-threads", "slack-cache", "worktrees"].map(|d| spelled(&legacy, d)));
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let r = base.join("home").join(name);
        let dirs = DataRoot::home(r.clone(), legacy.clone()).asset_dirs();
        let served = |p: PathBuf| dirs.iter().any(|d| p.starts_with(d));
        assert!(served(r.join("worktrees").join("x").join("a.png")), "{name}");
        assert!(served(r.join("slack-threads").join("a.png")), "{name}");
        assert!(!served(r.join("data.db")), "{name}");
        assert!(!served(r.join("claude-accounts").join("a1").join(".credentials.json")), "{name}");
    }
}

#[test]
fn the_logs_folder_is_the_active_roots() {
    let base = temp_base("data-root");
    let legacy = base.join(LEGACY_IDS[0]);
    let homes = [RELEASE_ROOT, DEBUG_ROOT].map(|n| DataRoot::home(base.join("home").join(n), legacy.clone()));
    for root in [DataRoot::legacy(legacy.clone())].into_iter().chain(homes) {
        let _scope = ScopedRoot::new(root.clone());
        assert_eq!(crate::remote::fs_bridge::remote_fs_log_dir().unwrap(), spelled(root.root(), "logs").to_string_lossy());
    }
}

const LIBRARY_ITEMS: [&str; 4] = ["skills/s/SKILL.md", "rules/r.md", "agents/a.md", "commands/c.md"];

#[test]
fn both_home_roots_hold_a_puppeteer_library() {
    let base = temp_base("data-root");
    let home = base.join("home");
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        for lib in LIBRARY_ITEMS {
            assert!(in_home_root_library_under(&home, &home.join(name).join(lib)), "{name}/{lib}");
        }
        assert!(!in_home_root_library_under(&home, &home.join(name).join("runs").join("r1.log")), "{name}");
        assert!(!in_home_root_library_under(&home, &home.join(name)), "{name}");
    }
    assert!(!in_home_root_library_under(&home, &home.join("proj").join(".puppeteer").join("scratch").join("x")));
    assert!(!in_home_root_library_under(&home, &home.join(".claude").join("skills").join("s").join("SKILL.md")));
    if cfg!(target_os = "macos") {
        let firmlink = Path::new(crate::remote::guard::DATA_VOLUME).join(home.strip_prefix("/").unwrap());
        assert!(in_home_root_library_under(&home, &firmlink.join(RELEASE_ROOT).join("skills/s/SKILL.md")));
    }
}

/// A `.puppeteer` folder outside HOME's two roots (a repo's, another user's, a backup's) is not
/// Puppeteer's library, whatever lies in it.
#[test]
fn a_puppeteer_folder_elsewhere_is_no_library() {
    let base = temp_base("data-root");
    let home = base.join("home");
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        for elsewhere in [base.join("repo"), home.join("work").join("team-kit"), base.join("Volumes").join("b").join("home")] {
            for lib in LIBRARY_ITEMS {
                assert!(!in_home_root_library_under(&home, &elsewhere.join(name).join(lib)), "{}", elsewhere.display());
            }
        }
    }
    // Through the current root: only the HOME it was resolved in counts; none before startup.
    let item = home.join(RELEASE_ROOT).join(LIBRARY_ITEMS[0]);
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[1]));
    assert!(!in_home_root_library(&item), "no root yet");
    {
        let _scope = ScopedRoot::new(legacy.clone().with_home(Some(home.clone())));
        assert!(in_home_root_library(&item), "Legacy too");
        assert!(!in_home_root_library(&base.join("repo").join(RELEASE_ROOT).join(LIBRARY_ITEMS[0])));
    }
    let _scope = ScopedRoot::new(legacy);
    assert!(!in_home_root_library(&item), "no HOME");
}

#[test]
fn storage_hints_keep_todays_text_in_legacy_and_name_the_home_root() {
    let base = temp_base("data-root");
    let legacy = base.join(LEGACY_IDS[0]);
    let today = StorageLocations {
        runs: "<project>/.puppeteer/runs".into(),
        tasks: "<project>/.puppeteer/tasks".into(),
        tasks_in_text: ".puppeteer/tasks".into(),
    };
    assert_eq!(DataRoot::legacy(legacy.clone()).storage_locations(), today);
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        let got = DataRoot::home(base.join("home").join(name), legacy.clone()).storage_locations();
        let tasks = format!("~/{name}/projects/…/tasks");
        assert_eq!(got, StorageLocations { runs: format!("~/{name}/runs"), tasks: tasks.clone(), tasks_in_text: tasks });
    }
    let json = serde_json::to_value(&today).unwrap();
    assert_eq!(json["tasks_in_text"], ".puppeteer/tasks", "snake_case, as the frontend reads it");
}

/// What the combinators must give for any root, whatever the hooks return.
fn assert_composed(root: &DataRoot, ctx: &RunCtx) {
    let mut env = root.runs_sidecar_env(ctx);
    env.extend(root.projects_sidecar_env(ctx));
    let dirs: Vec<String> =
        root.runs_sdk_dirs(ctx).into_iter().chain(root.projects_sdk_dirs(ctx)).map(|d| d.to_string_lossy().into_owned()).collect();
    if !dirs.is_empty() {
        env.push((ADDITIONAL_DIRS_ENV, serde_json::to_string(&dirs).unwrap().into()));
    }
    assert_eq!(root.sidecar_env(ctx), env);
    let mut mcp = root.runs_mcp_env(ctx.cwd);
    mcp.extend(root.projects_mcp_env(ctx.cwd));
    assert_eq!(root.mcp_env(ctx.cwd), mcp);
}

#[test]
fn the_run_env_is_the_run_hooks_then_the_project_hooks() {
    let base = temp_base("data-root");
    let legacy = DataRoot::legacy(base.join(LEGACY_IDS[1]));
    let project = base.join("proj").to_string_lossy().into_owned();
    let input = base.join("home").join(DEBUG_ROOT).join("projects").join("p").join("tasks").join("issue.md");
    let input = input.to_string_lossy().into_owned();
    let ctx = RunCtx { cwd: &project, run_id: "r1", input_path: Some(&input) };
    assert_composed(&legacy, &ctx);
    for name in [RELEASE_ROOT, DEBUG_ROOT] {
        assert_composed(&DataRoot::home(base.join("home").join(name), legacy.root().to_path_buf()), &ctx);
    }
    // Legacy: the SDK options and the MCP server's env stay as before.
    assert!(legacy.sidecar_env(&ctx).iter().all(|(k, _)| *k != ADDITIONAL_DIRS_ENV));
    assert!(legacy.mcp_env(&project).is_empty());
}

#[test]
fn the_mcp_env_lands_in_the_servers_env() {
    let base = temp_base("data-root");
    let legacy = base.join(LEGACY_IDS[0]);
    for root in [DataRoot::legacy(legacy.clone()), DataRoot::home(base.join("home").join(RELEASE_ROOT), legacy.clone())] {
        let _scope = ScopedRoot::new(root.clone());
        let mut cfg = serde_json::json!({ "type": "stdio", "env": { "PUPPETEER_RUN_ID": "r1" } });
        add_mcp_env(&mut cfg, "/p");
        let mut want = serde_json::json!({ "PUPPETEER_RUN_ID": "r1" });
        for (k, v) in root.mcp_env("/p") {
            want[k] = v.into();
        }
        assert_eq!(cfg["env"], want);
    }
}

#[tokio::test]
async fn a_run_env_reads_the_runs_input_file_in_home_only() {
    let tree = TempTree::new("data-root");
    fs::create_dir_all(tree.path()).unwrap();
    let db = crate::db::init_db(&tree.path().join("data.db")).await.unwrap();
    let input = tree.path().join("home").join(RELEASE_ROOT).join("projects").join("p").join("tasks").join("issue.md");
    let input = input.to_string_lossy().into_owned();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, input_path) VALUES ('r1', 'p1', 'analyze', 'c', ?)")
        .bind(&input)
        .execute(&db)
        .await
        .unwrap();
    let legacy = tree.path().join(LEGACY_IDS[0]);
    let home = DataRoot::home(tree.path().join("home").join(RELEASE_ROOT), legacy.clone());
    for (root, input_path) in [(DataRoot::legacy(legacy), None), (home, Some(input.as_str()))] {
        let _scope = ScopedRoot::new(root.clone());
        let want = root.sidecar_env(&RunCtx { cwd: "/p", run_id: "r1", input_path });
        assert_eq!(run_env(&db, "r1", "/p").await, want);
        // A run with no row: no input file.
        let none = root.sidecar_env(&RunCtx { cwd: "/p", run_id: "r2", input_path: None });
        assert_eq!(run_env(&db, "r2", "/p").await, none);
    }
    db.close().await;
}
