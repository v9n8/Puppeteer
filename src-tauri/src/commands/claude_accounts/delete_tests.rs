//! Deleting a Claude account: refusal while in use, sign-out, one transaction,
//! and the folder removed unless a run's transcript lives in it.
use super::super::{list_accounts, login_sessions, LoginSession};
use super::*;
use crate::runs::stdin_writer::SidecarInput;
use crate::runs::{LogBuf, RunHandles, TurnGate};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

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

/// `<tmp>/<name>/claude-accounts`, empty.
fn scratch(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("puppeteer_claude_delete_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("claude-accounts");
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
}

/// Account `id` whose config dir is `dir` (created), made at `created_at`.
async fn account_at(db: &Db, id: &str, dir: &Path, created_at: &str, is_default: bool) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".claude.json"), "{}").unwrap();
    sqlx::query(
        "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) \
         VALUES (?, ?, ?, 'unknown', ?, ?)",
    )
    .bind(id)
    .bind(id)
    .bind(dir.to_string_lossy().as_ref())
    .bind(is_default)
    .bind(created_at)
    .execute(db)
    .await
    .unwrap();
}

/// Managed account `id` under `root`.
async fn account(db: &Db, root: &Path, id: &str) -> PathBuf {
    let dir = root.join(id);
    account_at(db, id, &dir, "c", false).await;
    dir
}

async fn set_claude_path(db: &Db, path: &Path) {
    // The migrations seed `claude_path`, so the row is updated, not inserted.
    let done = sqlx::query("UPDATE settings SET value = ? WHERE key = 'claude_path'")
        .bind(path.to_string_lossy().as_ref())
        .execute(db)
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

/// No CLI there: a logout fails before any spawn, on every OS.
async fn no_cli(db: &Db, root: &Path) {
    set_claude_path(db, &root.join("missing-claude")).await;
}

async fn exists(db: &Db, id: &str) -> bool {
    list_accounts(db).await.unwrap().iter().any(|a| a.id == id)
}

async fn account_of(db: &Db, table: &str, id: &str) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>(&format!("SELECT claude_account_id FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

/// No live run.
fn idle() -> RunRegistry {
    crate::runs::new_registry()
}

/// A live Claude run `r1` on `account` (a Node echo stands in for its sidecar).
async fn live(account: &str) -> RunRegistry {
    let (mut child, _echo) = crate::runs::stand_in::spawn_echo().await;
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let registry = idle();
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
            claude_account_id: Some(account.into()),
            codex_account_id: None,
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );
    registry
}

/// A login in flight for `id`, as `login_claude_account` registers it.
fn login_in_flight(id: &str) -> Arc<LoginSession> {
    let session = Arc::new(LoginSession { stdin: Mutex::new(None), cancel: tokio::sync::Notify::new() });
    login_sessions().lock().unwrap().insert(id.to_string(), session.clone());
    session
}

/// Whether the login was told to cancel (a `notify_one` leaves a permit).
async fn cancelled(session: &LoginSession) -> bool {
    tokio::time::timeout(Duration::from_millis(50), session.cancel.notified()).await.is_ok()
}

const NOW: Duration = Duration::from_secs(5);

#[test]
fn only_a_folder_of_the_root_is_managed() {
    let root = Path::new("data").join("claude-accounts");
    assert!(is_managed(&root, &root.join("a")));
    assert!(!is_managed(&root, &root.join("..").join("x")));
    assert!(!is_managed(&root, &root.join("a").join("b")));
    assert!(!is_managed(&root, &Path::new("other").join("a")));
    assert!(!is_managed(&root, Path::new("")));
}

#[tokio::test]
async fn an_account_a_live_run_uses_is_not_touched() {
    let db = db().await;
    let root = scratch("in_use");
    let id = format!("in-use-{}", uuid::Uuid::new_v4());
    let dir = account(&db, &root, &id).await;
    #[cfg(unix)]
    let log = {
        let (bin, log) = unix::fake_cli(&root, "exit 0");
        set_claude_path(&db, &bin).await;
        log
    };
    let session = login_in_flight(&id);

    let err = delete_inner(&db, &live(&id).await, &root, &id, None).await.unwrap_err();
    assert!(err.starts_with("claude_account_in_use: "), "{err}");
    assert!(dir.join(".claude.json").is_file());
    assert!(exists(&db, &id).await);
    assert!(!cancelled(&session).await, "the login goes on");
    #[cfg(unix)]
    assert_eq!(unix::calls(&log), "", "not signed out");
    login_sessions().lock().unwrap().remove(&id);
    cleanup(&root);
}

#[tokio::test]
async fn a_run_on_another_account_does_not_stop_the_delete() {
    let db = db().await;
    let root = scratch("other_run");
    let id = format!("other-run-{}", uuid::Uuid::new_v4());
    let dir = account(&db, &root, &id).await;
    no_cli(&db, &root).await;
    let session = login_in_flight(&id);

    delete_inner(&db, &live("other").await, &root, &id, None).await.unwrap();
    assert!(!dir.exists());
    assert!(!exists(&db, &id).await);
    assert!(cancelled(&session).await, "the login in flight is cancelled");
    login_sessions().lock().unwrap().remove(&id);
    cleanup(&root);
}

#[tokio::test]
async fn delete_goes_on_without_a_cli() {
    let db = db().await;
    let root = scratch("no_cli");
    let dir = account(&db, &root, "a").await;
    no_cli(&db, &root).await;
    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    assert!(!dir.exists());
    assert!(!exists(&db, "a").await);
    cleanup(&root);
}

#[tokio::test]
async fn the_folder_goes_but_the_global_config_it_links_to_stays() {
    if !crate::commands::project_links::symlinks_or_skip("the_folder_goes_but_the_global_config_it_links_to_stays") {
        return;
    }
    let db = db().await;
    let root = scratch("links");
    let global = root.parent().unwrap().join("dot-claude");
    std::fs::create_dir_all(global.join("skills/s")).unwrap();
    std::fs::write(global.join("skills/s/SKILL.md"), "s").unwrap();
    std::fs::write(global.join("settings.json"), "{}").unwrap();
    let dir = account(&db, &root, "a").await;
    std::fs::write(dir.join(".credentials.json"), "{}").unwrap();
    std::fs::create_dir_all(dir.join("projects")).unwrap();
    for entry in ["skills", "settings.json"] {
        crate::commands::project_links::create_symlink(&global.join(entry), &dir.join(entry)).unwrap();
    }
    no_cli(&db, &root).await;

    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    assert!(!dir.exists());
    assert_eq!(std::fs::read_to_string(global.join("skills/s/SKILL.md")).unwrap(), "s");
    assert_eq!(std::fs::read_to_string(global.join("settings.json")).unwrap(), "{}");
    cleanup(&root);
}

#[tokio::test]
async fn a_folder_holding_a_runs_transcript_is_kept() {
    let db = db().await;
    let root = scratch("transcript");
    let dir = account(&db, &root, "a").await;
    let transcript = dir.join("projects").join("x").join("r1.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}\n").unwrap();
    sqlx::query("UPDATE runs SET claude_account_id = 'a', transcript_path = ? WHERE id = 'r1'")
        .bind(transcript.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    no_cli(&db, &root).await;

    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    assert!(transcript.is_file(), "the run can still resume");
    assert!(!exists(&db, "a").await);
    assert_eq!(account_of(&db, "runs", "r1").await, None);
    cleanup(&root);
}

#[tokio::test]
async fn a_folder_outside_the_root_is_left_alone() {
    let db = db().await;
    let root = scratch("outside");
    let elsewhere = root.parent().unwrap().join("elsewhere").join("x");
    account_at(&db, "x", &elsewhere, "c", false).await;
    no_cli(&db, &root).await;

    remove_account(&db, &idle(), &root, "x", NOW, None).await.unwrap();
    assert!(elsewhere.join(".claude.json").is_file());
    assert!(!exists(&db, "x").await);
    cleanup(&root);
}

#[tokio::test]
async fn a_failed_row_delete_rolls_everything_back() {
    let db = db().await;
    let root = scratch("rollback");
    let dir = account(&db, &root, "a").await;
    for table in ["projects", "runs"] {
        sqlx::query(&format!("UPDATE {table} SET claude_account_id = 'a'")).execute(&db).await.unwrap();
    }
    sqlx::query("CREATE TRIGGER t BEFORE DELETE ON claude_accounts BEGIN SELECT RAISE(ABORT, 'boom'); END")
        .execute(&db)
        .await
        .unwrap();
    no_cli(&db, &root).await;

    let err = remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(account_of(&db, "projects", "p1").await.as_deref(), Some("a"));
    assert_eq!(account_of(&db, "runs", "r1").await.as_deref(), Some("a"));
    assert!(exists(&db, "a").await);
    assert!(dir.join(".claude.json").is_file());
    cleanup(&root);
}

#[tokio::test]
async fn deleting_the_default_makes_the_oldest_left_the_default() {
    let db = db().await;
    let root = scratch("default");
    account_at(&db, "a", &root.join("a"), "2026-01-01", true).await;
    account_at(&db, "c", &root.join("c"), "2026-03-01", false).await;
    account_at(&db, "b", &root.join("b"), "2026-02-01", false).await;
    no_cli(&db, &root).await;

    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    let left = list_accounts(&db).await.unwrap();
    let defaults: Vec<_> = left.iter().filter(|a| a.is_default).map(|a| a.id.as_str()).collect();
    assert_eq!(defaults, ["b"]);
    cleanup(&root);
}

#[tokio::test]
async fn with_no_default_deleting_an_account_makes_none_up() {
    let db = db().await;
    let root = scratch("no_default");
    account_at(&db, "a", &root.join("a"), "2026-01-01", false).await;
    account_at(&db, "b", &root.join("b"), "2026-02-01", false).await;
    no_cli(&db, &root).await;

    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    let left = list_accounts(&db).await.unwrap();
    assert_eq!(left.len(), 1);
    assert!(left.iter().all(|a| !a.is_default), "projects stay on the global login");
    cleanup(&root);
}

#[tokio::test]
async fn a_folder_that_cannot_go_is_retried_then_left_with_the_row_gone() {
    let db = db().await;
    let root = scratch("locked");
    account(&db, &root, "a").await;
    // A file where the folder is: the removal fails on every OS.
    std::fs::remove_dir_all(root.join("a")).unwrap();
    std::fs::write(root.join("a"), "").unwrap();

    let started = Instant::now();
    remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
    assert!(started.elapsed() >= FS_GAP * (FS_TRIES - 1), "retried");
    assert!(root.join("a").is_file());
    assert!(!exists(&db, "a").await);
    cleanup(&root);
}

/// Another writer holds the write lock when the account row goes: the delete waits for it
/// instead of failing with "database is locked" after the account was already signed out.
#[tokio::test]
async fn deleting_the_row_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    let root = scratch("concurrent_writer");
    account(&app.db, &root, "acc").await;
    app.exec("INSERT INTO projects (id, name, path, created_at, claude_account_id) VALUES ('p1', 'a', '/a', 'c', 'acc')").await;
    app.exec("INSERT INTO runs (id, project_id, type, created_at, claude_account_id) VALUES ('r1', 'p1', 'session', 'c', 'acc')").await;

    app.under_concurrent_writer(delete_account_row(&app.db, "acc", None)).await.unwrap();
    assert!(!exists(&app.db, "acc").await);
    assert_eq!(account_of(&app.db, "projects", "p1").await, None);
    assert_eq!(account_of(&app.db, "runs", "r1").await, None);
    app.close().await;
    cleanup(&root);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A `claude` that logs each call with its config dir, outside any account
    /// folder; `auth logout` then runs `on_logout`.
    pub(super) fn fake_cli(root: &Path, on_logout: &str) -> (PathBuf, PathBuf) {
        let base = root.parent().unwrap();
        let (bin, log) = (base.join("claude"), base.join("calls.log"));
        let script = format!(
            "#!/bin/sh\n\
             printf '%s|%s\\n' \"$*\" \"$CLAUDE_CONFIG_DIR\" >> '{}'\n\
             {on_logout}\n",
            log.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (bin, log)
    }

    pub(super) fn calls(log: &Path) -> String {
        std::fs::read_to_string(log).unwrap_or_default()
    }

    #[tokio::test]
    async fn the_account_is_signed_out_under_its_folder_first() {
        let db = db().await;
        let root = scratch("logout");
        let dir = account(&db, &root, "a").await;
        let (bin, log) = fake_cli(&root, "exit 0");
        set_claude_path(&db, &bin).await;

        remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
        assert_eq!(calls(&log), format!("auth logout|{}\n", dir.display()));
        assert!(!dir.exists());
        assert!(!exists(&db, "a").await);
        cleanup(&root);
    }

    #[tokio::test]
    async fn a_failed_or_hung_logout_does_not_stop_the_delete() {
        // The first spawn probes the login shell (up to 10 s, `runs::shell_env`): done
        // here, so the clock below times only the logout.
        tokio::task::spawn_blocking(crate::runs::sidecar::augmented_path).await.unwrap();
        for (name, on_logout) in [("logout_fails", "exit 1"), ("logout_hangs", "exec sleep 30")] {
            let db = db().await;
            let root = scratch(name);
            let dir = account(&db, &root, "a").await;
            let (bin, log) = fake_cli(&root, on_logout);
            set_claude_path(&db, &bin).await;

            let started = Instant::now();
            remove_account(&db, &idle(), &root, "a", Duration::from_secs(1), None).await.unwrap();
            assert!(started.elapsed() < Duration::from_secs(10), "{name}");
            assert!(calls(&log).starts_with("auth logout|"), "{name}");
            assert!(!dir.exists(), "{name}");
            assert!(!exists(&db, "a").await, "{name}");
            cleanup(&root);
        }
    }

    #[tokio::test]
    async fn a_session_started_during_the_logout_keeps_the_account() {
        let db = db().await;
        let root = scratch("late_run");
        let dir = account(&db, &root, "a").await;
        let (bin, log) = fake_cli(&root, "sleep 2");
        set_claude_path(&db, &bin).await;
        // The run is up beforehand; it only enters the registry mid-logout.
        let pending = live("a").await;
        let registry = idle();
        let starter = {
            let registry = registry.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let run = pending.lock().await.remove("r1").unwrap();
                registry.lock().await.insert("r1".to_string(), run);
            })
        };

        let err = remove_account(&db, &registry, &root, "a", NOW, None).await.unwrap_err();
        starter.await.unwrap();
        assert!(err.starts_with("claude_account_in_use: "), "{err}");
        assert!(calls(&log).starts_with("auth logout|"), "signed out first");
        let kept = list_accounts(&db).await.unwrap().into_iter().find(|x| x.id == "a").expect("kept");
        assert_eq!(kept.status, "needs_login", "shown as signed out");
        assert!(dir.join(".claude.json").is_file());
        cleanup(&root);
    }

    #[tokio::test]
    async fn a_link_in_the_folders_place_is_not_signed_out() {
        let db = db().await;
        let root = scratch("link_dir");
        let target = root.parent().unwrap().join("other-config");
        account_at(&db, "a", &target, "c", false).await;
        sqlx::query("UPDATE claude_accounts SET config_dir = ? WHERE id = 'a'")
            .bind(root.join("a").to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        std::os::unix::fs::symlink(&target, root.join("a")).unwrap();
        let (bin, log) = fake_cli(&root, "exit 0");
        set_claude_path(&db, &bin).await;

        remove_account(&db, &idle(), &root, "a", NOW, None).await.unwrap();
        assert!(!log.exists(), "no CLI call");
        assert!(target.join(".claude.json").is_file());
        assert!(!exists(&db, "a").await);
        cleanup(&root);
    }

    #[tokio::test]
    async fn a_folder_outside_the_root_is_not_signed_out() {
        let db = db().await;
        let root = scratch("outside_cli");
        let elsewhere = root.parent().unwrap().join("elsewhere").join("x");
        account_at(&db, "x", &elsewhere, "c", false).await;
        let (bin, log) = fake_cli(&root, "exit 0");
        set_claude_path(&db, &bin).await;

        remove_account(&db, &idle(), &root, "x", NOW, None).await.unwrap();
        assert!(!log.exists(), "no CLI call");
        assert!(elsewhere.join(".claude.json").is_file());
        assert!(!exists(&db, "x").await);
        cleanup(&root);
    }
}

/// Account `id` with `status`, made at `created_at`; its folder is not created (only the row matters).
async fn row(db: &Db, id: &str, status: &str, created_at: &str, is_default: bool) {
    sqlx::query(
        "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(format!("L-{id}"))
    .bind(format!("dir-{id}"))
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
    let preview = crate::commands::account_default::next_default(&db, Engine::Claude, "a").await.unwrap().unwrap();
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

/// A project pinned between the preview and the delete: the delete refuses
/// (early, before the login is cancelled, and in its transaction) and writes nothing.
#[tokio::test]
async fn a_stale_preview_deletes_nothing() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("stale_preview");
    row(&db, "a", "ready", "1", true).await;
    row(&db, "b", "ready", "2", false).await;
    let preview = preview_inner(&db, &idle(), Engine::Claude, "a").await.unwrap();
    assert!(preview.items.iter().any(|i| i.id == "default_claude_account"));
    sqlx::query("UPDATE projects SET claude_account_id = 'a' WHERE id = 'p1'").execute(&db).await.unwrap();
    let session = login_in_flight("a");

    let early = delete_inner(&db, &idle(), &root, "a", Some(&preview.fingerprint)).await.unwrap_err();
    let in_tx = delete_account_row(&db, "a", Some(&preview.fingerprint)).await.unwrap_err();
    for err in [early, in_tx] {
        assert!(err.starts_with("impact_changed: "), "{err}");
    }
    assert!(!cancelled(&session).await, "the login goes on");
    assert!(exists(&db, "a").await);
    assert_eq!(account_of(&db, "projects", "p1").await.as_deref(), Some("a"));
    assert_eq!(default_id(&db).await.as_deref(), Some("a"));

    let fresh = preview_inner(&db, &idle(), Engine::Claude, "a").await.unwrap();
    let deleted = delete_account_row(&db, "a", Some(&fresh.fingerprint)).await.unwrap();
    assert_eq!(deleted.plan, fresh, "the plan applied is the one previewed");
    assert_eq!(account_of(&db, "projects", "p1").await, None);
    assert_eq!(default_id(&db).await.as_deref(), Some("b"));
    login_sessions().lock().unwrap().remove("a");
    cleanup(&root);
}

/// A live run: the preview says blocked, and the delete still refuses with its code.
#[tokio::test]
async fn a_live_run_blocks_the_preview_and_the_delete() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("live_preview");
    let id = format!("live-preview-{}", uuid::Uuid::new_v4());
    account(&db, &root, &id).await;
    sqlx::query("UPDATE projects SET claude_account_id = ? WHERE id = 'p1'").bind(&id).execute(&db).await.unwrap();
    let registry = live(&id).await;

    let preview = preview_inner(&db, &registry, Engine::Claude, &id).await.unwrap();
    assert!(preview.blocked);
    let err = delete_inner(&db, &registry, &root, &id, Some(&preview.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("claude_account_in_use: "), "{err}");
    assert!(exists(&db, &id).await);
    assert_eq!(account_of(&db, "projects", "p1").await.as_deref(), Some(id.as_str()));
    cleanup(&root);
}

/// A start or resume that resolved the account but is not registered yet: the
/// preview says blocked and the delete refuses before any side effect.
#[tokio::test]
async fn a_starting_run_blocks_the_preview_and_the_delete() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("starting");
    let id = format!("starting-{}", uuid::Uuid::new_v4());
    let dir = account(&db, &root, &id).await;
    let registry = idle();
    let launch = crate::runs::claim::take(&registry, "r1").await.unwrap();
    launch.set_accounts(Some(id.as_str()), None);

    assert!(preview_inner(&db, &registry, Engine::Claude, &id).await.unwrap().blocked);
    let err = delete_inner(&db, &registry, &root, &id, None).await.unwrap_err();
    assert!(err.starts_with("claude_account_in_use: "), "{err}");
    assert!(dir.join(".claude.json").is_file());
    assert!(exists(&db, &id).await);
    drop(launch);
    assert!(!preview_inner(&db, &registry, Engine::Claude, &id).await.unwrap().blocked);
    cleanup(&root);
}

/// The plan changed after the logout already ran: the transaction refuses, and
/// the account stays with its folder, shown as needing a login.
#[tokio::test]
async fn a_stale_preview_after_the_logout_keeps_the_account_signed_out() {
    use crate::commands::account_delete_impact::preview_inner;
    let db = db().await;
    let root = scratch("stale_after_logout");
    let dir = account(&db, &root, "a").await;
    no_cli(&db, &root).await;
    let preview = preview_inner(&db, &idle(), Engine::Claude, "a").await.unwrap();
    sqlx::query("UPDATE projects SET claude_account_id = 'a' WHERE id = 'p1'").execute(&db).await.unwrap();

    let err = remove_account(&db, &idle(), &root, "a", NOW, Some(&preview.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed: "), "{err}");
    assert!(exists(&db, "a").await);
    assert!(dir.join(".claude.json").is_file(), "the folder stays");
    let status: String = sqlx::query_scalar("SELECT status FROM claude_accounts WHERE id = 'a'").fetch_one(&db).await.unwrap();
    assert_eq!(status, STATUS_NEEDS_LOGIN);
    cleanup(&root);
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
    pinned_schedule(&db, "s1", "claude", "a").await;
    pinned_schedule(&db, "s3", "codex", "a").await;
    let preview = preview_inner(&db, &idle(), Engine::Claude, "a").await.unwrap();
    assert!(preview.items.iter().any(|i| i.id == "s1"), "{:#?}", preview.items);
    pinned_schedule(&db, "s4", "claude", "a").await;
    let err = delete_account_row(&db, "a", Some(&preview.fingerprint)).await.unwrap_err();
    assert!(err.starts_with("impact_changed: "), "{err}");
    assert_eq!(schedule_pin(&db, "s1").await.as_deref(), Some("a"));

    let fresh = preview_inner(&db, &idle(), Engine::Claude, "a").await.unwrap();
    delete_account_row(&db, "a", Some(&fresh.fingerprint)).await.unwrap();
    assert_eq!((schedule_pin(&db, "s1").await, schedule_pin(&db, "s4").await), (None, None));
    assert_eq!(schedule_pin(&db, "s3").await.as_deref(), Some("a"), "another engine's pin");
}
