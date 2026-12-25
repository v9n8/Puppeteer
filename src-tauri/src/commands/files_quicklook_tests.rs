use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A fresh private (0700) dir under the system temp dir (an allowed viewer root on every OS), canonical.
struct Dir(PathBuf);

impl Dir {
    fn new(prefix: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        create_private_dir(&dir).unwrap();
        Dir(dir.canonicalize().unwrap())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn root(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A render that counts its calls and leaves a PNG the way qlmanage names it.
fn fake(count: &AtomicUsize) -> impl FnOnce(&Path, &Path, u32) -> Result<(), RenderError> + '_ {
    move |staging, file, _px| {
        count.fetch_add(1, Ordering::SeqCst);
        let name = format!("{}.png", file.file_name().unwrap().to_string_lossy());
        std::fs::write(staging.join(name), b"png").map_err(|e| RenderError::Io(e.to_string()))
    }
}

fn open(os: &str, cache: &Dir, project: &Dir, file: &str, count: &AtomicUsize) -> Result<PathBuf, String> {
    open_px(os, cache, project, file, 512, count)
}

fn open_px(os: &str, cache: &Dir, project: &Dir, file: &str, px: u32, count: &AtomicUsize) -> Result<PathBuf, String> {
    preview(os, &cache.0, project.root(), file, px, fake(count))
}

/// Files and dirs of `dir`, filled the way a cache looks: two images, a failure, a staging dir.
fn filled(dir: &Dir) -> Vec<String> {
    dir.write("a-512.png", &[0; 1024]);
    dir.write("b-512.png", &[0; 1024]);
    dir.write("c-512.fail", b"timeout");
    std::fs::create_dir(dir.0.join("tmp-left")).unwrap();
    dir.write("tmp-left/x.png", b"png");
    dir.names()
}

/// A clock an hour ahead: every staging dir made now is stale by then.
fn later() -> SystemTime {
    SystemTime::now() + Duration::from_secs(3600)
}

fn bump_mtime(path: &Path) {
    let later = std::fs::metadata(path).unwrap().modified().unwrap() + Duration::from_secs(1);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(later).unwrap();
}

#[test]
fn only_macos_is_supported() {
    assert!(supported("macos"));
    for os in ["windows", "linux", "ios", "freebsd", ""] {
        assert!(!supported(os), "{os}");
    }
}

#[test]
fn a_non_macos_os_is_refused_before_any_work() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    project.write("a.docx", b"doc");
    for os in ["windows", "linux"] {
        assert_eq!(open(os, &cache, &project, "a.docx", &count), Err(UNSUPPORTED_OS.to_string()));
        // Not even the path is looked at.
        assert_eq!(open(os, &cache, &project, "/etc/hosts", &count), Err(UNSUPPORTED_OS.to_string()));
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(cache.names().is_empty());
}

#[test]
fn file_key_is_stable_and_follows_path_mtime_size() {
    let path = Path::new("/p/a.docx");
    let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let key = file_key(path, t, 10);
    assert_eq!(key, file_key(path, t, 10));
    assert_eq!(key.len(), 32);
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
    for other in [
        file_key(Path::new("/p/b.docx"), t, 10),
        // 100 ns: a Windows `SystemTime` drops anything finer, as the file system does.
        file_key(path, t + Duration::from_nanos(100), 10),
        file_key(path, t, 11),
    ] {
        assert_ne!(key, other);
    }
}

#[test]
fn each_size_is_cached_apart() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    project.write("a.docx", b"doc");
    let small = open_px("macos", &cache, &project, "a.docx", 512, &count).unwrap();
    let large = open_px("macos", &cache, &project, "a.docx", 2048, &count).unwrap();
    assert_ne!(small, large);
    assert!(small.to_string_lossy().ends_with("-512.png") && large.to_string_lossy().ends_with("-2048.png"));
    assert_eq!(open_px("macos", &cache, &project, "a.docx", 512, &count).unwrap(), small);
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[test]
fn a_cached_image_is_reused_without_rendering() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    project.write("a.docx", b"doc");
    let first = open("macos", &cache, &project, "a.docx", &count).unwrap();
    let second = open("macos", &cache, &project, "a.docx", &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(first, second);
    assert!(first.starts_with(&cache.0));
    assert_eq!(first.extension().unwrap(), "png");
    // The staging dir is gone; only the image is kept.
    assert_eq!(cache.names(), [first.file_name().unwrap().to_string_lossy().into_owned()]);
}

#[test]
fn a_changed_file_renders_again() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    let path = project.write("a.docx", b"doc");
    let first = open("macos", &cache, &project, "a.docx", &count).unwrap();
    bump_mtime(&path);
    let second = open("macos", &cache, &project, "a.docx", &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_ne!(first, second);
    std::fs::write(&path, b"longer doc").unwrap();
    open("macos", &cache, &project, "a.docx", &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 3);
}

#[test]
fn two_spellings_of_a_path_share_one_key() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    std::fs::create_dir(project.0.join("dir")).unwrap();
    project.write("dir/a.docx", b"doc");
    let abs = project.0.join("dir").join("a.docx");
    let a = open("macos", &cache, &project, "dir/a.docx", &count).unwrap();
    let b = open("macos", &cache, &project, "dir/./a.docx", &count).unwrap();
    let c = open("macos", &cache, &project, abs.to_str().unwrap(), &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!((&a, &a), (&b, &c));
}

#[test]
fn a_failure_is_cached_until_the_file_changes() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    let path = project.write("broken.pages", b"garbage");
    let failing = |count: &AtomicUsize| {
        let res = preview("macos", &cache.0, project.root(), "broken.pages", 512, |_, _, _| {
            count.fetch_add(1, Ordering::SeqCst);
            Err(RenderError::File("timeout".to_string()))
        });
        res.unwrap_err()
    };
    assert_eq!(failing(&count), "quicklook_failed: timeout");
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(cache.names().iter().any(|n| n.ends_with(".fail")), "{:?}", cache.names());
    let again = failing(&count);
    assert!(again.starts_with(FAILED), "{again}");
    assert_eq!(count.load(Ordering::SeqCst), 1, "a cached failure does not render");
    bump_mtime(&path);
    failing(&count);
    assert_eq!(count.load(Ordering::SeqCst), 2, "a changed file is tried again");
    assert!(!cache.names().iter().any(|n| n.starts_with("tmp-")), "{:?}", cache.names());
}

#[test]
fn a_render_without_an_image_is_a_failure() {
    // qlmanage exits 0 and writes nothing for a file it cannot read.
    let (cache, project) = (Dir::new("ql-cache"), Dir::new("ql-project"));
    project.write("a.docx", b"PK garbage");
    let err = preview("macos", &cache.0, project.root(), "a.docx", 512, |_, _, _| Ok(())).unwrap_err();
    assert_eq!(err, "quicklook_failed: no image");
    let names = cache.names();
    assert_eq!(names.len(), 1);
    assert!(names[0].ends_with(".fail"), "{names:?}");
}

#[test]
fn our_own_errors_are_not_cached() {
    // A failed spawn (EAGAIN under load) says nothing about the file: the next open tries again.
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    project.write("a.docx", b"doc");
    let spawn_fails = |_: &Path, _: &Path, _: u32| -> Result<(), RenderError> {
        count.fetch_add(1, Ordering::SeqCst);
        Err(RenderError::Io("Resource temporarily unavailable".to_string()))
    };
    let err = preview("macos", &cache.0, project.root(), "a.docx", 512, spawn_fails).unwrap_err();
    assert_eq!(err, "quicklook_failed: Resource temporarily unavailable");
    assert!(cache.names().is_empty(), "{:?}", cache.names());
    open("macos", &cache, &project, "a.docx", &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[cfg(unix)]
#[test]
fn a_planted_fail_link_is_not_followed() {
    let (cache, other) = (Dir::new("ql-cache"), Dir::new("ql-victim"));
    let victim = other.0.join("victim");
    std::os::unix::fs::symlink(&victim, cache.0.join("k-512.fail")).unwrap();
    let err = render_cached(&cache.0, "k", "k-512", |_| Err(RenderError::File("no image".to_string()))).unwrap_err();
    assert!(err.starts_with(FAILED), "{err}");
    assert!(!victim.exists(), "the marker went through the link");
}

#[test]
fn eviction_drops_oldest_until_under_cap() {
    let t = |s| UNIX_EPOCH + Duration::from_secs(s);
    let entries = vec![
        (PathBuf::from("new"), t(30), 1024),
        (PathBuf::from("old"), t(10), 1024),
        (PathBuf::from("mid"), t(20), 1024),
    ];
    assert_eq!(eviction(entries.clone(), 2048), [PathBuf::from("old")]);
    assert_eq!(eviction(entries.clone(), 1024), [PathBuf::from("old"), PathBuf::from("mid")]);
    assert!(eviction(entries.clone(), 3072).is_empty());
    assert_eq!(eviction(entries, 0).len(), 3);
}

#[test]
fn prune_keeps_the_cache_under_the_cap() {
    let cache = Dir::new("ql-cache");
    for (i, name) in ["b.png", "a.png", "c.fail"].iter().enumerate() {
        let path = cache.write(name, &[0; 1024]);
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
    }
    std::fs::create_dir(cache.0.join("tmp-render")).unwrap();
    prune(&cache.0, 2048);
    assert_eq!(cache.names(), ["a.png", "c.fail", "tmp-render"]);
    prune(&cache.0, 1024);
    assert_eq!(cache.names(), ["c.fail", "tmp-render"]);
    // A missing dir is nothing to prune.
    prune(&cache.0.join("missing"), 0);
}

#[test]
fn a_result_outside_the_cache_is_refused() {
    let base = Dir::new("ql-inside");
    let cache = base.0.join("cache");
    std::fs::create_dir(&cache).unwrap();
    std::fs::create_dir(base.0.join("cache-evil")).unwrap();
    base.write("x.png", b"png");
    base.write("cache-evil/x.png", b"png");
    base.write("cache/ok.png", b"png");
    assert!(inside(&cache, &cache.join("ok.png")));
    assert!(!inside(&cache, &cache.join("..").join("x.png")));
    assert!(!inside(&cache, &base.0.join("cache-evil").join("x.png")));
    assert!(!inside(&cache, &cache.join("missing.png")));
}

#[test]
fn same_key_renders_once_under_concurrency() {
    let cache = Dir::new("ql-cache");
    let count = AtomicUsize::new(0);
    let render = |staging: &Path| {
        count.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(staging.join("a.docx.png"), b"png").map_err(|e| RenderError::Io(e.to_string()))
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| render_cached(&cache.0, "samekey", "samekey-512", render));
        let b = s.spawn(|| render_cached(&cache.0, "samekey", "samekey-512", render));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(a.unwrap(), b.unwrap());
}

#[test]
fn two_sizes_of_one_file_render_one_at_a_time() {
    // A narrow pane asks 1024, a wide tab 2048: still one qlmanage on the file at a time.
    let cache = Dir::new("ql-cache");
    let (running, most, count) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let render = |staging: &Path| {
        count.fetch_add(1, Ordering::SeqCst);
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        running.fetch_sub(1, Ordering::SeqCst);
        std::fs::write(staging.join("a.docx.png"), b"png").map_err(|e| RenderError::Io(e.to_string()))
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| render_cached(&cache.0, "onefile", "v1-1024", render));
        let b = s.spawn(|| render_cached(&cache.0, "onefile", "v1-2048", render));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(most.load(Ordering::SeqCst), 1, "two renders of one file ran together");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_ne!(a.unwrap(), b.unwrap());
}

#[test]
fn a_save_during_a_render_waits_for_it() {
    // Each debounced save renders the new version; the old version's qlmanage may still run.
    let (cache, project) = (Dir::new("ql-cache"), Dir::new("ql-project"));
    let path = project.write("a.docx", b"doc");
    let (running, most, count) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let render = |staging: &Path, _: &Path, _: u32| -> Result<(), RenderError> {
        count.fetch_add(1, Ordering::SeqCst);
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        running.fetch_sub(1, Ordering::SeqCst);
        std::fs::write(staging.join("a.docx.png"), b"png").map_err(|e| RenderError::Io(e.to_string()))
    };
    let (old, new) = std::thread::scope(|s| {
        let old = s.spawn(|| preview("macos", &cache.0, project.root(), "a.docx", 512, render));
        let deadline = Instant::now() + Duration::from_secs(5);
        while running.load(Ordering::SeqCst) == 0 {
            assert!(!old.is_finished(), "the first preview ended without rendering");
            assert!(Instant::now() < deadline, "the first render did not start within 5 s");
            std::thread::sleep(Duration::from_millis(5));
        }
        bump_mtime(&path);
        let new = s.spawn(|| preview("macos", &cache.0, project.root(), "a.docx", 512, render));
        (old.join().unwrap(), new.join().unwrap())
    });
    assert_eq!(most.load(Ordering::SeqCst), 1, "two versions of one file rendered together");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_ne!(old.unwrap(), new.unwrap());
}

#[test]
fn fresh_staging_dirs_are_kept_at_startup() {
    // The prune runs detached: a preview may already render into a tmp- dir.
    let cache = Dir::new("ql-cache");
    let before = filled(&cache);
    prune_for("macos", &cache.0, CAP, SystemTime::now());
    assert_eq!(cache.names(), before);
    assert!(stale_before(SystemTime::now()) <= SystemTime::now() - TIMEOUT);
}

#[test]
fn private_mode_has_no_group_or_other_bits() {
    for mode in [0o700, 0o40700, 0o600] {
        assert!(private_mode(mode), "{mode:o}");
    }
    for mode in [0o755, 0o40755, 0o770, 0o701, 0o707] {
        assert!(!private_mode(mode), "{mode:o}");
    }
}

#[test]
fn a_file_at_the_cache_name_is_refused() {
    let temp = Dir::new("ql-temp");
    let path = temp.write(CACHE_DIR, b"not a dir");
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let err = own_dir(&path).unwrap_err();
    assert!(err.contains("is not this user's private directory"), "{err}");
}

#[cfg(unix)]
#[test]
fn the_cache_dir_is_created_private() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Dir::new("ql-temp");
    let dir = cache_dir_in(&temp.0).unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

#[cfg(unix)]
#[test]
fn an_open_cache_dir_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Dir::new("ql-temp");
    let dir = temp.0.join(CACHE_DIR);
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("old.png"), [0u8; 1024]).unwrap();
    let err = cache_dir_in(&temp.0).unwrap_err();
    assert!(err.contains("is not this user's private directory"), "{err}");
    prune_for("macos", &dir, 0, later());
    assert!(dir.join("old.png").exists(), "an open dir was pruned");
}

#[test]
fn startup_prune_does_nothing_off_macos() {
    let cache = Dir::new("ql-cache");
    let before = filled(&cache);
    for os in ["windows", "linux"] {
        prune_for(os, &cache.0, 0, later());
        assert_eq!(cache.names(), before, "{os}");
    }
}

#[test]
fn startup_prune_removes_staging_dirs_and_trims_on_macos() {
    let cache = Dir::new("ql-cache");
    filled(&cache);
    prune_for("macos", &cache.0, CAP, later());
    assert_eq!(cache.names(), ["a-512.png", "b-512.png", "c-512.fail"]);
    prune_for("macos", &cache.0, 0, later());
    assert!(cache.names().is_empty(), "{:?}", cache.names());
}

#[test]
fn the_cache_dir_is_made_ours() {
    let temp = Dir::new("ql-temp");
    let dir = cache_dir_in(&temp.0).unwrap();
    assert_eq!(dir, temp.0.join(CACHE_DIR));
    assert_eq!(cache_dir_in(&temp.0).unwrap(), dir, "an existing dir of ours is kept");
}

#[cfg(unix)]
#[test]
fn a_planted_cache_link_is_refused() {
    // Under a shared /tmp another user could make the fixed name first, e.g. a link to our files.
    let (temp, target) = (Dir::new("ql-temp"), Dir::new("ql-target"));
    target.write("old.png", &[0; 1024]);
    std::os::unix::fs::symlink(&target.0, temp.0.join(CACHE_DIR)).unwrap();
    let err = cache_dir_in(&temp.0).unwrap_err();
    assert!(err.contains("is not this user's private directory"), "{err}");
    prune_for("macos", &temp.0.join(CACHE_DIR), 0, later());
    assert_eq!(target.names(), ["old.png"], "startup prune followed the link");
}

#[cfg(unix)]
#[test]
fn a_hung_child_is_killed_at_the_timeout() {
    let mut child = Command::new("sleep").arg("5").spawn().unwrap();
    let started = Instant::now();
    assert_eq!(wait_or_kill(&mut child, Duration::from_millis(100)), Err(RenderError::File("timeout".to_string())));
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert!(child.try_wait().unwrap().is_some(), "the child is reaped");
}

#[cfg(unix)]
#[test]
fn a_failing_exit_is_the_files_failure() {
    let status = |code: &str| Command::new("sh").args(["-c", &format!("exit {code}")]).status().unwrap();
    assert_eq!(exit_result(status("0")), Ok(()));
    assert_eq!(exit_result(status("3")), Err(RenderError::File("exit status: 3".to_string())));
}

#[test]
fn child_env_keeps_only_path_home_tmpdir() {
    let env = child_env(|name| match name {
        "HOME" => Some("/Users/me".into()),
        "TMPDIR" => Some("/var/tmp/x".into()),
        "ANTHROPIC_API_KEY" | "GITHUB_TOKEN" => Some("secret".into()),
        _ => None,
    });
    assert_eq!(
        env,
        [("PATH", OsString::from("/usr/bin:/bin")), ("HOME", "/Users/me".into()), ("TMPDIR", "/var/tmp/x".into())]
    );
    assert_eq!(child_env(|_| None), [("PATH", OsString::from("/usr/bin:/bin"))]);
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_project_is_refused() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    std::os::unix::fs::symlink("/etc/hosts", project.0.join("evil.docx")).unwrap();
    assert_eq!(
        open("macos", &cache, &project, "evil.docx", &count),
        Err("Refusing to read a file outside the project".to_string())
    );
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(cache.names().is_empty());
}

#[test]
fn a_directory_or_missing_file_is_refused() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    std::fs::create_dir(project.0.join("x.docx")).unwrap();
    assert_eq!(open("macos", &cache, &project, "x.docx", &count), Err("x.docx is a directory, not a file".to_string()));
    assert_eq!(open("macos", &cache, &project, "gone.docx", &count), Err("File not found: gone.docx".to_string()));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn other_extensions_are_unsupported_without_rendering() {
    let (cache, project, count) = (Dir::new("ql-cache"), Dir::new("ql-project"), AtomicUsize::new(0));
    let random: Vec<u8> = (0..256u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    for name in ["random.bin", "a.zip", "notes.txt", "noext"] {
        project.write(name, &random);
        assert_eq!(open("macos", &cache, &project, name, &count), Err(UNSUPPORTED_TYPE.to_string()), "{name}");
    }
    project.write("UPPER.DOCX", b"doc");
    open("macos", &cache, &project, "UPPER.DOCX", &count).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn quicklook_exts_match_the_frontend() {
    let src = include_str!("../../../src/lib/fileKind.ts");
    let start = src.find("export const QUICKLOOK_EXT = [").expect("QUICKLOOK_EXT in fileKind.ts");
    let body = &src[start..start + src[start..].find(']').unwrap()];
    let fe: Vec<&str> = body.split('\'').skip(1).step_by(2).collect();
    assert_eq!(fe, QUICKLOOK_EXT);
}

#[test]
fn max_px_is_clamped() {
    assert_eq!(clamp_px(0), 64);
    assert_eq!(clamp_px(512), 512);
    assert_eq!(clamp_px(10_000), 2048);
}

#[test]
fn quicklook_command_is_gated_local_and_registered() {
    let module = include_str!("files_quicklook.rs");
    let module = &module[..module.find("#[cfg(test)]").unwrap()];
    assert!(module.contains("crate::features::require(db.inner(), FEATURE)"));
    assert!(include_str!("../handlers.rs").contains("commands::files::quicklook::quicklook_preview"));
    assert!(include_str!("../lib.rs").contains("commands::files::quicklook::prune_at_startup"));
    for remote in [include_str!("../remote/handler.rs"), include_str!("../remote/command.rs")] {
        assert!(!remote.contains("quicklook"));
    }
}

/// Real `qlmanage`: needs a logged-in macOS session with Quick Look services.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs Quick Look services"]
fn qlmanage_renders_an_rtf_with_a_hostile_name() {
    let (cache, project) = (Dir::new("ql-cache"), Dir::new("ql-project"));
    let name = "a b;$(touch PWNED).rtf";
    project.write(name, b"{\\rtf1\\ansi Hello Quick Look}");
    let png = preview("macos", &cache.0, project.root(), name, 512, qlmanage).unwrap();
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    assert!(!project.0.join("PWNED").exists() && !Path::new("PWNED").exists());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs Quick Look services"]
fn qlmanage_fails_on_a_corrupt_file() {
    // .docx: qlmanage exits 0 with no image; Keynote: may hang until TIMEOUT.
    let random: Vec<u8> = (0..300u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    for (name, bytes) in [("broken.docx", &b"PK\x03\x04garbage"[..]), ("broken.key", &random[..])] {
        let (cache, project) = (Dir::new("ql-cache"), Dir::new("ql-project"));
        project.write(name, bytes);
        let err = preview("macos", &cache.0, project.root(), name, 512, qlmanage).unwrap_err();
        assert!(err.starts_with(FAILED), "{name}: {err}");
        assert!(cache.names().iter().any(|n| n.ends_with(".fail")), "{name}: {:?}", cache.names());
    }
}
