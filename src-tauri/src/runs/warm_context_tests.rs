use super::*;
use std::fs;
use std::time::{Duration, SystemTime};

/// A project `cwd` and a config dir in a fresh temp dir, removed on drop.
struct Tree {
    root: PathBuf,
    cwd: PathBuf,
    config: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-warm-context-{}", uuid::Uuid::new_v4()));
        let (cwd, config) = (root.join("proj"), root.join("config"));
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(&config).unwrap();
        Tree { root, cwd, config }
    }

    fn fp(&self) -> Option<u64> {
        context_fingerprint(&self.cwd, Some(&self.config))
    }

    /// `<config>/projects/<slug of cwd>`, where the CLI keeps transcripts and memory.
    fn project_store(&self) -> PathBuf {
        let slug = crate::commands::sessions::encode_project_dir(&self.cwd.to_string_lossy());
        self.config.join("projects").join(slug)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
}

/// A directory link (a Library-linked skill). False where this machine can't
/// make one (Windows without the symlink privilege): the caller skips.
fn link_dir(target: &Path, link: &Path) -> bool {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(target, link);
    made.map_err(|e| eprintln!("no directory link here ({e}): skipped")).is_ok()
}

#[test]
fn unchanged_files_give_the_same_fingerprint() {
    let t = Tree::new();
    write(&t.cwd.join("CLAUDE.md"), "project");
    write(&t.cwd.join(".claude").join("rules").join("r.md"), "rule");
    write(&t.config.join("skills").join("s").join("SKILL.md"), "skill");
    write(&t.project_store().join("memory").join("MEMORY.md"), "memory");
    let first = t.fp();
    assert!(first.is_some());
    assert_eq!(first, t.fp());
}

#[test]
fn a_missing_project_and_config_dir_still_fingerprint() {
    let t = Tree::new();
    let gone = t.root.join("gone");
    assert!(context_fingerprint(&gone, Some(&gone.join("config"))).is_some());
    assert_eq!(context_fingerprint(&gone, None), context_fingerprint(&gone, None));
}

#[test]
fn a_parent_claude_md_changes_it() {
    let t = Tree::new();
    let base = t.fp();
    write(&t.root.join("CLAUDE.md"), "a");
    let created = t.fp();
    assert_ne!(base, created, "created");
    write(&t.root.join("CLAUDE.md"), "abc");
    assert_ne!(created, t.fp(), "edited");
}

#[test]
fn a_new_skill_file_changes_it() {
    let t = Tree::new();
    write(&t.cwd.join(".claude").join("skills").join("x").join("SKILL.md"), "skill");
    let base = t.fp();
    write(&t.cwd.join(".claude").join("skills").join("x").join("ref.md"), "ref");
    assert_ne!(base, t.fp());
}

#[test]
fn the_config_dir_counts_and_none_skips_it() {
    let t = Tree::new();
    let without = context_fingerprint(&t.cwd, None);
    let base = t.fp();
    write(&t.config.join("rules").join("r.md"), "rule");
    let with_rule = t.fp();
    assert_ne!(base, with_rule, "rule");
    write(&t.config.join("settings.json"), "{}");
    assert_ne!(with_rule, t.fp(), "settings");
    assert_eq!(without, context_fingerprint(&t.cwd, None), "no config dir, not read");
}

#[test]
fn memory_counts_and_transcripts_do_not() {
    let t = Tree::new();
    let memory = t.project_store().join("memory").join("MEMORY.md");
    write(&memory, "one");
    let base = t.fp();
    write(&t.project_store().join("session.jsonl"), "{}");
    assert_eq!(base, t.fp(), "a transcript beside the memory");
    write(&memory, "one and two");
    assert_ne!(base, t.fp(), "memory edited");
}

#[test]
fn a_long_cwd_hashes_the_memory_of_the_folder_the_cli_cut() {
    let t = Tree::new();
    // Its folder name is over 200, so the CLI keeps it as `<first 200>-<hash>`.
    let cwd = t.root.join("x".repeat(210));
    let head = crate::commands::claude_project_dir::encode_project_dir(&cwd.to_string_lossy())[..200].to_string();
    let memory = t.config.join("projects").join(format!("{head}-abc")).join("memory").join("MEMORY.md");
    write(&memory, "one");
    let base = context_fingerprint(&cwd, Some(&t.config));
    write(&memory, "two, longer");
    assert_ne!(base, context_fingerprint(&cwd, Some(&t.config)), "memory edited");
}

#[test]
fn a_cut_folder_without_memory_keeps_the_fingerprint() {
    let t = Tree::new();
    let cwd = t.root.join("x".repeat(210));
    let head = crate::commands::claude_project_dir::encode_project_dir(&cwd.to_string_lossy())[..200].to_string();
    let base = context_fingerprint(&cwd, Some(&t.config));
    // The CLI makes the cut folder in the first turn; no memory there yet.
    fs::create_dir_all(t.config.join("projects").join(format!("{head}-abc"))).unwrap();
    assert_eq!(base, context_fingerprint(&cwd, Some(&t.config)), "nothing the CLI reads changed");
}

#[test]
fn an_mtime_alone_changes_it() {
    let t = Tree::new();
    let rule = t.cwd.join(".claude").join("rules").join("r.md");
    write(&rule, "same");
    set_mtime(&rule, 1_000);
    let base = t.fp();
    set_mtime(&rule, 1_000);
    assert_eq!(base, t.fp(), "same size, same mtime");
    set_mtime(&rule, 2_000);
    let new_mtime = t.fp();
    assert_ne!(base, new_mtime, "same size, new mtime");
    write(&rule, "longer");
    set_mtime(&rule, 2_000);
    assert_ne!(new_mtime, t.fp(), "same mtime, new size");
}

#[test]
fn too_many_entries_has_no_fingerprint() {
    let t = Tree::new();
    let rules = t.cwd.join(".claude").join("rules");
    write(&rules.join("a.md"), "a");
    write(&rules.join("b.md"), "b");
    // `rules`, `a.md`, `b.md`.
    assert!(fingerprint_within(&t.cwd, None, 3).is_some(), "at the limit");
    assert_eq!(fingerprint_within(&t.cwd, None, 2), None, "over it");
}

#[test]
fn entry_order_does_not_matter() {
    let t = Tree::new();
    let skill = t.cwd.join(".claude").join("skills").join("s");
    let mut seen = Vec::new();
    for order in [["b.md", "a.md", "c.md"], ["c.md", "a.md", "b.md"]] {
        let _ = fs::remove_dir_all(&skill);
        for name in order {
            write(&skill.join(name), name);
            set_mtime(&skill.join(name), 1_000);
        }
        seen.push(t.fp());
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn a_linked_skill_is_followed_and_a_loop_ends() {
    let t = Tree::new();
    let library = t.root.join("library").join("s");
    write(&library.join("SKILL.md"), "skill");
    let skills = t.cwd.join(".claude").join("skills");
    if !link_dir(&library, &skills.join("s")) || !link_dir(&t.cwd.join(".claude"), &skills.join("loop")) {
        return;
    }
    let base = t.fp();
    assert!(base.is_some());
    write(&library.join("SKILL.md"), "skill, edited in the library");
    assert_ne!(base, t.fp(), "the link's target changed");
    // skills, loop, loop/skills (walked already), s, s/SKILL.md: each tree once.
    assert!(fingerprint_within(&t.cwd, None, 8).is_some());
}

#[test]
fn the_listing_is_sorted_and_leaves_hidden_entries_out() {
    let dir = Path::new("d");
    let reversed = ["c.md", ".trash", "b.md", ".DS_Store", "a.md"].map(|n| dir.join(n));
    assert_eq!(listing(reversed.into_iter()), ["a.md", "b.md", "c.md"].map(|n| dir.join(n)).to_vec());
}

#[test]
fn a_large_hidden_folder_does_not_use_up_the_budget() {
    let t = Tree::new();
    write(&t.config.join("skills").join("s").join("SKILL.md"), "skill");
    let trash = t.config.join("skills").join(".trash");
    fs::create_dir_all(&trash).unwrap();
    for i in 0..=MAX_ENTRIES {
        fs::write(trash.join(format!("{i}.md")), "x").unwrap();
    }
    let base = t.fp();
    assert!(base.is_some(), "more than {MAX_ENTRIES} entries, all hidden");
    write(&t.config.join("skills").join(".DS_Store"), "finder");
    assert_eq!(base, t.fp(), "a hidden file is not an instruction file");
}

#[test]
fn a_dangling_link_differs_from_nothing() {
    let t = Tree::new();
    fs::create_dir_all(t.cwd.join(".claude")).unwrap();
    // The same path missing, then a link to nothing: only the marker differs.
    let base = t.fp();
    if !link_dir(&t.root.join("missing"), &t.cwd.join(".claude").join("rules")) {
        return;
    }
    let dangling = t.fp();
    assert!(dangling.is_some());
    assert_ne!(base, dangling);
    assert_eq!(dangling, t.fp(), "stable");
}

#[tokio::test]
async fn context_of_walks_the_account_dir() {
    let t = Tree::new();
    write(&t.config.join("rules").join("r.md"), "rule");
    let cwd = t.cwd.to_string_lossy().into_owned();
    let account = t.config.to_string_lossy().into_owned();
    assert_eq!(context_of(&cwd, Some(&account)).await, t.fp(), "the account's dir");
    assert_eq!(context_of(&cwd, Some(&format!(" {account} "))).await, t.fp(), "trimmed");
}

/// Paths only: the global dir is never walked here, so the developer's real
/// config dir changing mid-test can't fail it.
#[test]
fn the_config_dir_is_the_accounts_or_else_the_global_one() {
    let account = std::env::temp_dir().join("puppeteer-warm-context-account");
    let text = account.to_string_lossy().into_owned();
    assert_eq!(config_dir_for(Some(&text)), Some(account.clone()), "the account's dir");
    assert_eq!(config_dir_for(Some(&format!(" {text} "))), Some(account), "trimmed");
    let global = crate::commands::claude_accounts::global_claude_dir();
    assert_eq!(config_dir_for(Some("  ")), global, "blank: the global dir");
    assert_eq!(config_dir_for(None), global, "no account: the global dir");
}

#[tokio::test]
async fn context_for_key_is_none_when_the_key_is_never_reused() {
    let t = Tree::new();
    let db = crate::runs::stdin_writer::queued_tests::run_db("wc-gate").await;
    let (cwd, account) = (t.cwd.to_string_lossy().into_owned(), t.config.to_string_lossy().into_owned());
    assert_eq!(context_for_key(&db, false, &cwd, Some(&account)).await, None, "not interactive");
    if crate::runs::warm_idle::enabled(&db).await {
        assert_eq!(context_for_key(&db, true, &cwd, Some(&account)).await, t.fp(), "reusable");
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, '0')")
        .bind(crate::runs::warm_idle::SETTING)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(context_for_key(&db, true, &cwd, Some(&account)).await, None, "keep-warm off");
}

/// Every Claude spawn that records a warm key computes its context: a key
/// left at `None` would never be reused, with nothing to show why.
#[test]
fn every_warm_key_gets_its_context() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&src, &mut files);
    let mut matched = 0;
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("warm_idle") || name.starts_with("warm_context") || name.ends_with("tests.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        if text.contains("warm_idle::record_spawn(") {
            matched += 1;
            assert!(text.contains("warm_context::context_for_key("), "{} records a key without its context", path.display());
        }
    }
    assert_eq!(matched, 2, "the start and the resume");
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}
