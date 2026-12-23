use super::*;

struct Repo {
    dir: PathBuf,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false"])
        // GIT_AUTHOR_*/GIT_COMMITTER_* beat `-c user.*`, and a Puppeteer session exports them.
        .envs([
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@t"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@t"),
        ])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// An empty repository on branch `main` (no commit yet).
fn unborn() -> Repo {
    let dir = std::env::temp_dir().join(format!("puppeteer-gitx-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    // CI has no global identity; autocrlf off keeps the counts the same on Windows.
    sh(&dir, &["config", "user.name", "t"]);
    sh(&dir, &["config", "user.email", "t@t"]);
    sh(&dir, &["config", "core.autocrlf", "false"]);
    Repo { dir }
}

/// A repository with one commit holding `a.txt` (3 lines).
fn repo() -> Repo {
    let r = unborn();
    write(&r.dir, "a.txt", "one\ntwo\nthree\n");
    commit_all(&r.dir, "init");
    r
}

fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn commit_all(dir: &Path, msg: &str) {
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", msg]);
}

fn renames() -> DiffOpts {
    DiffOpts { renames: true }
}

/// The diff the Uncommitted source shows.
fn uncommitted(dir: &Path) -> Diff {
    let base = head(dir).unwrap().unwrap_or_else(|| empty_tree(dir).unwrap());
    let index = ScratchIndex::new(dir).unwrap();
    index.stage_all(dir).unwrap();
    diff(dir, Some(index.path()), &["--cached", base.as_str()], renames()).unwrap()
}

fn file<'a>(d: &'a Diff, path: &str) -> &'a ChangedFile {
    d.files.iter().find(|f| f.path == path).unwrap_or_else(|| panic!("{path} not in {:?}", d.files))
}

#[test]
fn uncommitted_includes_untracked_and_leaves_index_alone() {
    let r = repo();
    write(&r.dir, "a.txt", "one\n2\nthree\nfour\n");
    write(&r.dir, "new.txt", "x\ny\n");
    let index = r.dir.join(".git").join("index");
    let before = (std::fs::read(&index).unwrap(), std::fs::metadata(&index).unwrap().modified().unwrap());

    let d = uncommitted(&r.dir);
    let a = file(&d, "a.txt");
    assert_eq!((a.status, a.added, a.deleted), (FileStatus::Modified, Some(2), Some(1)));
    let n = file(&d, "new.txt");
    assert_eq!((n.status, n.added, n.deleted), (FileStatus::Added, Some(2), Some(0)));
    assert!(d.patch.contains("diff --git a/new.txt b/new.txt"));
    assert!(!d.truncated);

    let after = (std::fs::read(&index).unwrap(), std::fs::metadata(&index).unwrap().modified().unwrap());
    assert_eq!(before, after, "the real index changed");
    let status = run(&r.dir, None, ["status", "--porcelain"]).unwrap();
    assert!(status.contains("?? new.txt"), "{status}");
}

#[test]
fn uncommitted_on_unborn_head_is_all_added() {
    let r = unborn();
    write(&r.dir, "a.txt", "a\n");
    write(&r.dir, "b/c.txt", "c\nd\n");
    assert_eq!(head(&r.dir).unwrap(), None);
    let d = uncommitted(&r.dir);
    assert_eq!(d.files.len(), 2);
    assert!(d.files.iter().all(|f| f.status == FileStatus::Added));
    assert_eq!(file(&d, "b/c.txt").added, Some(2));
    assert_eq!(log(&r.dir, 50).unwrap(), Vec::new());
}

#[test]
fn branch_vs_base_uses_merge_base() {
    let r = repo();
    sh(&r.dir, &["checkout", "-qb", "feature"]);
    write(&r.dir, "feature.txt", "f\n");
    commit_all(&r.dir, "feature work");
    sh(&r.dir, &["checkout", "-q", "main"]);
    write(&r.dir, "main-only.txt", "m\n");
    commit_all(&r.dir, "main moves on");
    sh(&r.dir, &["checkout", "-q", "feature"]);
    write(&r.dir, "wip.txt", "w\n");

    let base = resolve_commit(&r.dir, "main").unwrap();
    let head = head(&r.dir).unwrap().unwrap();
    let merge_base = run(&r.dir, None, ["merge-base", base.as_str(), head.as_str()]).unwrap();
    let index = ScratchIndex::new(&r.dir).unwrap();
    index.stage_all(&r.dir).unwrap();
    let d = diff(&r.dir, Some(index.path()), &["--cached", merge_base.trim()], renames()).unwrap();
    let paths: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["feature.txt", "wip.txt"]);
}

#[test]
fn commit_vs_parent_and_root_commit_vs_empty_tree() {
    let r = repo();
    write(&r.dir, "a.txt", "one\ntwo\n");
    write(&r.dir, "b.txt", "b\n");
    commit_all(&r.dir, "second");

    let sha = resolve_commit(&r.dir, "HEAD").unwrap();
    let parent = resolve_commit(&r.dir, &format!("{sha}^1")).unwrap();
    let d = diff(&r.dir, None, &[parent.as_str(), sha.as_str()], renames()).unwrap();
    assert_eq!(file(&d, "a.txt").deleted, Some(1));
    assert_eq!(file(&d, "b.txt").status, FileStatus::Added);

    let root = resolve_commit(&r.dir, "HEAD~1").unwrap();
    assert!(resolve_commit(&r.dir, &format!("{root}^1")).is_err());
    let empty = empty_tree(&r.dir).unwrap();
    let d = diff(&r.dir, None, &[empty.as_str(), root.as_str()], renames()).unwrap();
    let a = file(&d, "a.txt");
    assert_eq!((a.status, a.added), (FileStatus::Added, Some(3)));

    let commits = log(&r.dir, 50).unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!((commits[0].sha.as_str(), commits[0].subject.as_str()), (sha.as_str(), "second"));
    assert_eq!(commits[0].author, "t");
    assert!(sha.starts_with(&commits[0].short));
}

#[test]
fn patch_over_cap_is_cut_at_line_and_files_complete() {
    let r = repo();
    let line = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n"; // 64 bytes
    write(&r.dir, "big.txt", &line.repeat(MAX_PATCH_BYTES / 64 + 100));
    write(&r.dir, "small.txt", "s\n");
    let d = uncommitted(&r.dir);
    assert!(d.truncated);
    assert!(d.patch.len() <= MAX_PATCH_BYTES);
    assert!(d.patch.ends_with('\n'));
    assert_eq!(d.files.len(), 2, "the file list stays complete");
    assert_eq!(file(&d, "small.txt").added, Some(1));
}

#[test]
fn unicode_and_space_paths() {
    let r = repo();
    let path = "dir with space/héllo 日本.txt";
    write(&r.dir, path, "x\n");
    let d = uncommitted(&r.dir);
    assert_eq!(file(&d, path).added, Some(1));
    assert!(d.patch.contains("+++ b/dir with space/héllo 日本.txt"), "{}", d.patch);
}

#[test]
fn rename_detected_with_renames_on_and_split_with_off() {
    let r = repo();
    sh(&r.dir, &["mv", "a.txt", "moved.txt"]);
    let base = head(&r.dir).unwrap().unwrap();
    let index = ScratchIndex::new(&r.dir).unwrap();
    index.stage_all(&r.dir).unwrap();

    let on = diff(&r.dir, Some(index.path()), &["--cached", base.as_str()], renames()).unwrap();
    assert_eq!(on.files.len(), 1);
    let m = &on.files[0];
    assert_eq!((m.status, m.old_path.as_deref(), m.path.as_str()), (FileStatus::Renamed, Some("a.txt"), "moved.txt"));
    assert_eq!((m.added, m.deleted), (Some(0), Some(0)));

    let off = diff(&r.dir, Some(index.path()), &["--cached", base.as_str()], DiffOpts { renames: false }).unwrap();
    assert_eq!(file(&off, "a.txt").status, FileStatus::Deleted);
    assert_eq!(file(&off, "moved.txt").status, FileStatus::Added);
}

#[test]
fn binary_file_has_no_counts() {
    let r = repo();
    std::fs::write(r.dir.join("img.bin"), [0u8, 1, 2, 0, 255, 0]).unwrap();
    let d = uncommitted(&r.dir);
    let b = file(&d, "img.bin");
    assert_eq!((b.status, b.added, b.deleted), (FileStatus::Added, None, None));
}

#[test]
fn index_lock_held_does_not_fail() {
    let r = repo();
    write(&r.dir, "a.txt", "changed\n");
    let lock = r.dir.join(".git").join("index.lock");
    std::fs::write(&lock, "held by another git").unwrap();
    let d = uncommitted(&r.dir);
    assert_eq!(d.files.len(), 1);
    assert!(log(&r.dir, 5).is_ok());
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), "held by another git");
}

#[test]
fn resolve_commit_rejects_dash_and_bad_rev() {
    let r = repo();
    assert!(resolve_commit(&r.dir, "--output=/tmp/x").is_err());
    assert!(resolve_commit(&r.dir, "-n").is_err());
    assert!(resolve_commit(&r.dir, "").is_err());
    assert!(resolve_commit(&r.dir, "no-such-branch").unwrap_err().contains("no-such-branch"));
    assert_eq!(resolve_commit(&r.dir, "main").unwrap(), head(&r.dir).unwrap().unwrap());
}

#[test]
fn repo_probe_and_branches() {
    let r = repo();
    assert!(repo_top(&r.dir).unwrap().is_some());
    let outside = std::env::temp_dir().join(format!("puppeteer-gitx-nogit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&outside).unwrap();
    assert_eq!(repo_top(&outside).unwrap(), None);
    let _ = std::fs::remove_dir_all(&outside);

    sh(&r.dir, &["branch", "topic"]);
    assert_eq!(branches(&r.dir).unwrap(), ["main", "topic"]);
    assert_eq!(current_branch(&r.dir).unwrap().as_deref(), Some("main"));
}

#[test]
fn default_base_prefers_origin_head_then_main_then_master() {
    let r = repo();
    assert_eq!(default_base(&r.dir).unwrap().as_deref(), Some("main"));
    sh(&r.dir, &["branch", "-m", "main", "master"]);
    assert_eq!(default_base(&r.dir).unwrap().as_deref(), Some("master"));
    sh(&r.dir, &["branch", "-m", "master", "trunk"]);
    assert_eq!(default_base(&r.dir).unwrap(), None);
    let sha = head(&r.dir).unwrap().unwrap();
    sh(&r.dir, &["update-ref", "refs/remotes/origin/trunk", sha.as_str()]);
    sh(&r.dir, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    assert_eq!(default_base(&r.dir).unwrap().as_deref(), Some("origin/trunk"));
}

#[test]
fn parse_numstat_z_reads_rename_and_binary() {
    let out = "3\t1\ta.txt\0-\t-\timg.png\x000\t0\t\0old name.txt\0new name.txt\0";
    assert_eq!(
        parse_numstat_z(out),
        vec![
            (Some(3), Some(1), "a.txt".to_string()),
            (None, None, "img.png".to_string()),
            (Some(0), Some(0), "new name.txt".to_string()),
        ]
    );
}

#[test]
fn parse_name_status_z_reads_every_status() {
    let out = "M\0a.txt\0R100\0old.txt\0new.txt\0C075\0src.rs\0copy.rs\0T\0link\0A\0n.txt\0D\0gone.txt\0U\0u.txt\0";
    let got = parse_name_status_z(out);
    assert_eq!(
        got,
        vec![
            (FileStatus::Modified, None, "a.txt".to_string()),
            (FileStatus::Renamed, Some("old.txt".to_string()), "new.txt".to_string()),
            (FileStatus::Copied, Some("src.rs".to_string()), "copy.rs".to_string()),
            (FileStatus::TypeChanged, None, "link".to_string()),
            (FileStatus::Added, None, "n.txt".to_string()),
            (FileStatus::Deleted, None, "gone.txt".to_string()),
            (FileStatus::Modified, None, "u.txt".to_string()),
        ]
    );
    let merged = merge_stats(got, vec![(Some(1), Some(2), "new.txt".to_string())]);
    assert_eq!(merged[1].added, Some(1));
    assert_eq!(merged[0].added, None);
}

#[test]
fn parse_log_keeps_tabs_in_subject() {
    let out = "abc\x1fa\x1fJo Doe\x1f1700000000\x1fFix:\tthe thing\0\ndef\x1fd\x1fX\x1f1\x1fsecond\0";
    let commits = parse_log(out);
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].subject, "Fix:\tthe thing");
    assert_eq!((commits[0].author.as_str(), commits[0].time), ("Jo Doe", 1_700_000_000));
    assert_eq!((commits[1].sha.as_str(), commits[1].subject.as_str()), ("def", "second"));
}

#[test]
fn parse_refs_drops_remote_head() {
    let out = "refs/heads/main\nrefs/remotes/origin/HEAD\nrefs/remotes/origin/main\n";
    assert_eq!(parse_refs(out), ["main", "origin/main"]);
}

#[test]
fn scratch_index_copies_the_real_index_from_a_sub_folder() {
    let r = repo();
    write(&r.dir, "sub/s.txt", "s\n");
    commit_all(&r.dir, "sub");
    let sub = r.dir.join("sub");
    let index = ScratchIndex::new(&sub).unwrap();
    // `--git-path` is relative to the folder git ran in: joined, it still finds the real index.
    assert_eq!(std::fs::read(index.path()).unwrap(), std::fs::read(r.dir.join(".git").join("index")).unwrap());
    write(&r.dir, "sub/s.txt", "s\nt\n");
    let d = uncommitted(&sub);
    assert_eq!(file(&d, "sub/s.txt").added, Some(1));
}

#[test]
fn a_passed_deadline_stops_git_and_is_lifted_after() {
    let r = repo();
    let got = with_deadline(Instant::now(), || run(&r.dir, None, ["status", "--porcelain"]));
    assert_eq!(got.unwrap_err(), TIMED_OUT);
    assert!(run(&r.dir, None, ["status", "--porcelain"]).is_ok(), "the deadline must not outlive with_deadline");
}

#[test]
fn a_timeout_is_an_error_not_none() {
    let r = repo();
    let now = Instant::now();
    assert_eq!(with_deadline(now, || repo_top(&r.dir)).unwrap_err(), TIMED_OUT);
    assert_eq!(with_deadline(now, || head(&r.dir)).unwrap_err(), TIMED_OUT);
    assert_eq!(with_deadline(now, || current_branch(&r.dir)).unwrap_err(), TIMED_OUT);
    assert_eq!(with_deadline(now, || default_base(&r.dir)).unwrap_err(), TIMED_OUT);
    assert_eq!(with_deadline(now, || resolve_commit(&r.dir, "main")).unwrap_err(), TIMED_OUT);
    assert_eq!(with_deadline(now, || log(&r.dir, 5)).unwrap_err(), TIMED_OUT);
}

#[test]
fn a_panic_inside_with_deadline_still_lifts_it() {
    let r = repo();
    let caught = std::panic::catch_unwind(|| with_deadline(Instant::now(), || -> u8 { panic!("boom") }));
    assert!(caught.is_err());
    assert!(run(&r.dir, None, ["status", "--porcelain"]).is_ok(), "a stale deadline outlived the panic");
}
