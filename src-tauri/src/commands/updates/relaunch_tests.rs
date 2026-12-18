use super::*;

#[test]
fn bundle_is_found_in_applications() {
    let exe = Path::new("/Applications/Puppeteer.app/Contents/MacOS/puppeteer");
    assert_eq!(bundle_from_exe(exe), Some(PathBuf::from("/Applications/Puppeteer.app")));
}

#[test]
fn bundle_is_found_outside_applications_with_spaces() {
    let exe = Path::new("/Users/a b/My Apps/Puppeteer Beta.app/Contents/MacOS/puppeteer");
    assert_eq!(bundle_from_exe(exe), Some(PathBuf::from("/Users/a b/My Apps/Puppeteer Beta.app")));
}

#[test]
fn a_binary_outside_a_bundle_has_none() {
    for exe in [
        "/Users/a/Puppeteer/src-tauri/target/debug/puppeteer",
        "/x/Contents/MacOS/bin",
        "/x.app/MacOS/bin",
        "/puppeteer",
    ] {
        assert_eq!(bundle_from_exe(Path::new(exe)), None, "{exe}");
    }
}

#[test]
fn helper_argv_passes_the_bundle_as_one_untouched_argument() {
    let bundle = Path::new("/Apps/it's \"odd\"; $(touch x).app");
    let argv = helper_argv(4242, bundle, WAIT_TICKS, OPEN);
    let want: Vec<OsString> = vec![
        "-c".into(),
        SCRIPT.into(),
        "sh".into(),
        "4242".into(),
        bundle.as_os_str().to_owned(),
        "200".into(),
        "/usr/bin/open".into(),
    ];
    assert_eq!(argv, want);
    assert!(!SCRIPT.contains("4242") && !SCRIPT.contains("odd"));
}

#[cfg(unix)]
mod script {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    /// A temp dir with a fake `open` that logs each argument on its own line, then whether
    /// `$TARGET_PID` was still alive when it ran. Removed on drop.
    struct FakeOpen {
        dir: PathBuf,
    }

    impl FakeOpen {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("puppeteer-relaunch-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let open = dir.join("open");
            std::fs::write(
                &open,
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"$LOG\"; done\n\
                 if kill -0 \"$TARGET_PID\" 2>/dev/null; then echo alive >> \"$LOG\"; else echo gone >> \"$LOG\"; fi\n",
            )
            .unwrap();
            std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
            Self { dir }
        }

        /// Runs the helper to completion against `pid` and returns how long it took.
        fn run(&self, pid: u32, bundle: &Path, ticks: u32) -> Duration {
            let open = self.dir.join("open");
            let started = Instant::now();
            let out = Command::new("/bin/sh")
                .args(helper_argv(pid, bundle, ticks, open.to_str().unwrap()))
                .env("LOG", self.dir.join("log"))
                .env("TARGET_PID", pid.to_string())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            started.elapsed()
        }

        fn log(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.join("log")).unwrap_or_default().lines().map(String::from).collect()
        }
    }

    impl Drop for FakeOpen {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn spawn_sleep(secs: &str) -> Child {
        Command::new("/bin/sleep").arg(secs).spawn().unwrap()
    }

    #[test]
    fn waits_for_the_process_to_end_then_opens_the_bundle() {
        let fake = FakeOpen::new();
        let mut child = spawn_sleep("0.5");
        let pid = child.id();
        // Reaped as soon as it ends; a zombie would still answer `kill -0`.
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        let bundle = Path::new("/Applications/Puppeteer.app");
        let took = fake.run(pid, bundle, WAIT_TICKS);
        reaper.join().unwrap();
        assert_eq!(fake.log(), ["-n", "/Applications/Puppeteer.app", "gone"]);
        assert!(took >= Duration::from_millis(400), "{took:?}");
    }

    #[test]
    fn the_wait_is_bounded() {
        let fake = FakeOpen::new();
        let mut child = spawn_sleep("30");
        let took = fake.run(child.id(), Path::new("/Applications/Puppeteer.app"), 3);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(took < Duration::from_secs(2), "{took:?}");
        assert_eq!(fake.log(), ["-n", "/Applications/Puppeteer.app", "alive"]);
    }

    #[test]
    fn a_dead_pid_opens_at_once() {
        let fake = FakeOpen::new();
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let took = fake.run(pid, Path::new("/Applications/Puppeteer.app"), WAIT_TICKS);
        assert!(took < Duration::from_secs(1), "{took:?}");
        assert_eq!(fake.log(), ["-n", "/Applications/Puppeteer.app", "gone"]);
    }

    #[test]
    fn a_hostile_bundle_path_is_never_run_as_shell() {
        let fake = FakeOpen::new();
        let d = fake.dir.display();
        let bundle = format!("/tmp/x y/'; touch {d}/pwned; $(touch {d}/pwned2).app");
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        fake.run(pid, Path::new(&bundle), WAIT_TICKS);
        assert_eq!(fake.log(), ["-n", bundle.as_str(), "gone"]);
        assert!(!fake.dir.join("pwned").exists());
        assert!(!fake.dir.join("pwned2").exists());
    }
}
