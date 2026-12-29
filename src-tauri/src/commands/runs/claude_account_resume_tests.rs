use super::*;

async fn db_with_accounts(default_dir: &str) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE projects (id TEXT PRIMARY KEY, claude_account_id TEXT)")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE claude_accounts (id TEXT PRIMARY KEY, label TEXT, config_dir TEXT, is_default INTEGER, created_at TEXT)",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, claude_account_id) VALUES ('p1', NULL)")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO claude_accounts VALUES ('acc-default', 'Claude 1', ?, 1, '2026-01-01')",
    )
    .bind(default_dir)
    .execute(&db)
    .await
    .unwrap();
    db
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("puppeteer-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn default_tier_run_resumes_under_default_account_not_global() {
    let dir = temp_dir("claude-default");
    let db = db_with_accounts(dir.to_str().unwrap()).await;
    // NULL run account ("Default" in the UI) must resolve to the default
    // profile, so the sidecar gets CLAUDE_CONFIG_DIR instead of ~/.claude.
    let acct = effective_run_claude_account(&db, "p1", None).await.unwrap();
    assert_eq!(acct.map(|a| a.id).as_deref(), Some("acc-default"));
    let acct = effective_run_claude_account(&db, "p1", Some("  ")).await.unwrap();
    assert_eq!(acct.map(|a| a.id).as_deref(), Some("acc-default"));
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mirror_refreshes_a_stale_copy_from_the_live_transcript() {
    let dir = temp_dir("claude-mirror");
    let db = db_with_accounts(dir.to_str().unwrap()).await;
    let project_path = "/tmp/puppeteer-mirror-project";
    let dest = claude_transcript_path_for_account(dir.to_str(), project_path, "s1").unwrap();
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let e = |id: &str| format!(r#"{{"uuid":"{id}","timestamp":"2026-11-26T05:00:0{id}Z"}}"#) + "\n";
    let (old, turn, newest) = (e("1"), e("1") + &e("2"), e("1") + &e("2") + &e("3"));
    fs::write(&dest, &old).unwrap();
    let live = dir.join("live.jsonl");
    fs::write(&live, &turn).unwrap();

    let got = mirror_claude_transcript_for_account(
        &db,
        project_path,
        "s1",
        live.to_str(),
        dir.to_str(),
    )
    .await
    .unwrap();
    assert_eq!(got.as_deref(), Some(dest.as_path()));
    assert_eq!(fs::read_to_string(&dest).unwrap(), turn);

    // A copy with turns the recorded transcript lacks is never overwritten, even when
    // the recorded one was written last (metadata appended to an old copy).
    fs::write(&dest, &newest).unwrap();
    fs::write(&live, turn.clone() + "{\"type\":\"cost-state\"}\n").unwrap();
    let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    fs::File::options().write(true).open(&dest).unwrap().set_modified(an_hour_ago).unwrap();
    mirror_claude_transcript_for_account(&db, project_path, "s1", live.to_str(), dir.to_str())
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), newest);
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn switching_account_mid_turn_stores_the_id_and_resume_copies_the_transcript() {
    let dir = temp_dir("claude-switch-running");
    let default_dir = dir.join("default");
    let other_dir = dir.join("other");
    let db = db_with_accounts(default_dir.to_str().unwrap()).await;
    sqlx::query("INSERT INTO claude_accounts VALUES ('acc-other', 'Claude 2', ?, 0, '2026-01-02')")
        .bind(other_dir.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    let project_path = "/tmp/puppeteer-switch-project";
    sqlx::query("ALTER TABLE projects ADD COLUMN path TEXT").execute(&db).await.unwrap();
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
        .bind(project_path)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE runs (id TEXT PRIMARY KEY, engine TEXT, status TEXT, session_id TEXT, transcript_path TEXT,
                                project_id TEXT, claude_account_id TEXT, transcript_synced_size INTEGER,
                                model TEXT, role TEXT, started_at TEXT, worktree_path TEXT, session_cwd TEXT)",
    )
    .execute(&db)
    .await
    .unwrap();
    let live = dir.join("live.jsonl");
    fs::write(&live, "turn 1\n").unwrap();
    sqlx::query("INSERT INTO runs VALUES ('r1', 'claude', 'running', 's1', ?, 'p1', 'acc-default', 42, NULL, NULL, NULL, NULL, NULL)")
        .bind(live.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    async fn run_row(db: &Db) -> (Option<String>, Option<String>, Option<i64>) {
        sqlx::query_as(
            "SELECT claude_account_id, transcript_path, transcript_synced_size FROM runs WHERE id = 'r1'",
        )
        .fetch_one(db)
        .await
        .unwrap()
    }

    // Mid-turn: only the id changes; nothing is copied into the new profile.
    set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-other".into())).await.unwrap();
    let (account_id, transcript, synced) = run_row(&db).await;
    assert_eq!(account_id.as_deref(), Some("acc-other"));
    assert_eq!(transcript.as_deref(), live.to_str());
    assert_eq!(synced, Some(42));
    let dest = claude_transcript_path_for_account(other_dir.to_str(), project_path, "s1").unwrap();
    assert!(!dest.exists());

    // The turn ends with more lines; the resume copies the whole transcript.
    fs::write(&live, "turn 1\nturn 2\n").unwrap();
    let account = effective_run_claude_account(&db, "p1", account_id.as_deref()).await.unwrap().unwrap();
    assert_eq!(account.config_dir, other_dir.to_str().unwrap());
    let got = mirror_claude_transcript_for_account(
        &db,
        project_path,
        "s1",
        transcript.as_deref(),
        Some(&account.config_dir),
    )
    .await
    .unwrap();
    assert_eq!(got.as_deref(), Some(dest.as_path()));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "turn 1\nturn 2\n");

    // An unknown account is still refused mid-turn.
    assert!(set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("gone".into())).await.is_err());

    // Between turns the switch copies at once, as before.
    sqlx::query("UPDATE runs SET status = 'completed' WHERE id = 'r1'").execute(&db).await.unwrap();
    set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-default".into())).await.unwrap();
    let (account_id, transcript, synced) = run_row(&db).await;
    let default_dest = claude_transcript_path_for_account(default_dir.to_str(), project_path, "s1").unwrap();
    assert_eq!(account_id.as_deref(), Some("acc-default"));
    assert_eq!(transcript.as_deref(), default_dest.to_str());
    assert_eq!(synced, None);
    let _ = fs::remove_dir_all(dir);
}

/// The profile has no folder a copy of a session of `project_path` could go into.
fn cut_unknown(config_dir: Option<&str>, project_path: &str) -> bool {
    claude_transcript_path_for_account(config_dir, project_path, "s1").is_none()
}

/// A project path whose folder name the CLI cuts to `<first 200>-<hash>`.
fn long_project_path() -> (String, String) {
    let path = format!("/tmp/{}", "p".repeat(240));
    let head = crate::commands::claude_project_dir::encode_project_dir(&path)[..200].to_string();
    (path, head)
}

#[tokio::test]
async fn a_long_project_path_copies_into_the_folder_the_cli_cut() {
    let dir = temp_dir("claude-mirror-long");
    let db = db_with_accounts(dir.to_str().unwrap()).await;
    let account = dir.join("account");
    let (project_path, head) = long_project_path();
    // Another long project with the same first 200, its folder sorting first: the CLI would not
    // read our copy there.
    let other = account.join("projects").join(format!("{head}-aaa"));
    fs::create_dir_all(&other).unwrap();
    let other_cwd = serde_json::json!({ "cwd": format!("{project_path}-other") });
    fs::write(other.join("o.jsonl"), format!("{other_cwd}\n")).unwrap();
    let live = dir.join("live.jsonl");
    fs::write(&live, "turn 1\n").unwrap();
    let got = mirror_claude_transcript_for_account(&db, &project_path, "s1", live.to_str(), account.to_str())
        .await
        .unwrap();
    assert_eq!(got, None);
    assert!(cut_unknown(account.to_str(), &project_path));

    // The CLI's folder for this project holds one of its transcripts.
    let cut = account.join("projects").join(format!("{head}-abc"));
    fs::create_dir_all(&cut).unwrap();
    fs::write(cut.join("x.jsonl"), format!("{}\n", serde_json::json!({ "cwd": project_path }))).unwrap();
    let got = mirror_claude_transcript_for_account(&db, &project_path, "s1", live.to_str(), account.to_str())
        .await
        .unwrap();
    let dest = cut.join("s1.jsonl");
    assert_eq!(got.as_deref(), Some(dest.as_path()));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "turn 1\n");
    assert!(!other.join("s1.jsonl").exists(), "nothing in the other project's folder");
    assert!(!cut_unknown(account.to_str(), &project_path));
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_long_project_path_without_a_cut_folder_copies_nothing() {
    let dir = temp_dir("claude-mirror-long-none");
    let db = db_with_accounts(dir.to_str().unwrap()).await;
    let account = dir.join("account");
    let (project_path, _) = long_project_path();
    let live = dir.join("live.jsonl");
    fs::write(&live, "turn 1\n").unwrap();

    let got = mirror_claude_transcript_for_account(&db, &project_path, "s1", live.to_str(), account.to_str())
        .await
        .unwrap();
    assert_eq!(got, None);
    assert!(!account.join("projects").exists(), "no folder made under a guessed name");
    assert!(cut_unknown(account.to_str(), &project_path));
    // A name the CLI does not cut is never "unknown", made or not.
    assert!(!cut_unknown(account.to_str(), "/tmp/puppeteer-mirror-project"));
    // The resume's run log blames the long path only when there was a transcript to copy.
    let mirror = mirror_claude_transcript(&db, &project_path, "s1", live.to_str(), account.to_str()).await.unwrap();
    assert!(mirror.too_long && mirror.path.is_none());
    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_long_project_path_whose_transcript_is_gone_is_not_called_too_long() {
    let dir = temp_dir("claude-mirror-long-gone");
    let db = db_with_accounts(dir.to_str().unwrap()).await;
    let account = dir.join("account");
    let (project_path, _) = long_project_path();
    // Storage cleanup removed the recorded transcript: "no longer exists" is the reason, not the path.
    let live = dir.join("live.jsonl");
    let got = mirror_claude_transcript_for_account(&db, &project_path, "s1", live.to_str(), account.to_str())
        .await
        .unwrap();
    assert_eq!(got, None);
    assert!(cut_unknown(account.to_str(), &project_path));
    assert!(!mirror_claude_transcript(&db, &project_path, "s1", live.to_str(), account.to_str()).await.unwrap().too_long);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_resume_says_why_a_long_path_was_not_copied() {
    let resume = include_str!("resume.rs").replace("\r\n", "\n");
    let at = |s: &str| resume.find(s).unwrap_or_else(|| panic!("missing {s}"));
    let check = at("(mirror.path.is_some(), mirror.path, mirror.too_long)");
    assert!(at("mirror_claude_transcript(") < check, "told by the mirror");
    let (branch, generic) = (at("} else if path_too_long {"), at("no longer exists; started a new session"));
    assert!(branch < generic, "before the generic missing-transcript line");
    let line = &resume[branch..generic];
    assert!(line.contains("path is too long to copy the session to the selected account"));
    assert!(line.contains("earlier context is not available to the agent"));
}

/// On a cut folder name each lookup reads every session file of the same-prefix folders: a resume
/// looks the account folder up once, in its mirror, and takes the reason from it.
#[test]
fn a_resume_looks_up_the_account_folder_once() {
    let runs = include_str!("../runs.rs").replace("\r\n", "\n");
    let from = runs.find("pub(crate) async fn mirror_claude_transcript(").unwrap();
    let mirror = &runs[from..from + runs[from..].find("\n}\n").unwrap()];
    assert_eq!(mirror.matches("claude_transcript_path_for_account(").count(), 1);
    assert!(!mirror.contains("account_project_dir("));
    let resume = include_str!("resume.rs").replace("\r\n", "\n");
    assert_eq!(resume.matches("mirror_claude_transcript(").count(), 1);
    for again in ["account_project_dir(", "claude_transcript_path_for_account(", "too_long_to_copy(", "cut_unknown("] {
        assert!(!resume.contains(again), "a second lookup: {again}");
    }
}

#[tokio::test]
async fn a_switch_copies_into_the_folder_the_run_works_in() {
    let dir = temp_dir("claude-switch-cwd");
    let (default_dir, other_dir) = (dir.join("default"), dir.join("other"));
    let db = db_with_accounts(default_dir.to_str().unwrap()).await;
    sqlx::query("INSERT INTO claude_accounts VALUES ('acc-other', 'Claude 2', ?, 0, '2026-01-02')")
        .bind(other_dir.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    let project_path = "/tmp/puppeteer-switch-cwd-project";
    sqlx::query("ALTER TABLE projects ADD COLUMN path TEXT").execute(&db).await.unwrap();
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'").bind(project_path).execute(&db).await.unwrap();
    sqlx::query(
        "CREATE TABLE runs (id TEXT PRIMARY KEY, engine TEXT, status TEXT, session_id TEXT, transcript_path TEXT,
                                project_id TEXT, claude_account_id TEXT, transcript_synced_size INTEGER,
                                model TEXT, role TEXT, started_at TEXT, worktree_path TEXT, session_cwd TEXT)",
    )
    .execute(&db)
    .await
    .unwrap();
    // A session started in another folder that still exists (e.g. an imported one).
    let session_cwd = dir.join("elsewhere");
    fs::create_dir_all(&session_cwd).unwrap();
    let live = dir.join("live.jsonl");
    fs::write(&live, "turn 1\n").unwrap();
    sqlx::query("INSERT INTO runs VALUES ('r1', 'claude', 'completed', 's1', ?, 'p1', 'acc-default', 42, NULL, NULL, NULL, NULL, ?)")
        .bind(live.to_str().unwrap())
        .bind(session_cwd.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    async fn run_row(db: &Db) -> (Option<String>, Option<String>) {
        sqlx::query_as("SELECT claude_account_id, transcript_path FROM runs WHERE id = 'r1'").fetch_one(db).await.unwrap()
    }

    set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-other".into())).await.unwrap();
    let in_cwd = claude_transcript_path_for_account(other_dir.to_str(), session_cwd.to_str().unwrap(), "s1").unwrap();
    let in_project = claude_transcript_path_for_account(other_dir.to_str(), project_path, "s1").unwrap();
    assert_eq!(fs::read_to_string(&in_cwd).unwrap(), "turn 1\n");
    assert!(!in_project.parent().unwrap().exists(), "nothing in the project's folder");
    let copied = in_cwd.to_str().map(String::from);
    assert_eq!(run_row(&db).await, (Some("acc-other".into()), copied.clone()));

    // A worker whose worktree is gone: only the account changes; the resume adds the worktree back and copies.
    let gone = dir.join("gone-worktree");
    sqlx::query("UPDATE runs SET worktree_path = ?, session_cwd = NULL WHERE id = 'r1'")
        .bind(gone.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-default".into())).await.unwrap();
    assert!(!gone.exists(), "no worktree added back");
    assert!(!default_dir.join("projects").exists(), "nothing copied");
    assert_eq!(run_row(&db).await, (Some("acc-default".into()), copied.clone()));

    // The run's folder cannot be found (the project is not a git repository): the account still changes.
    let worktree = dir.join("worktree");
    fs::create_dir_all(&worktree).unwrap();
    sqlx::query("UPDATE runs SET worktree_path = ? WHERE id = 'r1'").bind(worktree.to_str().unwrap()).execute(&db).await.unwrap();
    set_run_claude_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("acc-other".into())).await.unwrap();
    assert_eq!(run_row(&db).await, (Some("acc-other".into()), copied));
    let _ = fs::remove_dir_all(dir);
}

/// The removal mark is private to `worktree_scripts`: check in the source that a worktree under
/// removal counts as gone, as `run_dir` would wait for it and add it back.
#[test]
fn a_switch_leaves_a_worktree_under_removal_to_the_resume() {
    let src = include_str!("account.rs").replace("\r\n", "\n");
    let guard = src.find("let worktree_gone =").unwrap();
    let cwd = src.find("session_scope::run_cwd(").unwrap();
    assert!(guard < cwd && src[guard..cwd].contains("worktree_scripts::is_removing(w)"));
}
