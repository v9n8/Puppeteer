//! The trust gate over real files in a temp project and a migrated in-memory DB.

use super::*;
use sqlx::sqlite::SqlitePoolOptions;
use std::fs;

async fn memory_db() -> Db {
    let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

/// A temp project folder (a git root) under one canonical folder.
struct Project {
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-trust-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("proj/.git")).unwrap();
        fs::create_dir_all(root.join("proj/.claude")).unwrap();
        Project { root: fs::canonicalize(root).unwrap() }
    }

    fn dir(&self) -> PathBuf {
        self.root.join("proj")
    }

    fn write(&self, rel: &str, content: &str) {
        fs::write(self.dir().join(rel), content).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const SETTINGS: &str = ".claude/settings.json";
const LOCAL: &str = ".claude/settings.local.json";
const ALLOW: &str = r#"{"permissions":{"allow":["Bash(x)"]},"model":"m"}"#;

fn secret() -> SecretPaths {
    SecretPaths::new(None, None)
}

async fn status(db: &Db, p: &Project) -> Check {
    check(db, &secret(), "p1", &p.dir()).await.unwrap()
}

fn hash_of(check: &Check) -> String {
    match check {
        Check::MustAsk { hash, .. } => hash.clone(),
        other => panic!("not MustAsk: {other:?}"),
    }
}

async fn rows(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM project_settings_trust").fetch_one(db).await.unwrap()
}

async fn start(db: &Db, p: &Project, engine: &str, watched: bool, choice: Option<&str>) -> Result<Mode, String> {
    for_start(db, &secret(), "p1", &p.dir(), engine, watched, choice).await
}

async fn resume(db: &Db, p: &Project) -> (Mode, Option<&'static str>) {
    // Tests run in parallel and share the noted map: one run id per temp project.
    for_resume(db, &secret(), &p.root.to_string_lossy(), "p1", &p.dir(), "claude").await
}

#[tokio::test]
async fn an_allow_rule_must_ask_and_plain_settings_do_not() {
    let db = memory_db().await;
    let p = Project::new();
    assert_eq!(status(&db, &p).await, Check::NoQuestion, "no file");
    p.write(SETTINGS, ALLOW);
    let asked = status(&db, &p).await;
    let Check::MustAsk { keys, files, hash, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(keys, &["permissions.allow"]);
    assert_eq!(files, &[SETTINGS]);
    assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "{hash}");
    for plain in [r#"{"model":"m"}"#, r#"{"permissions":{"allow":[]}}"#, r#"{"env":{},"hooks":null,"statusLine":""}"#] {
        p.write(SETTINGS, plain);
        assert_eq!(status(&db, &p).await, Check::NoQuestion, "{plain}");
    }
}

#[tokio::test]
async fn every_sensitive_key_is_named_and_no_value_leaves() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(
        SETTINGS,
        r#"{"permissions":{"allow":["Bash(*)"],"additionalDirectories":["/etc"]},
            "env":{"SECRET_NAME_X":"tok-123"},"apiKeyHelper":"h","awsAuthRefresh":"a","awsCredentialExport":"c",
            "gcpAuthRefresh":"g","otelHeadersHelper":"o","proxyAuthHelper":"x","statusLine":{"type":"command","command":"s"},
            "hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo sk-ant-api03-AbCdEf0123456789xyz"}]}]},
            "enabledPlugins":{"p@m":true},"extraKnownMarketplaces":{"m":{}}}"#,
    );
    let asked = status(&db, &p).await;
    let Check::MustAsk { keys, details, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(keys, &SENSITIVE_KEYS);
    assert_eq!(details.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), SENSITIVE_KEYS);
    let refused = start(&db, &p, "claude", true, None).await.unwrap_err();
    // The start error stays names only: no value, no shown item.
    for hidden in ["tok-123", "SECRET_NAME_X", "sk-ant-api03", "AbCdEf0123456789xyz", "echo", "/etc"] {
        assert!(!refused.contains(hidden), "{hidden} in {refused}");
    }
    // The dialog shows env names, directories and redacted commands, never an env value or a key.
    let shown = serde_json::to_string(&asked).unwrap();
    for hidden in ["tok-123", "sk-ant-api03", "AbCdEf0123456789xyz"] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
    for visible in ["SECRET_NAME_X", "/etc", "Stop: echo [redacted]"] {
        assert!(shown.contains(visible), "{visible} not in {shown}");
    }
}

#[tokio::test]
async fn env_values_never_leave_and_names_do() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, r#"{"env":{"API_TOKEN":"sk-ant-xyz","NODE_ENV":"production"}}"#);
    let asked = status(&db, &p).await;
    let Check::MustAsk { details, .. } = &asked else { panic!("{asked:?}") };
    let [env] = details.as_slice() else { panic!("{details:?}") };
    assert_eq!((env.file.as_str(), env.key.as_str(), env.more), (SETTINGS, "env", 0));
    assert_eq!(env.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [("API_TOKEN", false), ("NODE_ENV", false)]);
    let shown = serde_json::to_string(&asked).unwrap();
    for hidden in ["sk-ant-xyz", "production"] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
    let refused = start(&db, &p, "claude", true, None).await.unwrap_err();
    assert!(!refused.contains("API_TOKEN") && !refused.contains("sk-ant-xyz"), "{refused}");
}

#[tokio::test]
async fn the_hash_still_covers_only_the_content() {
    let db = memory_db().await;
    let p = Project::new();
    let (shared, local) = (r#"{ "permissions": {"allow": ["Bash(*)"]}, "model": "m" }"#, r#"{"env":{"A":"1"}}"#);
    p.write(SETTINGS, shared);
    p.write(LOCAL, local);
    let asked = status(&db, &p).await;
    let Check::MustAsk { files, details, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(files, &[SETTINGS, LOCAL]);
    assert_eq!(details.iter().map(|d| (d.file.as_str(), d.key.as_str())).collect::<Vec<_>>(), [
        (SETTINGS, "permissions.allow"),
        (LOCAL, "env")
    ]);
    // The formula of `read`, derived again: each file's name and re-serialised content.
    let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap().to_string();
    let content = format!("{SETTINGS}\n{}\n{LOCAL}\n{}\n", parsed(shared), parsed(local));
    assert_eq!(hash_of(&asked), crate::commands::memory::hash(content.as_bytes()));
}

#[tokio::test]
async fn the_local_file_counts_and_whitespace_keeps_the_hash() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(LOCAL, r#"{"env":{"A":"1"}}"#);
    let first = status(&db, &p).await;
    let Check::MustAsk { keys, files, .. } = &first else { panic!("{first:?}") };
    assert_eq!((keys.as_slice(), files.as_slice()), (&["env".to_string()][..], &[LOCAL.to_string()][..]));
    p.write(LOCAL, "{\n  \"env\": { \"A\": \"1\" }\n}\n");
    assert_eq!(status(&db, &p).await, first);
}

#[tokio::test]
async fn approved_content_is_trusted_until_a_byte_changes() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    let hash = hash_of(&status(&db, &p).await);
    approve(&db, &secret(), "p1", &p.dir(), &hash).await.unwrap();
    assert_eq!(status(&db, &p).await, Check::Trusted);
    p.write(SETTINGS, &ALLOW.replace("Bash(x)", "Bash(y)"));
    let changed = hash_of(&status(&db, &p).await);
    assert_ne!(changed, hash);
}

#[tokio::test]
async fn approve_checks_the_hash_against_the_disk() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    let hash = hash_of(&status(&db, &p).await);
    p.write(SETTINGS, &ALLOW.replace("Bash(x)", "Bash(y)"));
    let stale = approve(&db, &secret(), "p1", &p.dir(), &hash).await.unwrap_err();
    assert!(stale.starts_with("project_settings_changed:"), "{stale}");
    let bad = approve(&db, &secret(), "p1", &p.dir(), "not-a-hash").await.unwrap_err();
    assert!(bad.starts_with("project_settings_hash_invalid:"), "{bad}");
    assert_eq!(rows(&db).await, 0);
    p.write(SETTINGS, r#"{"model":"m"}"#);
    approve(&db, &secret(), "p1", &p.dir(), &hash).await.unwrap();
    assert_eq!(rows(&db).await, 0, "nothing to approve, nothing written");
}

#[tokio::test]
async fn a_watched_start_of_unapproved_content_is_refused_with_names() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    let refused = start(&db, &p, "claude", true, None).await.unwrap_err();
    let body = refused.strip_prefix("project_settings_untrusted: ").expect(&refused);
    let parsed: Value = serde_json::from_str(body).unwrap();
    assert_eq!(parsed, json!({ "keys": ["permissions.allow"], "files": [SETTINGS] }));
}

#[tokio::test]
async fn an_unwatched_start_runs_untrusted() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    assert_eq!(start(&db, &p, "claude", false, None).await, Ok(Mode::Untrusted));
}

#[test]
fn modes_set_or_remove_the_flag() {
    let get = |mode: Mode| {
        let mut cmd = tokio::process::Command::new("sidecar");
        cmd.env(ENV, "from-app");
        mode.apply(&mut cmd);
        cmd.as_std().get_envs().find(|(k, _)| *k == ENV).map(|(_, v)| v.map(|v| v.to_owned()))
    };
    assert_eq!(get(Mode::Untrusted), Some(Some("1".into())));
    assert_eq!(get(Mode::Trusted), Some(None));
}

#[tokio::test]
async fn decline_runs_untrusted_and_trust_writes_the_shown_hash() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    assert_eq!(start(&db, &p, "claude", true, Some("decline")).await, Ok(Mode::Untrusted));
    assert_eq!(rows(&db).await, 0, "a decline is not stored");
    let hash = hash_of(&status(&db, &p).await);
    approve(&db, &secret(), "p1", &p.dir(), &hash).await.unwrap();
    let stored: String = sqlx::query_scalar("SELECT content_hash FROM project_settings_trust WHERE project_id = 'p1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(stored, hash);
    assert_eq!(start(&db, &p, "claude", true, None).await, Ok(Mode::Trusted));
}

#[tokio::test]
async fn any_other_choice_is_refused() {
    let db = memory_db().await;
    let p = Project::new();
    for choice in ["trust", "yes", ""] {
        let refused = start(&db, &p, "claude", true, Some(choice)).await.unwrap_err();
        assert!(refused.starts_with("project_settings_choice_invalid:"), "{refused}");
    }
}

#[tokio::test]
async fn codex_runs_are_not_gated() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    assert_eq!(start(&db, &p, "codex", true, None).await, Ok(Mode::Trusted));
    assert_eq!(for_resume(&db, &secret(), &p.root.to_string_lossy(), "p1", &p.dir(), "codex").await, (Mode::Trusted, None));
}

#[tokio::test]
async fn a_resume_follows_the_stored_decision() {
    let db = memory_db().await;
    let p = Project::new();
    assert_eq!(resume(&db, &p).await, (Mode::Trusted, None), "nothing to ask");
    p.write(SETTINGS, ALLOW);
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNAPPROVED_NOTE)), "not approved");
    let hash = hash_of(&status(&db, &p).await);
    approve(&db, &secret(), "p1", &p.dir(), &hash).await.unwrap();
    assert_eq!(resume(&db, &p).await, (Mode::Trusted, None), "approved");
    p.write(SETTINGS, &ALLOW.replace("Bash(x)", "Bash(z)"));
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNAPPROVED_NOTE)), "edited after the approval");
}

#[test]
fn should_note_once_per_run_and_hash() {
    assert!(should_note("ah40-r1", "H"));
    assert!(!should_note("ah40-r1", "H"), "same run, same content");
    assert!(should_note("ah40-r1", "H2"), "new content");
    assert!(should_note("ah40-r2", "H"), "another run");
    forget_note("ah40-r1");
    assert!(should_note("ah40-r1", "H2"), "forgotten");
}

#[test]
fn a_dropped_note_claim_gives_the_note_back_and_a_kept_one_does_not() {
    assert!(should_note("ah40-c1", "H"));
    drop(NoteClaim::new("ah40-c1", true));
    assert!(should_note("ah40-c1", "H"), "dropped: the next resume notes again");
    NoteClaim::new("ah40-c1", true).keep();
    assert!(!should_note("ah40-c1", "H"), "kept: noted once");
    drop(NoteClaim::new("ah40-c1", false));
    assert!(!should_note("ah40-c1", "H"), "not claimed by this resume: an earlier note stays");
}

#[tokio::test]
async fn a_resume_notes_once_per_settings_content() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNAPPROVED_NOTE)), "first resume");
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, None), "same content");
    p.write(SETTINGS, &ALLOW.replace("Bash(x)", "Bash(z)"));
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNAPPROVED_NOTE)), "new content");
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, None), "new content again");
}

#[tokio::test]
async fn a_resume_that_cannot_read_the_db_writes_no_note() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, ALLOW);
    db.close().await;
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, None));
}

#[test]
fn a_resume_note_names_no_key_file_or_value() {
    assert_ne!(UNAPPROVED_NOTE, UNREADABLE_NOTE);
    for note in [UNAPPROVED_NOTE, UNREADABLE_NOTE] {
        assert!(note.starts_with("[log:warn] ") && note.ends_with('\n'), "{note}");
        assert_eq!(note.matches('\n').count(), 1, "{note}");
        for word in SENSITIVE_KEYS.iter().chain(&[".claude", ".json", "settings.", SETTINGS, LOCAL, "Bash(x)", "tok-"]) {
            assert!(!note.contains(word), "{note} names {word}");
        }
    }
}

#[tokio::test]
async fn an_unreadable_file_runs_untrusted_without_a_question() {
    let db = memory_db().await;
    let p = Project::new();
    p.write(SETTINGS, "{");
    assert_eq!(status(&db, &p).await, Check::Unreadable);
    assert_eq!(start(&db, &p, "claude", true, None).await, Ok(Mode::Untrusted));
    assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNREADABLE_NOTE)), "bad JSON");
    #[cfg(unix)]
    {
        fs::write(p.root.join("outside.json"), ALLOW).unwrap();
        fs::remove_file(p.dir().join(SETTINGS)).unwrap();
        std::os::unix::fs::symlink(p.root.join("outside.json"), p.dir().join(SETTINGS)).unwrap();
        assert_eq!(status(&db, &p).await, Check::Unreadable, "a link out of the project");
        assert_eq!(resume(&db, &p).await, (Mode::Untrusted, Some(UNREADABLE_NOTE)), "a link out of the project");
    }
}

fn source(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn before(src: &str, first: &str, second: &str) -> bool {
    match (src.find(first), src.find(second)) {
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

#[test]
fn start_gates_before_the_mark_and_flags_the_claude_spawn() {
    let start = source(include_str!("../commands/runs/start.rs"));
    assert!(before(&start, "project_trust::for_start(", "start_mark::mark_running("), "gate before the run is marked running");
    assert!(before(&start, "trust.apply(&mut cmd)", "cmd\n            .spawn()"), "flag before the Claude spawn");
}

#[test]
fn resume_reads_the_decision_before_the_warm_adopt_and_flags_both_spawns() {
    let resume = source(include_str!("../commands/runs/resume.rs"));
    assert!(before(&resume, "project_trust::for_resume(", "warm_idle::try_adopt("));
    let probe = &resume[resume.find("async fn warm_spawn_env(").unwrap()..];
    let probe = &probe[..probe.find("\n}\n").unwrap()];
    assert!(probe.contains("trust.apply(&mut probe)"), "the warm probe sets what the spawn sets");
    assert!(before(&resume, "trust.apply(&mut cmd)", "host_session_env::scrub(&mut cmd)"));
}

#[test]
fn the_resume_writes_the_trust_note_into_the_log() {
    let resume = source(include_str!("../commands/runs/resume.rs"));
    let push = "buf.push_str(trust_note.unwrap_or_default());";
    assert!(before(&resume, "let (trust, trust_note) = crate::runs::project_trust::for_resume(", "let mut buf = log_buf.lock().await;"));
    assert!(before(&resume, "let mut buf = log_buf.lock().await;", push), "seeded with the resume marker");
    assert_eq!(resume.matches(push).count(), 1);
}

#[test]
fn a_resume_keeps_the_note_only_once_its_log_is_registered() {
    let resume = source(include_str!("../commands/runs/resume.rs"));
    let claim = "let note_claim = crate::runs::project_trust::NoteClaim::new(&run_id, trust_note.is_some());";
    let register = "if !crate::runs::launch_cancel::register(&registry, db.inner(), &run_id, handles).await? {\n        return Ok(());\n    }\n";
    assert!(before(&resume, "let (trust, trust_note) = crate::runs::project_trust::for_resume(", claim), "claimed right after the decision");
    assert!(before(&resume, claim, "warm_idle::try_adopt("), "a warm adopt drops the claim");
    assert!(resume.contains(&format!("{register}    note_claim.keep();\n")), "kept right after a successful register");
    assert_eq!(resume.matches("note_claim.keep();").count(), 1);
    assert!(!resume.contains("forget_note("), "the guard alone gives the note back");
}

#[test]
fn the_commands_stay_off_the_phone() {
    for name in ["project_settings_status", "approve_project_settings"] {
        assert!(!crate::remote::command::ALLOW_LIST.contains(&name), "{name}");
    }
}

#[test]
fn the_trust_table_is_not_backed_up() {
    assert!(!include_str!("../commands/settings_backup.rs").contains("project_settings_trust"));
}

#[tokio::test]
async fn every_credential_helper_alone_must_ask() {
    let db = memory_db().await;
    let p = Project::new();
    // The CLI's own list of its credential helpers.
    for key in ["apiKeyHelper", "awsAuthRefresh", "awsCredentialExport", "gcpAuthRefresh", "otelHeadersHelper", "proxyAuthHelper"] {
        p.write(SETTINGS, &format!(r#"{{"{key}":"helper"}}"#));
        let asked = status(&db, &p).await;
        let Check::MustAsk { keys, .. } = &asked else { panic!("{key}: {asked:?}") };
        assert_eq!(keys, &[key], "{key}");
    }
}

/// A main checkout `main` (a `.git` folder) with a linked worktree `wt`, as git lays them out.
fn worktree(p: &Project) -> (PathBuf, PathBuf) {
    let (main, wt) = (p.root.join("main"), p.root.join("wt"));
    let entry = main.join(".git/worktrees/wt");
    fs::create_dir_all(&entry).unwrap();
    fs::create_dir_all(main.join(".claude")).unwrap();
    fs::create_dir_all(wt.join(".claude")).unwrap();
    fs::write(entry.join("commondir"), "../..\n").unwrap();
    fs::write(entry.join("gitdir"), format!("{}\n", wt.join(".git").display())).unwrap();
    fs::write(wt.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
    (main, wt)
}

#[tokio::test]
async fn a_worktree_counts_the_main_checkouts_local_file() {
    let db = memory_db().await;
    let p = Project::new();
    let (main, wt) = worktree(&p);
    let local = main.join(LOCAL);
    fs::write(&local, r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#).unwrap();
    let asked = check(&db, &secret(), "p1", &wt).await.unwrap();
    let Check::MustAsk { keys, files, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!((keys.as_slice(), files.as_slice()), (&["hooks".to_string()][..], &[local.display().to_string()][..]));
    // A `.git` file that the entry does not point back to is no worktree, as for the CLI.
    fs::write(main.join(".git/worktrees/wt/gitdir"), "/elsewhere/.git\n").unwrap();
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::NoQuestion);
}

#[tokio::test]
async fn a_subfolder_counts_the_git_roots_local_file() {
    let db = memory_db().await;
    let p = Project::new();
    let app = p.dir().join("app");
    fs::create_dir_all(&app).unwrap();
    p.write(LOCAL, ALLOW);
    let asked = check(&db, &secret(), "p1", &app).await.unwrap();
    let Check::MustAsk { files, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(files, &[p.dir().join(LOCAL).display().to_string()]);
    // The run folder's own files come first, the root's file last.
    fs::create_dir_all(app.join(".claude")).unwrap();
    fs::write(app.join(SETTINGS), ALLOW).unwrap();
    let asked = check(&db, &secret(), "p1", &app).await.unwrap();
    let Check::MustAsk { files, .. } = &asked else { panic!("{asked:?}") };
    assert_eq!(files, &[SETTINGS.to_string(), p.dir().join(LOCAL).display().to_string()]);
}

#[tokio::test]
async fn a_worker_in_a_worktree_is_trusted_for_the_approved_content() {
    let db = memory_db().await;
    let p = Project::new();
    let (main, wt) = worktree(&p);
    fs::write(main.join(SETTINGS), ALLOW).unwrap();
    fs::write(main.join(LOCAL), r#"{"env":{"A":"1"}}"#).unwrap();
    // The worktree holds the committed file; the gitignored local file stays in the main checkout.
    fs::write(wt.join(SETTINGS), ALLOW).unwrap();
    let hash = hash_of(&check(&db, &secret(), "p1", &main).await.unwrap());
    approve(&db, &secret(), "p1", &main, &hash).await.unwrap();
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::Trusted);
    assert_eq!(for_start(&db, &secret(), "p1", &wt, "claude", false, None).await, Ok(Mode::Trusted));
    // A committed local file is in both trees: the same content, still trusted.
    fs::write(wt.join(LOCAL), r#"{"env":{"A":"1"}}"#).unwrap();
    assert_eq!(check(&db, &secret(), "p1", &wt).await.unwrap(), Check::Trusted);
    // The main checkout's local file changed: not what was approved.
    fs::write(main.join(LOCAL), r#"{"env":{"A":"2"}}"#).unwrap();
    assert_eq!(for_start(&db, &secret(), "p1", &wt, "claude", false, None).await, Ok(Mode::Untrusted));
}

#[test]
fn the_usage_probe_runs_outside_every_project() {
    let probe = source(include_str!("../commands/plan_usage_refresh.rs"));
    let start = probe.find("async fn refresh_claude_usage(").unwrap();
    let probe = &probe[start..start + probe[start..].find("\n}\n").unwrap()];
    assert!(!probe.contains("FROM projects"), "no project folder as the probe's cwd");
    assert!(probe.contains("data_root::root_dir()"), "a fixed folder of the app data");
}

#[tokio::test]
async fn the_trust_commands_refuse_a_project_in_the_trash() {
    let db = memory_db().await;
    let p = Project::new();
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'").bind(p.dir().to_string_lossy().to_string()).execute(&db).await.unwrap();
    assert_eq!(project_dir(&db, "p1").await, Ok(p.dir()), "a live project's folder");
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").execute(&db).await.unwrap();
    let err = project_dir(&db, "p1").await.unwrap_err();
    assert!(err.starts_with("project_trashed: project 'shop' is in the Trash"), "{err}");
}
