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

/// No live run.
fn idle() -> RunRegistry {
    crate::runs::new_registry()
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

    remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap();
    assert!(!home.exists());
    assert!(!root.join(format!(".trash-{a}")).exists());
    assert_eq!(account_of(&db, "projects", "p1").await, None);
    assert_eq!(account_of(&db, "runs", "r1").await, None);
    let left = list_accounts(&db).await.unwrap();
    assert_eq!(left.iter().find(|x| x.is_default).map(|x| &x.id), Some(&b.id), "the oldest left takes over");
    remove_account(&db, &idle(), &root, &b.id, NOW, None).await.unwrap();
    remove_account(&db, &idle(), &root, &c.id, NOW, None).await.unwrap();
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
    remove_account(&db, &idle(), &root, "x", NOW, None).await.unwrap();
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
        remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap();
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

    let err = remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap_err();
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
    let err = remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap_err();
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

        let err = delete_inner(&db, &live(&a).await, &root, &a, None).await.unwrap_err();
        assert!(err.starts_with("codex_account_in_use: "), "{err}");
        assert!(home.join("auth.json").is_file());
        assert!(exists(&db, &a).await);
        assert_eq!(calls(&log), "", "not signed out");

        delete_inner(&db, &live("other").await, &root, &a, None).await.unwrap();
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

        remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap();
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
            remove_account(&db, &idle(), &root, &a, Duration::from_secs(1), None).await.unwrap();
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

        remove_account(&db, &idle(), &root, "x", NOW, None).await.unwrap();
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

        remove_account(&db, &idle(), &root, &a, NOW, None).await.unwrap();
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

        remove_account(&db, &idle(), &accounts, &a.id, NOW, None).await.unwrap();
        assert!(!Path::new(&a.home_dir).exists());
        assert_eq!(std::fs::read_to_string(global.join("prompts/p.md")).unwrap(), "p");
        assert_eq!(std::fs::read_to_string(global.join("AGENTS.md")).unwrap(), "a");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Account `id` with `status`, made at `created_at`; its home is not created (only the row matters).
async fn row(db: &Db, id: &str, status: &str, created_at: &str, is_default: bool) {
    sqlx::query(
        "INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(format!("L-{id}"))
    .bind(format!("home-{id}"))
    .bind(status)
    .bind(is_default)
    .bind(created_at)
    .execute(db)
    .await
    .unwrap();
}

async fn default_id(db: &Db) -> Option<String> {
    list_accounts(db).await.unwrap().into_iter().find(|a| a.is_default).map(|a| a.id)
}

#[tokio::test]
async fn a_deleted_default_hands_over_to_the_oldest_ready_account() {
    let db = db().await;
    row(&db, "a", "ready", "1", true).await;
    row(&db, "b", "needs_login", "2", false).await;
    row(&db, "c", "ready", "3", false).await;
    row(&db, "d", "ready", "4", false).await;
    delete_account_row(&db, "a", None).await.unwrap();
    assert_eq!(default_id(&db).await.as_deref(), Some("c"), "a signed-out account is passed over");
}

#[tokio::test]
async fn with_no_ready_account_the_oldest_takes_over() {
    let db = db().await;
    row(&db, "a", "ready", "1", true).await;
    row(&db, "c", "unknown", "3", false).await;
    row(&db, "b", "needs_login", "2", false).await;
    delete_account_row(&db, "a", None).await.unwrap();
    assert_eq!(default_id(&db).await.as_deref(), Some("b"));
}

#[tokio::test]
async fn the_hand_over_is_the_account_next_default_names() {
    let db = db().await;
    row(&db, "a", "ready", "1", true).await;
    row(&db, "b", "needs_login", "2", false).await;
    row(&db, "c", "ready", "3", false).await;
    let preview = crate::commands::account_default::next_default(&db, Engine::Codex, "a").await.unwrap().unwrap();
    let change = delete_account_row(&db, "a", None).await.unwrap().change.expect("the default moved");
    assert_eq!(change.to_id(), Some(preview.id.as_str()));
    assert_eq!(default_id(&db).await, Some(preview.id));
}

#[tokio::test]
async fn deleting_another_account_announces_nothing() {
    let db = db().await;
    row(&db, "a", "needs_login", "1", true).await;
    row(&db, "b", "ready", "2", false).await;
    assert_eq!(delete_account_row(&db, "b", None).await.unwrap().change, None);
    assert_eq!(default_id(&db).await.as_deref(), Some("a"));
}

#[tokio::test]
async fn deleting_the_last_account_leaves_no_default() {
    let db = db().await;
    row(&db, "a", "ready", "1", true).await;
    let change = delete_account_row(&db, "a", None).await.unwrap().change.expect("the default went");
    assert_eq!(change.to_id(), None);
    assert_eq!(default_id(&db).await, None);
}

/// Another writer holds the write lock when the account row goes: the delete waits for it
/// (BEGIN IMMEDIATE) instead of failing with "database is locked" mid-delete.
#[tokio::test]
async fn deleting_the_row_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    row(&app.db, "acc", "ready", "1", true).await;
    row(&app.db, "b", "ready", "2", false).await;

    let change = app.under_concurrent_writer(delete_account_row(&app.db, "acc", None)).await.unwrap();
    assert_eq!(change.change.and_then(|c| c.to_id().map(str::to_string)).as_deref(), Some("b"));
    assert!(!exists(&app.db, "acc").await);
    app.close().await;
}

/// A project pinned between the preview and the delete: the delete refuses
/// (early, before the home moves, and in its transaction) and writes nothing.
#[tokio::test]
async fn a_stale_preview_deletes_nothing() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("stale_preview");
    let (a, home) = account(&db, &root, false).await;
    row(&db, "b", "ready", "2", false).await;
    let preview = preview_inner(&db, &crate::runs::new_registry(), Engine::Codex, &a).await.unwrap();
    sqlx::query("UPDATE projects SET codex_account_id = ? WHERE id = 'p1'").bind(&a).execute(&db).await.unwrap();

    let early = delete_inner(&db, &crate::runs::new_registry(), &root, &a, Some(&preview.fingerprint)).await.unwrap_err();
    let in_tx = remove_account(&db, &idle(), &root, &a, NOW, Some(&preview.fingerprint)).await.unwrap_err();
    for err in [early, in_tx] {
        assert!(err.starts_with("impact_changed: "), "{err}");
    }
    assert!(home.is_dir(), "the home is back in place");
    assert!(exists(&db, &a).await);
    assert_eq!(account_of(&db, "projects", "p1").await.as_deref(), Some(a.as_str()));
    assert_eq!(default_id(&db).await.as_deref(), Some(a.as_str()));

    let fresh = preview_inner(&db, &crate::runs::new_registry(), Engine::Codex, &a).await.unwrap();
    let deleted = remove_account(&db, &idle(), &root, &a, NOW, Some(&fresh.fingerprint)).await.unwrap();
    assert_eq!(deleted.plan, fresh, "the plan applied is the one previewed");
    assert!(!home.exists());
    assert_eq!(account_of(&db, "projects", "p1").await, None);
    assert_eq!(default_id(&db).await.as_deref(), Some("b"));
    let _ = std::fs::remove_dir_all(&root);
}

/// The plan changed after the logout already ran: the transaction refuses, the
/// home moves back, and the account stays, shown as needing a login.
#[tokio::test]
async fn a_stale_preview_after_the_logout_keeps_the_account_signed_out() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("stale_after_logout");
    set_codex_path(&db, &root.join("missing-codex")).await;
    let (a, home) = account(&db, &root, true).await;
    let preview = preview_inner(&db, &crate::runs::new_registry(), Engine::Codex, &a).await.unwrap();
    sqlx::query("UPDATE projects SET codex_account_id = ? WHERE id = 'p1'").bind(&a).execute(&db).await.unwrap();

    let err = remove_account(&db, &idle(), &root, &a, NOW, Some(&preview.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed: "), "{err}");
    assert!(home.join("auth.json").is_file(), "the home is back in place");
    assert!(!root.join(format!(".trash-{a}")).exists());
    assert!(exists(&db, &a).await);
    let status: String = sqlx::query_scalar("SELECT status FROM codex_accounts WHERE id = ?").bind(&a).fetch_one(&db).await.unwrap();
    assert_eq!(status, "needs_login");
    let _ = std::fs::remove_dir_all(&root);
}

/// A start or resume that resolved the account but is not registered yet: the
/// preview says blocked and the delete refuses, home and row kept.
#[tokio::test]
async fn an_account_a_starting_run_uses_is_not_deleted() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("starting");
    let (a, home) = account(&db, &root, false).await;
    let registry = idle();
    let launch = crate::runs::claim::take(&registry, "r1").await.unwrap();
    launch.set_accounts(None, Some(a.as_str()));

    assert!(preview_inner(&db, &registry, Engine::Codex, &a).await.unwrap().blocked);
    let err = delete_inner(&db, &registry, &root, &a, None).await.unwrap_err();
    assert!(err.starts_with("codex_account_in_use: "), "{err}");
    assert!(home.is_dir());
    assert!(exists(&db, &a).await);
    drop(launch);
    assert!(!preview_inner(&db, &registry, Engine::Codex, &a).await.unwrap().blocked);
    let _ = std::fs::remove_dir_all(&root);
}

/// A session that starts on the account after the early check (during the
/// logout): the late check refuses before the home moves, and the account
/// stays, shown as needing a login. `remove_account` is what runs after the
/// early check, so calling it with the run already claimed is that case
/// without a fake CLI (no CLI there: the logout fails before any spawn).
#[tokio::test]
async fn a_session_started_during_the_logout_keeps_the_account() {
    let db = db().await;
    let root = scratch("late_start");
    set_codex_path(&db, &root.join("missing-codex")).await;
    let (a, home) = account(&db, &root, true).await;
    let registry = idle();
    let launch = crate::runs::claim::take(&registry, "r1").await.unwrap();
    launch.set_accounts(None, Some(a.as_str()));

    let err = remove_account(&db, &registry, &root, &a, NOW, None).await.unwrap_err();
    assert!(err.starts_with("codex_account_in_use: "), "{err}");
    assert!(home.join("auth.json").is_file(), "the home stays in place");
    assert!(!root.join(format!(".trash-{a}")).exists());
    assert!(exists(&db, &a).await);
    let status: String = sqlx::query_scalar("SELECT status FROM codex_accounts WHERE id = ?").bind(&a).fetch_one(&db).await.unwrap();
    assert_eq!(status, "needs_login");
    drop(launch);
    let _ = std::fs::remove_dir_all(&root);
}

/// Schedule `id` of `engine` in p1, pinned to account `pin`.
async fn pinned_schedule(db: &Db, id: &str, engine: &str, pin: &str) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, account_id, timing, created_at, updated_at) \
         VALUES (?, 'p1', ?, 'p', ?, ?, '{}', 'c', 'c')",
    )
    .bind(id)
    .bind(id)
    .bind(engine)
    .bind(pin)
    .execute(db)
    .await
    .unwrap();
}

async fn schedule_pin(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT account_id FROM schedules WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

/// A schedule pinned to the account follows the default after the delete, in its
/// transaction; one of the other engine keeps its pin; one pinned after the preview
/// makes the delete refuse and write nothing.
#[tokio::test]
async fn a_delete_clears_the_schedules_pinned_to_it() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    row(&db, "a", "ready", "1", true).await;
    row(&db, "b", "ready", "2", false).await;
    pinned_schedule(&db, "s1", "codex", "a").await;
    pinned_schedule(&db, "s3", "claude", "a").await;
    let preview = preview_inner(&db, &idle(), Engine::Codex, "a").await.unwrap();
    assert!(preview.items.iter().any(|i| i.id == "s1"), "{:#?}", preview.items);
    pinned_schedule(&db, "s4", "codex", "a").await;
    let err = delete_account_row(&db, "a", Some(&preview.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed: "), "{err}");
    assert_eq!(schedule_pin(&db, "s1").await.as_deref(), Some("a"));

    let fresh = preview_inner(&db, &idle(), Engine::Codex, "a").await.unwrap();
    delete_account_row(&db, "a", Some(&fresh.fingerprint)).await.unwrap();
    assert_eq!((schedule_pin(&db, "s1").await, schedule_pin(&db, "s4").await), (None, None));
    assert_eq!(schedule_pin(&db, "s3").await.as_deref(), Some("a"), "another engine's pin");
}
