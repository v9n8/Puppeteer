//! The sign-in check before the first run, against a migrated in-memory
//! database and fake CLIs (never a real one): a saved `needs_login` account
//! answers without a CLI, the CLI's own answer decides the rest, and a check
//! that cannot run is "could not check".

use super::*;
use crate::commands::models::fixtures::memory_db;
use crate::storage_cleanup::fs_safe::tests::temp_dir;
use std::path::{Path, PathBuf};

async fn set_path(db: &Db, engine: &str, path: &Path) {
    // The migrations seed both paths, so the row is updated, not inserted.
    let done = sqlx::query("UPDATE settings SET value = ? WHERE key = ?")
        .bind(path.to_string_lossy().as_ref())
        .bind(format!("{engine}_path"))
        .execute(db)
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

/// No CLI there: any check that runs one fails before a spawn, on every OS.
async fn no_cli(db: &Db, engine: &str) -> PathBuf {
    let dir = temp_dir("sign-in-no-cli");
    set_path(db, engine, &dir.join(format!("missing-{engine}"))).await;
    dir
}

async fn account(db: &Db, engine: &str, id: &str, dir: &str, status: &str) {
    let sql = if engine == "codex" {
        "INSERT INTO codex_accounts (id, label, home_dir, status, created_at) VALUES (?, ?, ?, ?, 'c')"
    } else {
        "INSERT INTO claude_accounts (id, label, config_dir, status, created_at) VALUES (?, ?, ?, ?, 'c')"
    };
    sqlx::query(sql).bind(id).bind(id).bind(dir).bind(status).execute(db).await.unwrap();
}

async fn status_of(db: &Db, engine: &str, id: &str) -> (String, Option<String>) {
    sqlx::query_as(&format!("SELECT status, last_checked_at FROM {engine}_accounts WHERE id = ?"))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_needs_login_account_is_signed_out_without_running_the_cli() {
    for engine in ["claude", "codex"] {
        let db = memory_db().await;
        let root = no_cli(&db, engine).await;
        // A CLI that ran would fail (none there): the answer comes from the row.
        account(&db, engine, "a1", &root.join("a1").to_string_lossy(), "needs_login").await;
        let before = status_of(&db, engine, "a1").await;

        assert_eq!(check(&db, engine, Some("a1")).await, Ok(Some(false)), "{engine}");
        assert_eq!(status_of(&db, engine, "a1").await, before, "{engine}: read only");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn a_check_that_cannot_run_is_could_not_check() {
    for engine in ["claude", "codex"] {
        let db = memory_db().await;
        let root = no_cli(&db, engine).await;
        account(&db, engine, "a1", &root.join("a1").to_string_lossy(), "ready").await;

        assert_eq!(check(&db, engine, None).await, Ok(None), "{engine}: global login, no CLI");
        assert_eq!(check(&db, engine, Some("a1")).await, Ok(None), "{engine}: account, no CLI");
        assert_eq!(check(&db, engine, Some("gone")).await, Ok(None), "{engine}: no such account");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn an_unknown_engine_is_refused() {
    let db = memory_db().await;
    for engine in ["gemini", "", "Claude"] {
        assert!(check(&db, engine, None).await.is_err(), "{engine:?}");
    }
}

#[test]
fn only_codex_saying_so_is_signed_out() {
    assert_eq!(codex_answer(true, "Logged in using ChatGPT\n"), Ok(true));
    assert_eq!(codex_answer(false, "Not logged in\n"), Ok(false));
    assert_eq!(codex_answer(true, "\n  Not logged in\n"), Ok(false));
    // Signed in by its text, but the command failed: no answer.
    assert!(codex_answer(false, "Logged in using ChatGPT").is_err());
    assert!(codex_answer(false, "Error: failed to load config.toml").is_err());
    assert!(codex_answer(true, "").is_err());
}

#[test]
fn the_command_stays_off_the_remote_allow_list() {
    assert!(!crate::remote::command::ALLOW_LIST.contains(&"check_engine_sign_in"), "desktop-only");
    assert!(
        include_str!("../handlers.rs").contains("crate::commands::sign_in_check::check_engine_sign_in,"),
        "not registered"
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fake CLI at `<dir>/<engine>` that logs each call (its args and the
    /// login dir it got) to `<dir>/calls.log`, then prints `out` and exits
    /// with `code`. Codex answers `--version` first, as the real lookup asks.
    fn fake_cli(dir: &Path, engine: &str, out: &str, code: i32) -> (PathBuf, PathBuf) {
        let (bin, log) = (dir.join(engine), dir.join("calls.log"));
        let env = if engine == "codex" { "CODEX_HOME" } else { "CLAUDE_CONFIG_DIR" };
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then echo 'codex-cli 0.177.1'; exit 0; fi\n\
             printf '%s|%s\\n' \"$*\" \"${env}\" >> '{log}'\n\
             printf '%s\\n' '{out}'\n\
             exit {code}\n",
            log = log.display(),
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (bin, log)
    }

    fn calls(log: &Path) -> String {
        std::fs::read_to_string(log).unwrap_or_default()
    }

    /// The answer of `check(engine, account)` with a fake CLI printing `out`.
    async fn answer(engine: &str, account_id: Option<&str>, out: &str, code: i32) -> (Option<bool>, String, PathBuf) {
        let db = memory_db().await;
        let dir = temp_dir("sign-in-cli");
        let (bin, log) = fake_cli(&dir, engine, out, code);
        set_path(&db, engine, &bin).await;
        let home = dir.join("a1");
        std::fs::create_dir_all(&home).unwrap();
        account(&db, engine, "a1", &home.to_string_lossy(), "ready").await;
        let got = check(&db, engine, account_id).await.unwrap();
        let logged = calls(&log);
        let _ = std::fs::remove_dir_all(&dir);
        (got, logged, home)
    }

    #[tokio::test]
    async fn the_cli_answer_decides_signed_in() {
        let cases: [(&str, &str, i32, Option<bool>); 7] = [
            ("claude", r#"{"loggedIn":false}"#, 1, Some(false)),
            ("claude", r#"{"loggedIn":true}"#, 0, Some(true)),
            ("claude", "not json", 0, None),
            // Signed in by its JSON, but `auth status` itself failed.
            ("claude", r#"{"loggedIn":true}"#, 1, None),
            ("codex", "Not logged in", 1, Some(false)),
            ("codex", "Logged in using ChatGPT", 0, Some(true)),
            // A Codex that fails for another reason is not "signed out".
            ("codex", "Error: bad config", 1, None),
        ];
        for (engine, out, code, want) in cases {
            let (got, logged, _) = answer(engine, None, out, code).await;
            assert_eq!(got, want, "{engine}: {out} / exit {code}");
            assert_eq!(logged.lines().count(), 1, "{engine}: one status call: {logged}");
        }
    }

    #[tokio::test]
    async fn an_account_is_checked_with_its_own_login_dir() {
        let (got, logged, home) = answer("claude", Some("a1"), r#"{"loggedIn":true}"#, 0).await;
        assert_eq!(got, Some(true));
        assert_eq!(logged, format!("auth status --json|{}\n", home.display()));

        let (got, logged, home) = answer("codex", Some("a1"), "Not logged in", 1).await;
        assert_eq!(got, Some(false));
        assert_eq!(logged, format!("login status|{}\n", home.display()));
    }

    #[tokio::test]
    async fn a_blank_account_id_is_the_global_login() {
        for id in ["", "  "] {
            // Read as an account, no row would match and the answer would be None.
            let (got, logged, home) = answer("claude", Some(id), r#"{"loggedIn":true}"#, 0).await;
            assert_eq!(got, Some(true), "{id:?}");
            assert!(logged.starts_with("auth status --json|"), "{logged}");
            assert!(!logged.contains(&home.display().to_string()), "{logged}");
        }
    }

    #[tokio::test]
    async fn an_account_without_a_login_dir_runs_no_cli() {
        for engine in ["claude", "codex"] {
            let db = memory_db().await;
            let dir = temp_dir("sign-in-blank-dir");
            let (bin, log) = fake_cli(&dir, engine, "", 0);
            set_path(&db, engine, &bin).await;
            account(&db, engine, "a1", "  ", "ready").await;

            assert_eq!(check(&db, engine, Some("a1")).await, Ok(None), "{engine}");
            assert_eq!(calls(&log), "", "{engine}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[tokio::test]
    async fn needs_login_spawns_nothing() {
        for engine in ["claude", "codex"] {
            let db = memory_db().await;
            let dir = temp_dir("sign-in-needs-login");
            let (bin, log) = fake_cli(&dir, engine, r#"{"loggedIn":true}"#, 0);
            set_path(&db, engine, &bin).await;
            account(&db, engine, "a1", &dir.join("a1").to_string_lossy(), "needs_login").await;

            assert_eq!(check(&db, engine, Some("a1")).await, Ok(Some(false)), "{engine}");
            assert_eq!(calls(&log), "", "{engine}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
