//! Deleting a Codex account: refusal while in use, sign-out, crash-safe home.
use super::super::{create_account, list_accounts, STATUS_UNKNOWN};
use super::*;
use std::time::Instant;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
        "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer_codex_delete_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn account_of(db: &Db, table: &str, id: &str) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>(&format!("SELECT codex_account_id FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn set_codex_path(db: &Db, path: &Path) {
    // The migrations seed `codex_path`, so the row is updated, not inserted.
    let done = sqlx::query("UPDATE settings SET value = ? WHERE key = 'codex_path'")
        .bind(path.to_string_lossy().as_ref())
        .execute(db)
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

async fn exists(db: &Db, id: &str) -> bool {
    list_accounts(db).await.unwrap().iter().any(|a| a.id == id)
}

/// A managed account `a` under `root`, signed in when `auth`.
async fn account(db: &Db, root: &Path, auth: bool) -> (String, PathBuf) {
    let a = create_account(db, root, None, "a").await.unwrap();
    let home = PathBuf::from(&a.home_dir);
    if auth {
        std::fs::write(home.join("auth.json"), "{}").unwrap();
    }
    (a.id, home)
}

const NOW: Duration = Duration::from_secs(5);

#[test]
fn plan_touches_only_a_home_of_the_root() {
    let root = Path::new("accounts");
    let home = root.join("a");
    let trash = Some(root.join(".trash-a"));
    assert_eq!(plan(root, &home, "a", true), Plan { logout: true, trash: trash.clone() });
    assert_eq!(plan(root, &home, "a", false), Plan { logout: false, trash }, "never signed in: no CLI");
    let outside = Path::new("elsewhere").join("a");
    assert_eq!(plan(root, &outside, "a", true), Plan { logout: false, trash: None });
}

#[tokio::test]
async fn delete_unlinks_the_account_and_moves_the_default() {
    let db = db().await;
    let root = scratch("crud");
    let first = create_account(&db, &root, None, "  a ").await.unwrap();
    assert_eq!((first.label.as_str(), first.status.as_str()), ("a", STATUS_UNKNOWN));
    assert!(first.is_default, "the first account is the default");
    assert!(create_account(&db, &root, None, "a").await.unwrap_err().contains("already exists"));
    assert!(create_account(&db, &root, None, " ").await.is_err());
    let (a, home) = (first.id, PathBuf::from(first.home_dir));
    assert_eq!(home, root.join(&a));
    let b = create_account(&db, &root, None, "b").await.unwrap();
    assert!(!b.is_default, "only the first account");
    let c = create_account(&db, &root, None, "c").await.unwrap();
    for table in ["projects", "runs"] {
        sqlx::query(&format!("UPDATE {table} SET codex_account_id = ?"))
            .bind(&a)
            .execute(&db)
            .await
            .unwrap();
    }

    remove_account(&db, &root, &a, NOW).await.unwrap();
    assert!(!home.exists());
    assert!(!root.join(format!(".trash-{a}")).exists());
    assert_eq!(account_of(&db, "projects", "p1").await, None);
    assert_eq!(account_of(&db, "runs", "r1").await, None);
    let left = list_accounts(&db).await.unwrap();
    assert_eq!(left.iter().find(|x| x.is_default).map(|x| &x.id), Some(&b.id), "the oldest left takes over");
    remove_account(&db, &root, &b.id, NOW).await.unwrap();
    remove_account(&db, &root, &c.id, NOW).await.unwrap();
    assert!(list_accounts(&db).await.unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn delete_never_touches_a_folder_outside_the_root() {
    let db = db().await;
    let root = scratch("outside");
    let elsewhere = scratch("outside_other");
    std::fs::write(elsewhere.join("auth.json"), "{}").unwrap();
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('x', 'x', ?, 'c')")
        .bind(elsewhere.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    remove_account(&db, &root, "x", NOW).await.unwrap();
    assert!(elsewhere.join("auth.json").is_file());
    assert!(list_accounts(&db).await.unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&elsewhere);
}

#[tokio::test]
async fn delete_goes_on_without_a_cli() {
    let db = db().await;
    let root = scratch("no_cli");
    set_codex_path(&db, &root.join("missing-codex")).await;
    for auth in [false, true] {
        let (a, home) = account(&db, &root, auth).await;
        remove_account(&db, &root, &a, NOW).await.unwrap();
        assert!(!home.exists(), "auth {auth}");
        assert!(!exists(&db, &a).await, "auth {auth}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_failed_row_delete_puts_the_home_back() {
    let db = db().await;
    let root = scratch("restore");
    let (a, home) = account(&db, &root, false).await;
    std::fs::write(home.join("config.toml"), "mine").unwrap();
    sqlx::query("CREATE TRIGGER t BEFORE DELETE ON codex_accounts BEGIN SELECT RAISE(ABORT, 'boom'); END")
        .execute(&db)
        .await
        .unwrap();

    let err = remove_account(&db, &root, &a, NOW).await.unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(std::fs::read_to_string(home.join("config.toml")).unwrap(), "mine");
    assert!(!root.join(format!(".trash-{a}")).exists());
    assert!(exists(&db, &a).await);
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_home_that_cannot_move_is_retried_then_kept_with_its_row() {
    let db = db().await;
    let root = scratch("locked");
    let (a, home) = account(&db, &root, false).await;
    // A folder with something in it where the trash folder goes: the move fails on every
    // OS (Windows replaces a plain file there).
    let blocker = root.join(format!(".trash-{a}"));
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("keep"), "").unwrap();

    let started = Instant::now();
    let err = remove_account(&db, &root, &a, NOW).await.unwrap_err();
    assert!(started.elapsed() >= FS_GAP * (FS_TRIES - 1), "retried");
    assert!(err.starts_with(&home.display().to_string()), "{err}");
    assert!(home.is_dir());
    assert!(exists(&db, &a).await);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{LogBuf, RunHandles, TurnGate};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// A `codex` that answers `--version` and logs any other call with its home;
    /// `logout` then runs `on_logout`.
    fn fake_cli(dir: &Path, on_logout: &str) -> (PathBuf, PathBuf) {
        let (bin, log) = (dir.join("codex"), dir.join("calls.log"));
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then echo 'codex-cli 0.177.1'; exit 0; fi\n\
             printf '%s|%s\\n' \"$*\" \"$CODEX_HOME\" >> '{}'\n\
             {on_logout}\n",
            log.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (bin, log)
    }

    fn calls(log: &Path) -> String {
        std::fs::read_to_string(log).unwrap_or_default()
    }

    /// A live Codex run `r1` on `account` (`sleep` stands in for its sidecar).
    async fn live(account: &str) -> RunRegistry {
        let mut child = tokio::process::Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            "r1".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: Some(account.into()),
                turn_gate: TurnGate::default(),
                generation: 0,
            },
        );
        registry
    }

    #[tokio::test]
    async fn an_account_a_live_run_uses_is_not_deleted() {
        let db = db().await;
        let root = scratch("in_use");
        let (a, home) = account(&db, &root, true).await;
        let (bin, log) = fake_cli(&root, "exit 0");
        set_codex_path(&db, &bin).await;

        let err = delete_inner(&db, &live(&a).await, &root, &a).await.unwrap_err();
        assert!(err.starts_with("codex_account_in_use: "), "{err}");
        assert!(home.join("auth.json").is_file());
        assert!(exists(&db, &a).await);
        assert_eq!(calls(&log), "", "not signed out");

        delete_inner(&db, &live("other").await, &root, &a).await.unwrap();
        assert!(!home.exists());
        assert!(!exists(&db, &a).await);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_signed_in_account_is_signed_out_under_its_home_first() {
        let db = db().await;
        let root = scratch("logout");
        let (a, home) = account(&db, &root, true).await;
        let (bin, log) = fake_cli(&root, "exit 0");
        set_codex_path(&db, &bin).await;

        remove_account(&db, &root, &a, NOW).await.unwrap();
        assert_eq!(calls(&log), format!("logout|{}\n", home.display()));
        assert!(!home.exists());
        assert!(!root.join(format!(".trash-{a}")).exists());
        assert!(!exists(&db, &a).await);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_failed_or_hung_logout_does_not_stop_the_delete() {
        for (name, on_logout) in [("logout_fails", "exit 1"), ("logout_hangs", "exec sleep 30")] {
            let db = db().await;
            let root = scratch(name);
            let (a, home) = account(&db, &root, true).await;
            let (bin, log) = fake_cli(&root, on_logout);
            set_codex_path(&db, &bin).await;

            let started = Instant::now();
            remove_account(&db, &root, &a, Duration::from_secs(1)).await.unwrap();
            assert!(started.elapsed() < Duration::from_secs(10), "{name}");
            assert!(calls(&log).starts_with("logout|"), "{name}");
            assert!(!home.exists(), "{name}");
            assert!(!exists(&db, &a).await, "{name}");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[tokio::test]
    async fn a_home_outside_the_root_is_not_signed_out() {
        let db = db().await;
        let root = scratch("outside_cli");
        let elsewhere = scratch("outside_cli_home");
        std::fs::write(elsewhere.join("auth.json"), "{}").unwrap();
        let (bin, log) = fake_cli(&root, "exit 0");
        set_codex_path(&db, &bin).await;
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('x', 'x', ?, 'c')")
            .bind(elsewhere.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();

        remove_account(&db, &root, "x", NOW).await.unwrap();
        assert_eq!(calls(&log), "", "no CLI call");
        assert!(elsewhere.join("auth.json").is_file());
        assert!(!exists(&db, "x").await);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[tokio::test]
    async fn an_account_never_signed_in_is_deleted_without_the_cli() {
        let db = db().await;
        let root = scratch("no_auth");
        let (a, home) = account(&db, &root, false).await;
        let (bin, log) = fake_cli(&root, "exit 0");
        set_codex_path(&db, &bin).await;

        remove_account(&db, &root, &a, NOW).await.unwrap();
        assert!(!log.exists(), "no CLI call");
        assert!(!home.exists());
        assert!(!exists(&db, &a).await);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn deleting_an_account_leaves_the_global_home_alone() {
        let db = db().await;
        let root = scratch("links");
        let global = root.join("global");
        std::fs::create_dir_all(global.join("prompts")).unwrap();
        std::fs::write(global.join("prompts/p.md"), "p").unwrap();
        std::fs::write(global.join("AGENTS.md"), "a").unwrap();
        let accounts = root.join("accounts");
        let a = create_account(&db, &accounts, Some(&global), "a").await.unwrap();
        assert!(std::fs::read_link(Path::new(&a.home_dir).join("prompts")).is_ok());

        remove_account(&db, &accounts, &a.id, NOW).await.unwrap();
        assert!(!Path::new(&a.home_dir).exists());
        assert_eq!(std::fs::read_to_string(global.join("prompts/p.md")).unwrap(), "p");
        assert_eq!(std::fs::read_to_string(global.join("AGENTS.md")).unwrap(), "a");
        let _ = std::fs::remove_dir_all(&root);
    }
}
