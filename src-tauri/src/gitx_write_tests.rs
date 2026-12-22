use super::*;

#[test]
fn the_tail_keeps_only_the_last_bytes() {
    let mut buf = Vec::new();
    push_tail(&mut buf, b"hello ", 8);
    push_tail(&mut buf, b"world", 8);
    assert_eq!(buf, b"lo world");
    push_tail(&mut buf, b"0123456789", 8);
    assert_eq!(buf, b"23456789");
}

#[test]
fn every_path_is_a_literal_pathspec() {
    let paths = vec!["a b.txt".to_string(), "*.rs".to_string(), ":(glob)x".to_string()];
    assert_eq!(literal_pathspecs(&paths), [":(literal)a b.txt", ":(literal)*.rs", ":(literal):(glob)x"]);
}

#[test]
fn a_value_passed_in_env_survives_the_removal_of_its_name() {
    // `remove` strips what git would inherit; `env` is what the caller wants
    // git to see, even under a removed name (a push's proxy credential).
    let env = [
        (OsString::from("GIT_CONFIG_COUNT"), OsString::from("1")),
        (OsString::from("GIT_CONFIG_KEY_0"), OsString::from("ship.probe")),
        (OsString::from("GIT_CONFIG_VALUE_0"), OsString::from("ok")),
    ];
    let out = run_write(&std::env::temp_dir(), ["config", "--get", "ship.probe"], &env, &["GIT_CONFIG_COUNT"], Duration::from_secs(30)).unwrap();
    assert!(out.success, "{}", out.combined());
    assert_eq!(out.stdout, "ok");
}

#[cfg(unix)]
mod hooks {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use crate::gitx::write::{run_write, TAIL_BYTES};
    use crate::gitx::TIMED_OUT;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An empty repository with an identity (test setup only) and `hook` as
    /// its pre-commit hook.
    fn repo_with_hook(hook: &str) -> Repo {
        let dir = std::env::temp_dir().join(format!("puppeteer-gitxw-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Test setup only: an identity, no signing, the repo's own hooks dir.
        for args in [
            &["init", "-q"][..],
            &["config", "user.name", "t"],
            &["config", "user.email", "t@t"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.hooksPath", ".git/hooks"],
        ] {
            assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
        }
        let path = dir.join(".git/hooks/pre-commit");
        std::fs::write(&path, format!("#!/bin/sh\n{hook}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Repo(dir)
    }

    #[test]
    fn a_hanging_hook_is_killed_at_the_deadline() {
        let r = repo_with_hook("sleep 30");
        let started = Instant::now();
        let out = run_write(&r.0, ["commit", "--allow-empty", "-m", "x"], &[], &[], Duration::from_secs(1));
        assert_eq!(out.unwrap_err(), TIMED_OUT);
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn a_failing_hook_keeps_the_end_of_its_output() {
        let r = repo_with_hook("head -c 1048576 /dev/zero | tr '\\0' a; echo; echo HOOK-END; exit 1");
        let out = run_write(&r.0, ["commit", "--allow-empty", "-m", "x"], &[], &[], Duration::from_secs(30)).unwrap();
        assert!(!out.success);
        let all = out.combined();
        assert!(all.ends_with("HOOK-END"), "{}", &all[all.len().saturating_sub(40)..]);
        assert!(out.stderr.len() <= TAIL_BYTES && out.stdout.len() <= TAIL_BYTES);
    }
}
