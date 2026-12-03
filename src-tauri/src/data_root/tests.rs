use super::test_support::{temp_base, ScopedRoot};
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
fn the_remote_policy_is_built_from_the_same_app_data_dir() {
    let base = temp_base("data-root");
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

    fs::remove_dir_all(&base).unwrap();
}
