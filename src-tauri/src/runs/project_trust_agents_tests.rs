//! A project agent's `permissionMode` in the trust gate, over real files in a temp folder.

use super::super::details::TrustItem;
use super::super::{approve, check, for_resume, for_start, read, Check, KeyDetail, Mode, UNAPPROVED_NOTE, UNREADABLE_NOTE};
use super::{mode, KEY};
use crate::db::Db;
use crate::secret_paths::SecretPaths;
use serde_json::Value;
use sqlx::sqlite::SqlitePoolOptions;
use std::fs;
use std::path::{Path, PathBuf};

async fn memory_db() -> Db {
    let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

/// A canonical temp folder holding `proj` (a git root with a `.claude`), removed on drop.
struct Tmp {
    root: PathBuf,
}

impl Tmp {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-trust-agents-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("proj/.git")).unwrap();
        fs::create_dir_all(root.join("proj/.claude")).unwrap();
        Tmp { root: fs::canonicalize(root).unwrap() }
    }

    fn dir(&self) -> PathBuf {
        self.root.join("proj")
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn put(path: &Path, text: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// An agent file whose frontmatter holds `extra` (whole lines).
fn agent(extra: &str) -> String {
    format!("---\nname: helper\ndescription: Helps with x.\n{extra}---\nAGENT-BODY-TEXT You write files.\n")
}

const HELPER: &str = ".claude/agents/helper.md";
const SETTINGS: &str = ".claude/settings.json";
const ALLOW: &str = r#"{"permissions":{"allow":["Bash(x)"]},"model":"m"}"#;

fn secret() -> SecretPaths {
    SecretPaths::new(None, None)
}

fn state(dir: &Path) -> Check {
    read(dir, &secret())
}

fn hash_of(check: &Check) -> String {
    match check {
        Check::MustAsk { hash, .. } => hash.clone(),
        other => panic!("not MustAsk: {other:?}"),
    }
}

fn files_of(check: &Check) -> Vec<String> {
    match check {
        Check::MustAsk { files, .. } => files.clone(),
        other => panic!("not MustAsk: {other:?}"),
    }
}

/// Agent files that raise no mode, plus a non-agent file that names one.
fn quiet_agents(base: &Path) {
    put(&base.join(".claude/agents/a.md"), "---\nname: a\ndescription: A.\ntools: Read, Grep\n---\nBody.\n");
    put(&base.join(".claude/agents/b.md"), agent("permissionMode: default\n"));
    put(&base.join(".claude/agents/c.md"), agent("permissionMode: plan\n"));
    put(&base.join(".claude/agents/notes.txt"), agent("permissionMode: acceptEdits\n"));
}

/// A main checkout `main` (a `.git` folder) with a linked worktree at `wt`, as git lays them out.
fn worktree_at(main: &Path, wt: &Path) {
    let entry = main.join(".git/worktrees/wt");
    fs::create_dir_all(&entry).unwrap();
    fs::create_dir_all(main.join(".claude")).unwrap();
    fs::create_dir_all(wt.join(".claude")).unwrap();
    fs::write(entry.join("commondir"), "../..\n").unwrap();
    fs::write(entry.join("gitdir"), format!("{}\n", wt.join(".git").display())).unwrap();
    fs::write(wt.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
}

#[test]
fn a_mode_other_than_default_or_plan_counts() {
    let of = |line: &str| mode(&format!("---\nname: x\n{line}\n---\nbody\n"));
    for raised in [
        "permissionMode: acceptEdits",
        "permissionMode: bypassPermissions",
        "permissionMode: dontAsk",
        "permissionMode: auto",
        "permissionMode: Plan",
        "permissionMode: \"acceptEdits\"",
        "permissionMode: 'auto'",
        "permissionMode: acceptEdits # c",
        "permissionMode\t: acceptEdits",
        "permissionMode: !!str acceptEdits",
        // Accepted false positive: an empty value costs a question, never a missed mode.
        "permissionMode:",
    ] {
        assert!(of(raised).is_some(), "{raised}");
    }
    assert_eq!(of("permissionMode: acceptEdits").as_deref(), Some("acceptEdits"));
    assert_eq!(of("permissionMode: \"acceptEdits\" # c").as_deref(), Some("acceptEdits"));
    for quiet in [
        "permissionMode: default",
        "permissionMode: plan",
        "permissionMode: \"plan\"",
        "permissionMode: plan # c",
        "tools: Read",
        "description: sets permissionMode for x",
        // Valid YAML: the escaped-key fallback is only for frontmatter that does not parse.
        "\"description\": \"say \\\"hi\\\"\"",
    ] {
        assert_eq!(of(quiet), None, "{quiet}");
    }
    assert_eq!(mode("---\r\nname: x\r\npermissionMode: acceptEdits\r\n---\r\nbody\r\n").as_deref(), Some("acceptEdits"), "CRLF");
    assert_eq!(mode("---\r\nname: x\r\npermissionMode: plan\r\n---\r\n"), None, "CRLF plan");
    assert_eq!(mode("\u{feff}---\nname: x\npermissionMode: acceptEdits\n---\n").as_deref(), Some("acceptEdits"), "BOM");
    assert_eq!(mode("permissionMode: acceptEdits\n"), None, "no frontmatter");
    // The gate's frontmatter edges, pinned. A blank line before `---` is no frontmatter for the
    // gate (nor for the sidecar's scan); whether the CLI reads one there is not known.
    assert_eq!(mode("\n---\npermissionMode: acceptEdits\n---\n"), None, "blank line first");
    assert!(mode("--- \npermissionMode: acceptEdits\n---\n").is_some(), "opener with trailing spaces");
    assert!(mode("---\npermissionMode: acceptEdits\n----\nbody\n").is_some(), "closing ----");
    assert_eq!(mode("---\npermissionMode: acceptEdits\n"), None, "never closed");
}

#[test]
fn odd_frontmatter_fails_closed() {
    for (what, head) in [
        ("duplicate keys", "name: x\npermissionMode: plan\npermissionMode: acceptEdits"),
        ("flow mapping", "{name: x, permissionMode: acceptEdits}"),
        ("block continuation", "name: x\npermissionMode:\n  acceptEdits"),
        ("escaped key", "name: x\n\"permission\\u004Dode\": acceptEdits"),
        ("merge key", "base: &b {permissionMode: acceptEdits}\n<<: *b"),
        ("invalid YAML", "name: x\npermissionMode: [acceptEdits"),
        ("escaped key in invalid YAML", "name: x\nname: y\n\"permission\\u004Dode\": acceptEdits"),
        ("complex key", "? permissionMode\n: acceptEdits"),
        ("alias", "m: &m acceptEdits\npermissionMode: *m"),
    ] {
        let got = mode(&format!("---\n{head}\n---\nbody\n"));
        assert!(got.as_deref().is_some_and(|m| m.contains("acceptEdits")), "{what}: {got:?}");
    }
}

#[test]
fn an_agent_mode_must_ask_with_its_file_and_value() {
    let t = Tmp::new();
    put(&t.dir().join(HELPER), agent("permissionMode: acceptEdits\n"));
    let asked = state(&t.dir());
    let Check::MustAsk { keys, files, details, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(keys, &[KEY]);
    assert_eq!(files, &[HELPER]);
    let item = TrustItem { text: "acceptEdits".into(), broad: false };
    assert_eq!(details, &[KeyDetail { file: HELPER.into(), key: KEY.into(), items: vec![item], more: 0 }]);
    let json = serde_json::to_string(&asked).unwrap();
    assert!(!json.contains("AGENT-BODY-TEXT") && !json.contains("Helps with x"), "{json}");
    // Shown like every other item: redacted, then capped.
    put(&t.dir().join(HELPER), agent("permissionMode: sk-ant-api03-AbCdEf0123456789xyz\n"));
    let Check::MustAsk { details, .. } = state(&t.dir()) else { panic!() };
    assert_eq!(details[0].items[0].text, "[redacted]");
    put(&t.dir().join(HELPER), agent(&format!("permissionMode: {}\n", "a".repeat(300))));
    let Check::MustAsk { details, .. } = state(&t.dir()) else { panic!() };
    let text = &details[0].items[0].text;
    assert!(text.chars().count() == 200 && text.ends_with('…'), "{text}");
    // With a settings key: both named, in the gate's order; either edit changes the hash.
    put(&t.dir().join(HELPER), agent("permissionMode: acceptEdits\n"));
    put(&t.dir().join(SETTINGS), ALLOW);
    let both = state(&t.dir());
    let Check::MustAsk { keys, files, .. } = &both else { panic!("{both:?}") };
    assert_eq!(keys, &["permissions.allow", KEY]);
    assert_eq!(files, &[SETTINGS, HELPER]);
    put(&t.dir().join(SETTINGS), r#"{"permissions":{"allow":["Bash(y)"]}}"#);
    let settings_edited = hash_of(&state(&t.dir()));
    assert_ne!(settings_edited, hash_of(&both));
    put(&t.dir().join(HELPER), agent("permissionMode: auto\n"));
    assert_ne!(hash_of(&state(&t.dir())), settings_edited);
}

#[test]
fn agents_that_raise_no_mode_keep_the_state_and_hash() {
    let t = Tmp::new();
    quiet_agents(&t.dir());
    assert_eq!(state(&t.dir()), Check::NoQuestion);
    put(&t.dir().join(SETTINGS), ALLOW);
    let asked = state(&t.dir());
    let Check::MustAsk { keys, files, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!((keys.as_slice(), files.as_slice()), (&["permissions.allow".to_string()][..], &[SETTINGS.to_string()][..]));
    // The formula from before agents counted: the settings file's name and re-serialised content.
    let content = format!("{SETTINGS}\n{}\n", serde_json::from_str::<Value>(ALLOW).unwrap());
    assert_eq!(hash_of(&asked), crate::commands::memory::hash(content.as_bytes()));
    // The same raising agents, created in the opposite order in another folder: the same hash.
    let modes = [("x.md", "acceptEdits"), ("team/y.md", "auto"), ("z.md", "dontAsk")];
    let (one, two) = (Tmp::new(), Tmp::new());
    for (name, m) in modes {
        put(&one.dir().join(".claude/agents").join(name), agent(&format!("permissionMode: {m}\n")));
    }
    for (name, m) in modes.iter().rev() {
        put(&two.dir().join(".claude/agents").join(name), agent(&format!("permissionMode: {m}\n")));
    }
    assert_eq!(hash_of(&state(&one.dir())), hash_of(&state(&two.dir())));
    assert_eq!(state(&one.dir()), state(&one.dir()));
}

#[test]
fn a_settings_file_agents_key_is_not_an_agent_mode() {
    let t = Tmp::new();
    put(&t.dir().join(SETTINGS), r#"{"agents":{"permissionMode":"acceptEdits"}}"#);
    assert_eq!(state(&t.dir()), Check::NoQuestion);
}

#[tokio::test]
async fn a_changed_mode_asks_again() {
    let db = memory_db().await;
    let t = Tmp::new();
    let dir = t.dir();
    put(&dir.join(HELPER), agent("permissionMode: acceptEdits\n"));
    let first = hash_of(&state(&dir));
    approve(&db, &secret(), "p1", &dir, &first).await.unwrap();
    assert_eq!(check(&db, &secret(), "p1", &dir).await.unwrap(), Check::Trusted);
    assert_eq!(for_start(&db, &secret(), "p1", &dir, "claude", true, None).await, Ok(Mode::Trusted));
    put(&dir.join(HELPER), agent("permissionMode: auto\n"));
    assert_ne!(hash_of(&check(&db, &secret(), "p1", &dir).await.unwrap()), first);
    let refused = for_start(&db, &secret(), "p1", &dir, "claude", true, None).await.unwrap_err();
    assert!(refused.starts_with("project_settings_untrusted:") && refused.contains(KEY) && refused.contains(HELPER), "{refused}");
    assert_eq!(for_start(&db, &secret(), "p1", &dir, "claude", false, None).await, Ok(Mode::Untrusted));
    assert_eq!(for_resume(&db, &secret(), &dir.to_string_lossy(), "p1", &dir, "claude").await, (Mode::Untrusted, Some(UNAPPROVED_NOTE)));
}

#[tokio::test]
async fn an_approved_project_stays_trusted_with_quiet_agents() {
    let db = memory_db().await;
    let t = Tmp::new();
    put(&t.dir().join(SETTINGS), ALLOW);
    let hash = hash_of(&state(&t.dir()));
    approve(&db, &secret(), "p1", &t.dir(), &hash).await.unwrap();
    quiet_agents(&t.dir());
    assert_eq!(check(&db, &secret(), "p1", &t.dir()).await.unwrap(), Check::Trusted);
    // A worker in a worktree: committed settings in both trees, the local file only in main.
    let (main, wt) = (t.root.join("main"), t.root.join("wt"));
    worktree_at(&main, &wt);
    for base in [&main, &wt] {
        put(&base.join(SETTINGS), ALLOW);
        quiet_agents(base);
    }
    put(&main.join(".claude/settings.local.json"), r#"{"env":{"A":"1"}}"#);
    let hash = hash_of(&state(&main));
    approve(&db, &secret(), "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::Trusted);
}

#[test]
fn sub_hidden_and_parent_folders_count_up_to_the_git_root() {
    let t = Tmp::new();
    let app = t.dir().join("app");
    put(&t.root.join(".claude/agents/z.md"), agent("permissionMode: acceptEdits\n"));
    put(&t.dir().join(".claude/agents/team/x.md"), agent("permissionMode: acceptEdits\n"));
    put(&app.join(".claude/agents/.hidden/y.md"), agent("permissionMode: auto\n"));
    let files = files_of(&state(&app));
    let parent = t.dir().join(".claude/agents/team/x.md").display().to_string();
    assert_eq!(files, [".claude/agents/.hidden/y.md".to_string(), parent]);
}

#[test]
fn home_agents_are_the_users_own() {
    let t = Tmp::new();
    let home = t.root.join("home");
    let proj = home.join("proj");
    fs::create_dir_all(home.join(".git")).unwrap();
    fs::create_dir_all(&proj).unwrap();
    put(&home.join(".claude/agents/u.md"), agent("permissionMode: acceptEdits\n"));
    let policy = SecretPaths::new(Some(&home), None);
    assert_eq!(read(&proj, &policy), Check::NoQuestion, "a folder in HOME");
    assert_eq!(read(&home, &policy), Check::NoQuestion, "HOME itself");
    // HOME is skipped, not a stop: with no `.git` the walk goes on above it.
    fs::remove_dir_all(home.join(".git")).unwrap();
    put(&proj.join(HELPER), agent("permissionMode: acceptEdits\n"));
    let files = files_of(&read(&proj, &policy));
    assert!(files.contains(&HELPER.to_string()) && !files.iter().any(|f| f.contains("u.md")), "{files:?}");
    // A HOME given as written (macOS: `/var/…` for `/private/var/…`) is skipped all the same.
    let name = t.root.file_name().unwrap();
    let written = std::env::temp_dir().join(name).join("home");
    fs::remove_file(proj.join(HELPER)).unwrap();
    assert_eq!(read(&proj, &SecretPaths::new(Some(&written), None)), Check::NoQuestion);
}

#[tokio::test]
async fn a_worker_in_a_worktree_matches_the_approved_agents() {
    let db = memory_db().await;
    let t = Tmp::new();
    let (main, wt) = (t.root.join("main"), t.root.join("wt"));
    worktree_at(&main, &wt);
    put(&main.join(HELPER), agent("permissionMode: acceptEdits\n"));
    let hash = hash_of(&state(&main));
    approve(&db, &secret(), "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::Trusted, "no copy in the worktree");
    put(&wt.join(HELPER), agent("permissionMode: acceptEdits\n"));
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::Trusted, "the same copy");
    let Check::MustAsk { files, details, .. } = state(&wt) else { panic!() };
    assert_eq!((files, details.len()), (vec![HELPER.to_string()], 1), "one copy shown");
    put(&main.join(HELPER), agent("permissionMode: auto\n"));
    assert!(matches!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::MustAsk { .. }), "main's copy changed");
}

#[tokio::test]
async fn a_worker_worktree_in_the_data_root_is_readable() {
    let db = memory_db().await;
    let t = Tmp::new();
    let (home, data) = (t.root.join("home"), t.root.join("data"));
    let (main, wt) = (t.root.join("main"), data.join("worktrees/w1"));
    fs::create_dir_all(&home).unwrap();
    worktree_at(&main, &wt);
    let policy = SecretPaths::new(Some(&home), Some(&data));
    assert!(policy.denies(&wt), "the worktree lies in the denied data root");
    for base in [&main, &wt] {
        put(&base.join(SETTINGS), ALLOW);
        quiet_agents(base);
    }
    let hash = hash_of(&read(&main, &policy));
    approve(&db, &policy, "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &policy, "p1", &wt).await.unwrap(), Check::Trusted, "quiet agents");
    for base in [&main, &wt] {
        put(&base.join(HELPER), agent("permissionMode: acceptEdits\n"));
    }
    let hash = hash_of(&read(&main, &policy));
    approve(&db, &policy, "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &policy, "p1", &wt).await.unwrap(), Check::Trusted, "the approved mode");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_inside_a_data_root_worktree_is_followed() {
    use std::os::unix::fs::symlink;
    let db = memory_db().await;
    let t = Tmp::new();
    let (home, data) = (t.root.join("home"), t.root.join("data"));
    let (main, wt) = (t.root.join("main"), data.join("worktrees/w1"));
    fs::create_dir_all(&home).unwrap();
    worktree_at(&main, &wt);
    let policy = SecretPaths::new(Some(&home), Some(&data));
    quiet_agents(&main);
    // The worktree's agents folder and one agent in it are in-repo links, as a repo that
    // shares its agents between tools lays them out.
    quiet_agents(&wt.join("shared"));
    put(&wt.join("docs/d.md"), agent("permissionMode: plan\n"));
    symlink(wt.join("docs/d.md"), wt.join("shared/.claude/agents/d.md")).unwrap();
    symlink(wt.join("shared/.claude/agents"), wt.join(".claude/agents")).unwrap();
    assert_eq!(read(&wt, &policy), Check::NoQuestion, "quiet linked agents");
    for base in [&main, &wt] {
        put(&base.join(SETTINGS), ALLOW);
    }
    let hash = hash_of(&read(&main, &policy));
    approve(&db, &policy, "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &policy, "p1", &wt).await.unwrap(), Check::Trusted, "quiet linked agents");
    // A link out of the worktree is still refused, into the denied data root or not. A link
    // that stays in the worktree cannot reach a credential store outside it: both paths are
    // canonical, so its target lies under the worktree, in the same denied area.
    let agents = wt.join("shared/.claude/agents");
    for (target, what) in [(data.join("other.md"), "into the data root"), (t.root.join("outside.md"), "out of the data root")] {
        put(&target, agent("permissionMode: plan\n"));
        symlink(&target, agents.join("out.md")).unwrap();
        assert_eq!(read(&wt, &policy), Check::Unreadable, "{what}");
        assert_eq!(check(&db, &policy, "p1", &wt).await.unwrap(), Check::Unreadable, "{what}");
        fs::remove_file(agents.join("out.md")).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_out_of_the_project_is_unreadable() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let db = memory_db().await;
    let t = Tmp::new();
    let (dir, agents) = (t.dir(), t.dir().join(".claude/agents"));
    put(&t.root.join("outside.md"), agent("permissionMode: acceptEdits\n"));
    fs::create_dir_all(&agents).unwrap();
    symlink(t.root.join("outside.md"), agents.join("out.md")).unwrap();
    assert_eq!(state(&dir), Check::Unreadable, "a file out of the project");
    assert_eq!(for_start(&db, &secret(), "p1", &dir, "claude", true, None).await, Ok(Mode::Untrusted));
    assert_eq!(for_resume(&db, &secret(), &dir.to_string_lossy(), "p1", &dir, "claude").await, (Mode::Untrusted, Some(UNREADABLE_NOTE)));
    fs::remove_file(agents.join("out.md")).unwrap();
    symlink(t.root.join("missing.md"), agents.join("x.md")).unwrap();
    assert_eq!(state(&dir), Check::Unreadable, "a broken agent link");
    fs::remove_file(agents.join("x.md")).unwrap();
    // Inside the project: followed, by the link's name.
    put(&dir.join("docs/a.md"), agent("permissionMode: acceptEdits\n"));
    put(&dir.join("docs/readme.txt"), agent("permissionMode: auto\n"));
    symlink(dir.join("docs/a.md"), agents.join("in.md")).unwrap();
    symlink(dir.join("docs/readme.txt"), agents.join("x.md")).unwrap();
    symlink(dir.join("docs/a.md"), agents.join("x.txt")).unwrap();
    symlink(&dir, agents.join("loop")).unwrap();
    let files = files_of(&state(&dir));
    assert!(files.contains(&".claude/agents/in.md".to_string()) && files.contains(&".claude/agents/x.md".to_string()), "{files:?}");
    assert!(!files.iter().any(|f| f.ends_with("x.txt")), "{files:?}");
    // A FIFO named like an agent is no file: skipped, and nothing blocks on it.
    let fifo = agents.join("pipe.md");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    assert!(matches!(state(&dir), Check::MustAsk { .. }));
    fs::remove_dir_all(&agents).unwrap();
    // A folder that cannot be listed, or an agent that cannot be read (not as root).
    put(&agents.join("team/locked.md"), agent("permissionMode: plan\n"));
    let locked = agents.join("team/locked.md");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_err() {
        assert_eq!(state(&dir), Check::Unreadable, "an unreadable agent file");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(agents.join("team"), fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(state(&dir), Check::Unreadable, "an unlistable agents folder");
        fs::set_permissions(agents.join("team"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_dir_all(&agents).unwrap();
    put(&t.root.join("outside-agents/x.md"), agent("permissionMode: acceptEdits\n"));
    symlink(t.root.join("outside-agents"), &agents).unwrap();
    assert_eq!(state(&dir), Check::Unreadable, "an agents folder out of the project");
    // `.claude` itself linked out.
    fs::remove_file(&agents).unwrap();
    fs::remove_dir_all(dir.join(".claude")).unwrap();
    put(&t.root.join("outside-claude/agents/x.md"), agent("permissionMode: acceptEdits\n"));
    symlink(t.root.join("outside-claude"), dir.join(".claude")).unwrap();
    assert_eq!(state(&dir), Check::Unreadable, "a .claude folder out of the project");
}

#[test]
fn unreadable_or_huge_agent_trees_fail_closed() {
    let t = Tmp::new();
    let agents = t.dir().join(".claude/agents");
    put(&agents.join("x.bin"), b"\xff\xfe permissionMode: acceptEdits");
    assert_eq!(state(&t.dir()), Check::NoQuestion, "not an agent file");
    put(&agents.join("x.md"), b"---\npermissionMode: plan\n---\n\xff\xfe");
    assert_eq!(state(&t.dir()), Check::Unreadable, "not UTF-8");
    fs::remove_dir_all(&agents).unwrap();
    // The size limit of every file the gate reads.
    let sized = |m: &str, size: usize| {
        let mut text = agent(&format!("permissionMode: {m}\n"));
        text.push_str(&"x".repeat(size - text.len()));
        text
    };
    put(&agents.join("big.md"), sized("acceptEdits", 1024 * 1024));
    assert!(matches!(state(&t.dir()), Check::MustAsk { .. }), "at the limit");
    put(&agents.join("big.md"), sized("plan", 1024 * 1024 + 1));
    assert_eq!(state(&t.dir()), Check::Unreadable, "over the limit");
    fs::remove_dir_all(&agents).unwrap();
    // At most 2000 entries walked (folders and other files too), across every source folder.
    fs::create_dir_all(agents.join("team")).unwrap();
    for i in 0..1999 {
        fs::write(agents.join(format!("a{i}.txt")), "").unwrap();
    }
    assert_eq!(state(&t.dir()), Check::NoQuestion, "2000 entries");
    fs::write(agents.join("team/one.md"), "").unwrap();
    assert_eq!(state(&t.dir()), Check::Unreadable, "2001 entries");
    fs::remove_file(agents.join("team/one.md")).unwrap();
    let app = t.dir().join("app/.claude/agents");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("own.md"), "").unwrap();
    assert_eq!(read(&t.dir().join("app"), &secret()), Check::Unreadable, "the run folder's and the root's together");
}
