use super::*;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

async fn add_account(db: &Db, id: &str, home: &Path, is_default: bool) {
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES (?, ?, ?, ?, 'c')")
        .bind(id)
        .bind(id)
        .bind(home.to_string_lossy().as_ref())
        .bind(is_default)
        .execute(db)
        .await
        .unwrap();
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("puppeteer-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn a_run_without_an_account_follows_the_default() {
    let db = db().await;
    // No Codex account at all: the global ~/.codex.
    assert!(run_codex_account(&db, None, None).await.unwrap().is_none());
    let home = temp_dir("codex-default");
    add_account(&db, "def", &home, true).await;
    for none in [None, Some("  ")] {
        let acct = run_codex_account(&db, None, none).await.unwrap().unwrap();
        assert_eq!(acct.id, "def");
    }
    let acct = run_codex_account(&db, None, Some("def")).await.unwrap().unwrap();
    assert_eq!(acct.home_dir, home.to_string_lossy());
    assert!(run_codex_account(&db, None, Some("gone")).await.is_err());
    let _ = fs::remove_dir_all(home);
}

#[tokio::test]
async fn switching_account_copies_the_rollout_once_the_turn_has_ended() {
    let db = db().await;
    let (a, b) = (temp_dir("codex-a"), temp_dir("codex-b"));
    add_account(&db, "a", &a, false).await;
    add_account(&db, "b", &b, false).await;
    let sid = uuid::Uuid::new_v4().to_string();
    let name = format!("rollout-2026-11-10T10-00-00-{sid}.jsonl");
    // One component per join: a "sessions/2026/11/10" segment keeps its `/`
    // on Windows, where the code builds the same path with `\`.
    let day = ["sessions", "2026", "11", "10"].iter().collect::<PathBuf>();
    let src = a.join(&day).join(&name);
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(&src, "turns").unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, codex_account_id, created_at)
             VALUES ('r1', 'p1', 'session', 'running', 'codex', ?, ?, 'a', 'c')",
    )
    .bind(&sid)
    .bind(src.to_string_lossy().as_ref())
    .execute(&db)
    .await
    .unwrap();
    let row = |db: Db| async move {
        sqlx::query_as::<_, (Option<String>, Option<String>)>(
            "SELECT codex_account_id, transcript_path FROM runs WHERE id = 'r1'",
        )
        .fetch_one(&db)
        .await
        .unwrap()
    };
    let copy = b.join(&day).join(&name);

    // Mid-turn: only the id; the rollout is still being written under `a`.
    set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("b".into())).await.unwrap();
    assert_eq!(row(db.clone()).await, (Some("b".into()), Some(src.to_string_lossy().into_owned())));
    assert!(!copy.exists());

    // Turn over: the next resume finds the thread in b's home.
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&db).await.unwrap();
    let got = mirror_codex_rollout_for_account(&db, &sid, Some(src.to_str().unwrap()), Some(b.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(got.as_deref(), Some(copy.as_path()));
    assert_eq!(fs::read_to_string(&copy).unwrap(), "turns");

    // Switching back while idle copies at once and points the run at it.
    fs::write(&copy, "turns+more").unwrap();
    sqlx::query("UPDATE runs SET transcript_path = ? WHERE id = 'r1'")
        .bind(copy.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    fs::File::options().write(true).open(&copy).unwrap().set_modified(later).unwrap();
    set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("a".into())).await.unwrap();
    assert_eq!(row(db.clone()).await, (Some("a".into()), Some(src.to_string_lossy().into_owned())));
    assert_eq!(fs::read_to_string(&src).unwrap(), "turns+more");

    // Unknown account, or a run of another engine: refused, nothing changes.
    assert!(set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), Some("gone".into())).await.is_err());
    sqlx::query("UPDATE runs SET engine = 'claude' WHERE id = 'r1'").execute(&db).await.unwrap();
    assert!(set_run_codex_account_inner(&db, &crate::runs::new_registry(), "r1".into(), None).await.is_err());
    assert_eq!(row(db.clone()).await.0.as_deref(), Some("a"));
    let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
}

// Like the fallback-model check: both spawn paths need an AppHandle, so
// check that each hands the resolved home to the Codex sidecar.
#[test]
fn start_and_resume_both_run_codex_under_the_account_home() {
    let src = concat!(include_str!("start.rs"), include_str!("cancel.rs"), include_str!("send.rs"), include_str!("account.rs"), include_str!("resume.rs"), include_str!("../runs.rs")).replace("\r\n", "\n");
    for (from, to) in [
        ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
        ("pub(crate) async fn resume_run_with(", "\n}\n"),
    ] {
        let body = &src[src.find(from).unwrap()..];
        let body = &body[..body.find(to).unwrap()];
        assert!(
            body.contains("apply_codex_home(&mut cmd, codex_account.as_ref().map(|a| a.home_dir.as_str()));"),
            "{from}"
        );
    }
}
