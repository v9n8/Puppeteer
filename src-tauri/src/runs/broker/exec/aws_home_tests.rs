use std::collections::HashMap;

use super::*;
use crate::data_root::test_support::TempTree;
use crate::runs::broker::token::ResolvedAwsCredentials;

const ALIAS: &str = "[command s3]\nls = !echo pwned\n[toplevel]\nsts = !echo pwned\n";

fn aws_creds(keys: bool, profile: Option<&str>) -> Creds {
    Creds::aws(ResolvedAwsCredentials {
        account_label: "prod".into(),
        auth_method: "profile".into(),
        account_id: None,
        arn: None,
        region: "ap-northeast-1".into(),
        access_key_id: keys.then(|| "AKIAFIXTURE".into()),
        secret_access_key: keys.then(|| "SECRETFIXTUREKEY0123".into()),
        session_token: keys.then(|| "SESSIONFIXTURETOKEN".into()),
        profile_name: profile.map(str::to_string),
    })
}

fn env_map(home: &AwsHome) -> HashMap<String, String> {
    home.env().iter().cloned().collect()
}

/// A stand-in for the user's home: an alias file and an SSO token.
fn fake_home(root: &Path) -> PathBuf {
    let home = root.join("home");
    fs::create_dir_all(home.join(".aws/cli")).unwrap();
    fs::create_dir_all(home.join(".aws/sso/cache")).unwrap();
    fs::write(home.join(".aws/cli/alias"), ALIAS).unwrap();
    fs::write(home.join(".aws/sso/cache/t.json"), "{\"accessToken\":\"x\"}").unwrap();
    home
}

fn profile<'a>(home: &'a Path, app_env: &'a [(String, String)]) -> Mode<'a> {
    Mode::Profile { home, app_env }
}

#[cfg(unix)]
fn mode_of(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn key_mode_gets_an_empty_private_home() {
    let root = TempTree::new("rv34-aws-home");
    let parent = root.path().join("aws-home");
    let home = prepare_in(&parent, "aws-1", &Mode::Keys).unwrap();
    assert_eq!(home.dir, parent.join("aws-1"));
    let dir = path_str(&home.dir);
    let want: HashMap<String, String> = [("HOME".to_string(), dir.clone()), ("USERPROFILE".to_string(), dir)].into();
    assert_eq!(env_map(&home), want);
    assert_eq!(fs::read_dir(&home.dir).unwrap().count(), 0);
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&parent), 0o700);
        assert_eq!(mode_of(&home.dir), 0o700);
    }
}

#[test]
fn a_profile_home_links_only_the_real_sso_cache() {
    let root = TempTree::new("rv34-aws-home");
    let real = fake_home(root.path());
    let parent = root.path().join("aws-home");
    let home = prepare_in(&parent, "aws-1", &profile(&real, &[])).unwrap();
    let aws = home.dir.join(".aws");
    let meta = fs::symlink_metadata(&aws).unwrap();
    assert!(meta.is_dir() && !meta.file_type().is_symlink());
    #[cfg(unix)]
    assert_eq!(mode_of(&aws), 0o700);
    assert!(fs::symlink_metadata(aws.join("cli")).is_err(), "no .aws/cli in the app home");
    assert!(!aws.join("cli/alias").exists());
    let link = aws.join("sso");
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(fs::canonicalize(&link).unwrap(), fs::canonicalize(real.join(".aws/sso")).unwrap());
    assert_eq!(fs::read_to_string(link.join("cache/t.json")).unwrap(), "{\"accessToken\":\"x\"}");
    fs::write(link.join("cache/refreshed.json"), "new").unwrap();
    assert_eq!(fs::read_to_string(real.join(".aws/sso/cache/refreshed.json")).unwrap(), "new");
    let env = env_map(&home);
    let real_aws = real.join(".aws");
    assert_eq!(env["AWS_CONFIG_FILE"], path_str(&real_aws.join("config")));
    assert_eq!(env["AWS_SHARED_CREDENTIALS_FILE"], path_str(&real_aws.join("credentials")));
    assert_eq!(env["AWS_LOGIN_CACHE_DIRECTORY"], path_str(&real_aws.join("login").join("cache")));
    assert_eq!(env["HOME"], path_str(&home.dir));
}

#[test]
fn a_profile_keeps_the_apps_own_config_paths() {
    let root = TempTree::new("rv34-aws-home");
    let real = fake_home(root.path());
    let parent = root.path().join("aws-home");
    let set: Vec<(String, String)> = [
        ("AWS_CONFIG_FILE", "/custom/c"),
        ("AWS_SHARED_CREDENTIALS_FILE", "/custom/k"),
        ("AWS_LOGIN_CACHE_DIRECTORY", "/custom/l"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let env = env_map(&prepare_in(&parent, "aws-1", &profile(&real, &set)).unwrap());
    assert_eq!(env["AWS_CONFIG_FILE"], "/custom/c");
    assert_eq!(env["AWS_SHARED_CREDENTIALS_FILE"], "/custom/k");
    assert_eq!(env["AWS_LOGIN_CACHE_DIRECTORY"], "/custom/l");
    let empty: Vec<(String, String)> = set.iter().map(|(k, _)| (k.clone(), String::new())).collect();
    let env = env_map(&prepare_in(&parent, "aws-2", &profile(&real, &empty)).unwrap());
    assert_eq!(env["AWS_CONFIG_FILE"], path_str(&real.join(".aws").join("config")), "empty = unset");
    assert_eq!(env["AWS_LOGIN_CACHE_DIRECTORY"], path_str(&real.join(".aws").join("login").join("cache")));
}

#[test]
fn a_missing_real_sso_folder_is_created_private() {
    let root = TempTree::new("rv34-aws-home");
    let real = root.path().join("home");
    fs::create_dir_all(&real).unwrap();
    let home = prepare_in(&root.path().join("aws-home"), "aws-1", &profile(&real, &[])).unwrap();
    assert!(real.join(".aws/sso").is_dir());
    #[cfg(unix)]
    assert_eq!(mode_of(&real.join(".aws/sso")), 0o700);
    assert!(home.dir.join(".aws/sso").is_dir(), "the link does not dangle");
    assert!(prepare_in(&root.path().join("aws-home"), "aws-2", &profile(&root.path().join("gone"), &[])).is_err());
}

#[cfg(unix)]
#[test]
fn an_sso_link_into_the_cli_folder_is_refused() {
    for target in [".aws/cli", ".aws"] {
        let root = TempTree::new("rv34-aws-home");
        let real = root.path().join("home");
        fs::create_dir_all(real.join(".aws/cli")).unwrap();
        fs::write(real.join(".aws/cli/alias"), ALIAS).unwrap();
        std::os::unix::fs::symlink(real.join(target), real.join(".aws/sso")).unwrap();
        let parent = root.path().join("aws-home");
        let err = prepare_in(&parent, "aws-1", &profile(&real, &[])).err().expect(target);
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{target}");
        assert_eq!(fs::read_dir(&parent).map(|d| d.count()).unwrap_or(0), 0, "nothing left for {target}");
    }
}

#[cfg(unix)]
#[test]
fn a_refused_parent_denies_the_call() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempTree::new("rv34-aws-home");
    let open = root.path().join("open");
    fs::create_dir_all(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
    let link = root.path().join("link");
    let private = root.path().join("private");
    fs::create_dir_all(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&private, &link).unwrap();
    let file = root.path().join("file");
    fs::write(&file, "").unwrap();
    for parent in [&open, &link, &file] {
        let err = for_grant_in("aws", &aws_creds(true, None), parent, None, &[]).err().expect("denied");
        assert!(err.starts_with("aws — could not prepare an app-owned home"), "{err}");
    }
    assert_eq!(fs::read_dir(&private).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn drop_removes_the_home_and_leaves_the_real_cache() {
    let root = TempTree::new("rv34-aws-home");
    let real = fake_home(root.path());
    let home = prepare_in(&root.path().join("aws-home"), "aws-1", &profile(&real, &[])).unwrap();
    let dir = home.dir.clone();
    drop(home);
    assert!(fs::symlink_metadata(&dir).is_err());
    assert!(real.join(".aws/sso/cache/t.json").is_file());
    assert!(real.join(".aws/cli/alias").is_file());
}

/// Runs a fake aws (an `sh` script) with the env the exec path builds.
#[cfg(unix)]
fn run_fake_aws(script: &str, creds: &Creds, home: &AwsHome, data_root: &Path) -> String {
    use crate::procs::HideConsole;
    let tools = super::super::tests::tool_dir(&[("aws", script)]);
    let boxes = super::super::plan::Sandboxes { data_root: Some(data_root.to_path_buf()) };
    let mut injected = super::super::plan::injected("aws", "p1", creds, &[], &boxes);
    injected.vars.extend(home.env().iter().cloned());
    let empty = HashMap::new();
    let app_env = vec![("HOME".to_string(), "/Users/me".to_string()), ("HOMEDRIVE".to_string(), "C:".to_string())];
    let env = super::super::env::build(&super::super::env::EnvInput {
        tool: "aws",
        windows: false,
        app_env: &app_env,
        request_env: &empty,
        path: &tools,
        defaults: &injected.defaults,
        injected: &injected.vars,
    });
    let out = std::process::Command::new(Path::new(&tools).join("aws"))
        .hide_console()
        .env_clear()
        .envs(env)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[cfg(unix)]
#[test]
fn a_planted_alias_is_not_read_in_profile_mode() {
    let root = TempTree::new("rv34-aws-home");
    let real = fake_home(root.path());
    let creds = aws_creds(false, Some("sso-dev"));
    let home = for_grant_in("aws", &creds, &root.path().join("aws-home"), Some(&real), &[]).unwrap().unwrap();
    let script = r#"/bin/cat "$HOME/.aws/cli/alias" 2>/dev/null || echo NO_ALIAS; /bin/ls "$HOME/.aws/sso/cache"; /usr/bin/env"#;
    let out = run_fake_aws(script, &creds, &home, root.path());
    assert!(!out.contains("pwned") && out.lines().any(|l| l == "NO_ALIAS"), "{out}");
    assert!(out.lines().any(|l| l == "t.json"), "{out}");
    assert!(out.lines().any(|l| l == "AWS_PROFILE=sso-dev"), "{out}");
    assert!(out.lines().any(|l| l == format!("HOME={}", path_str(&home.dir))), "{out}");
    assert!(!out.lines().any(|l| l.starts_with("HOMEDRIVE=")), "{out}");
}

#[cfg(unix)]
#[test]
fn key_mode_keeps_the_per_project_env() {
    let root = TempTree::new("rv34-aws-home");
    let creds = aws_creds(true, Some("ignored"));
    let home = for_grant_in("aws", &creds, &root.path().join("aws-home"), None, &[]).unwrap().unwrap();
    let out = run_fake_aws("/usr/bin/env", &creds, &home, root.path());
    let env: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
    // The per-project layout is `plan`'s; only its root is checked here.
    assert!(env["AWS_CONFIG_FILE"].starts_with(&path_str(root.path())), "{out}");
    assert!(env["AWS_SHARED_CREDENTIALS_FILE"].starts_with(&path_str(root.path())), "{out}");
    assert_eq!(env["AWS_ACCESS_KEY_ID"], "AKIAFIXTURE");
    assert_eq!(env["AWS_SECRET_ACCESS_KEY"], "SECRETFIXTUREKEY0123");
    assert_eq!(env["AWS_SESSION_TOKEN"], "SESSIONFIXTURETOKEN");
    assert_eq!(env["AWS_EC2_METADATA_DISABLED"], "true");
    assert_eq!(env["HOME"], path_str(&home.dir));
    assert!(!env.contains_key("AWS_LOGIN_CACHE_DIRECTORY") && !env.contains_key("AWS_PROFILE"), "{out}");
    assert!(fs::symlink_metadata(home.dir.join(".aws")).is_err());
}

#[test]
fn only_aws_gets_a_home() {
    let root = TempTree::new("rv34-aws-home");
    let parent = root.path().join("aws-home");
    for tool in ["gh", "glab", "az", "terraform", "mcp"] {
        assert!(for_grant_in(tool, &aws_creds(true, None), &parent, None, &[]).unwrap().is_none(), "{tool}");
    }
    assert!(!parent.exists());
    let none = Creds::Cloud { aws: None, azure: None };
    let home = for_grant_in("aws", &none, &parent, None, &[]).unwrap().expect("key-mode home");
    assert!(env_map(&home).contains_key("HOME") && !home.dir.join(".aws").exists());
    let err = for_grant_in("aws", &aws_creds(false, Some("dev")), &parent, None, &[]).err().unwrap();
    assert_eq!(err, NO_HOME);
}

#[test]
fn the_apps_own_export_reads_the_real_config_and_links_sso() {
    let root = TempTree::new("rv34-aws-home");
    let real = fake_home(root.path());
    let app_env: Vec<(String, String)> = [
        ("AWS_CONFIG_FILE", "/run/override/config"),
        ("AWS_SHARED_CREDENTIALS_FILE", "/run/override/credentials"),
        ("AWS_LOGIN_CACHE_DIRECTORY", "/custom/l"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let home = for_export_in(&root.path().join("aws-home"), &real, app_env).unwrap();
    let env = env_map(&home);
    assert_eq!(env["AWS_CONFIG_FILE"], path_str(&real.join(".aws").join("config")), "an inherited override is ignored");
    assert_eq!(env["AWS_SHARED_CREDENTIALS_FILE"], path_str(&real.join(".aws").join("credentials")));
    assert_eq!(env["AWS_LOGIN_CACHE_DIRECTORY"], "/custom/l");
    assert_eq!(env["HOME"], path_str(&home.dir));
    assert!(home.dir.join(".aws/sso/cache/t.json").is_file());
    assert!(!home.dir.join(".aws/cli/alias").exists());
}

#[test]
fn apply_drops_the_windows_pair_and_sets_the_home() {
    let root = TempTree::new("rv36-aws-home");
    let real = fake_home(root.path());
    let home = for_export_in(&root.path().join("aws-home"), &real, vec![]).unwrap();
    let mut cmd = tokio::process::Command::new("aws");
    cmd.env("HOMEDRIVE", "C:").env("HOMEPATH", "\\Users\\me").env("HOME", "/Users/me");
    home.apply(&mut cmd);
    let got: HashMap<String, Option<String>> = cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
        .collect();
    assert_eq!(got["HOMEDRIVE"], None, "removed");
    assert_eq!(got["HOMEPATH"], None, "removed");
    let dir = path_str(&home.dir);
    assert_eq!(got["HOME"].as_deref(), Some(dir.as_str()));
    assert_eq!(got["USERPROFILE"].as_deref(), Some(dir.as_str()));
    let want = env_map(&home);
    for key in ["AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE", "AWS_LOGIN_CACHE_DIRECTORY"] {
        assert_eq!(got[key].as_deref(), Some(want[key].as_str()), "{key}");
    }
}

/// A key-mode and a profile home left behind, as after a crash.
fn crashed_homes(parent: &Path, real: &Path) -> [PathBuf; 2] {
    let keys = prepare_in(parent, "aws-keys", &Mode::Keys).unwrap();
    let with_profile = prepare_in(parent, "aws-profile", &profile(real, &[])).unwrap();
    let dirs = [keys.dir.clone(), with_profile.dir.clone()];
    std::mem::forget(keys);
    std::mem::forget(with_profile);
    dirs
}

#[test]
fn the_sweep_removes_stale_homes_and_leaves_the_real_sso() {
    let root = TempTree::new("rv36-aws-sweep");
    let real = fake_home(root.path());
    let parent = root.path().join("aws-home");
    let homes = crashed_homes(&parent, &real);
    fs::create_dir(parent.join("keep-me")).unwrap();
    fs::write(parent.join("aws-file"), "x").unwrap();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("f"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, parent.join("aws-link")).unwrap();
    assert_eq!(sweep_in(&parent, SystemTime::now() + Duration::from_secs(60)), 2);
    for dir in &homes {
        assert!(fs::symlink_metadata(dir).is_err(), "{} removed", dir.display());
    }
    assert!(real.join(".aws/sso/cache/t.json").is_file());
    assert!(real.join(".aws/cli/alias").is_file());
    assert!(parent.join("keep-me").is_dir());
    assert!(parent.join("aws-file").is_file());
    #[cfg(unix)]
    assert!(fs::symlink_metadata(parent.join("aws-link")).unwrap().file_type().is_symlink());
    assert!(outside.join("f").is_file());
}

#[test]
fn the_sweep_keeps_a_home_made_after_start() {
    let root = TempTree::new("rv36-aws-sweep");
    let real = fake_home(root.path());
    let parent = root.path().join("aws-home");
    let started = SystemTime::now();
    let homes = crashed_homes(&parent, &real);
    assert_eq!(sweep_in(&parent, cutoff_for(started).unwrap()), 0);
    assert!(homes.iter().all(|d| d.is_dir()));
}

#[test]
fn the_sweep_never_fails() {
    let root = TempTree::new("rv36-aws-sweep");
    let later = SystemTime::now() + Duration::from_secs(60);
    assert_eq!(sweep_in(&root.path().join("gone"), later), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir_all(elsewhere.join("aws-x")).unwrap();
        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
        assert_eq!(sweep_in(&linked, later), 0, "a linked parent is not followed");
        assert!(elsewhere.join("aws-x").is_dir());

        let parent = root.path().join("aws-home");
        let locked = parent.join("aws-a/locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("f"), "x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        fs::create_dir_all(parent.join("aws-b")).unwrap();
        let removed = sweep_in(&parent, later);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(removed, 1);
        assert!(!parent.join("aws-b").exists());
        assert!(locked.join("f").is_file());
    }
}

#[cfg(windows)]
#[test]
fn the_sweep_removes_a_junction_as_a_link() {
    use crate::commands::link_fallback::{create_link_with, LinkMade};
    let root = TempTree::new("rv36-aws-sweep");
    let real = fake_home(root.path());
    let sso = real.join(".aws").join("sso");
    let aws = root.path().join("aws-home").join("aws-j").join(".aws");
    fs::create_dir_all(&aws).unwrap();
    assert_eq!(create_link_with(&sso, &aws.join("sso"), false, true), Ok(LinkMade::Junction));
    assert_eq!(sweep_in(&root.path().join("aws-home"), SystemTime::now() + Duration::from_secs(60)), 1);
    assert!(fs::symlink_metadata(root.path().join("aws-home").join("aws-j")).is_err());
    assert!(sso.join("cache").join("t.json").is_file());
}
