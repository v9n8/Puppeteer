//! A project linked to an account that no longer exists, against a migrated
//! in-memory database, for both engines: the runtime resolvers and the
//! pre-start check follow the default account; a run's own pick is refused.

use super::*;
use crate::commands::models::fixtures::memory_db;
use crate::commands::runs::session_selection::resolved_account;
use crate::commands::{claude_accounts, codex_accounts};
use crate::db::Db;

const ENGINES: [&str; 2] = ["claude", "codex"];

/// Project `p1` with no link yet.
async fn db() -> Db {
    let db = memory_db().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

/// An account of `engine` on a fresh temp folder (the resolvers create it).
async fn add_account(db: &Db, engine: &str, id: &str, is_default: bool) {
    let dir = std::env::temp_dir().join(format!("puppeteer-pin-{}", uuid::Uuid::new_v4()));
    let sql = if engine == "codex" {
        "INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')"
    } else {
        "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(format!("label-{id}"))
        .bind(dir.to_string_lossy().as_ref())
        .bind(is_default)
        .execute(db)
        .await
        .unwrap();
}

/// Links `p1` to `id` with foreign keys off, as a row left behind by an older
/// build, an import or a hand edit would be.
async fn link(db: &Db, engine: &str, id: &str) {
    let column = if engine == "codex" { "codex_account_id" } else { "claude_account_id" };
    sqlx::query("PRAGMA foreign_keys = OFF").execute(db).await.unwrap();
    sqlx::query(&format!("UPDATE projects SET {column} = ? WHERE id = 'p1'"))
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON").execute(db).await.unwrap();
}

/// The account id a real start of `engine` would run on.
async fn resolve(db: &Db, engine: &str, run: Option<&str>) -> Result<Option<String>, String> {
    if engine == "codex" {
        codex_accounts::resolve_runtime_account_with(db, Some("p1"), run, None).await.map(|a| a.map(|a| a.id))
    } else {
        claude_accounts::resolve_runtime_account(db, Some("p1"), run).await.map(|a| a.map(|a| a.id))
    }
}

#[tokio::test]
async fn claude_project_pin_to_a_missing_account_follows_the_default() {
    let db = db().await;
    add_account(&db, "claude", "d", true).await;
    link(&db, "claude", "gone").await;
    assert_eq!(resolve(&db, "claude", None).await.unwrap().as_deref(), Some("d"));
    assert_eq!(resolved_account(&db, "claude", "p1", None).await.unwrap().as_deref(), Some("d"));
}

#[tokio::test]
async fn codex_project_pin_to_a_missing_account_follows_the_default() {
    let db = db().await;
    add_account(&db, "codex", "d", true).await;
    link(&db, "codex", "gone").await;
    assert_eq!(resolve(&db, "codex", None).await.unwrap().as_deref(), Some("d"));
    assert_eq!(resolved_account(&db, "codex", "p1", None).await.unwrap().as_deref(), Some("d"));
}

#[tokio::test]
async fn a_missing_project_pin_without_default_uses_the_global_login() {
    for engine in ENGINES {
        let db = db().await;
        link(&db, engine, "gone").await;
        assert_eq!(resolve(&db, engine, None).await.unwrap(), None, "{engine}");
        assert_eq!(resolved_account(&db, engine, "p1", None).await.unwrap(), None, "{engine}");
    }
}

#[tokio::test]
async fn a_missing_run_pin_is_still_refused() {
    for engine in ENGINES {
        let db = db().await;
        add_account(&db, engine, "d", true).await;
        // Coded and naming the engine, so the screen translates it (no id on screen).
        let want = format!("session_account_missing: The '{engine}' account saved on this run no longer exists.");
        assert_eq!(resolve(&db, engine, Some("gone")).await.unwrap_err(), want);
        assert_eq!(resolved_account(&db, engine, "p1", Some("gone")).await.unwrap_err(), want);
    }
}

#[tokio::test]
async fn project_pin_tells_unset_live_and_missing() {
    for engine in ENGINES {
        let db = db().await;
        assert_eq!(project_pin(&db, engine, "p1").await.unwrap(), ProjectPin::Unset, "{engine}");
        assert_eq!(project_pin(&db, engine, "no-such-project").await.unwrap(), ProjectPin::Unset, "{engine}");
        link(&db, engine, "  ").await;
        assert_eq!(project_pin(&db, engine, "p1").await.unwrap(), ProjectPin::Unset, "{engine}");
        add_account(&db, engine, "a", false).await;
        link(&db, engine, "a").await;
        assert_eq!(project_pin(&db, engine, "p1").await.unwrap(), ProjectPin::Live("a".into()), "{engine}");
        link(&db, engine, "gone").await;
        assert_eq!(project_pin(&db, engine, "p1").await.unwrap(), ProjectPin::Missing("gone".into()), "{engine}");
    }
}

/// The budget badge and the auto-balance gate read the account the run will use.
#[tokio::test]
async fn project_account_id_skips_a_missing_link() {
    let db = db().await;
    for engine in ENGINES {
        add_account(&db, engine, "a", false).await;
        link(&db, engine, "a").await;
    }
    assert_eq!(claude_accounts::project_account_id(&db, "p1").await.as_deref(), Some("a"));
    assert_eq!(codex_accounts::project_account_id(&db, "p1").await.as_deref(), Some("a"));
    for engine in ENGINES {
        link(&db, engine, "gone").await;
    }
    assert_eq!(claude_accounts::project_account_id(&db, "p1").await, None);
    assert_eq!(codex_accounts::project_account_id(&db, "p1").await, None);
}

/// With no default account a missing link runs on the global login, so the model
/// pickers and the pre-start check read the global scan, not an empty list. Claude
/// only: Codex has no global model source to read without an account.
#[tokio::test]
async fn a_missing_project_pin_without_default_offers_the_global_models() {
    use crate::commands::models::eligible_model_ids;
    use crate::commands::models::fixtures::scanned;
    let db = db().await;
    let model = "claude-opus-5-5";
    scanned(&db, "claude", &[model], Some(model)).await;
    assert_eq!(eligible_model_ids(&db, "claude", Some("p1"), None).await.unwrap(), vec![model.to_string()]);
    link(&db, "claude", "gone").await;
    assert_eq!(eligible_model_ids(&db, "claude", Some("p1"), None).await.unwrap(), vec![model.to_string()]);
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The fallback leaves a trace with ids only: no label, path or email.
#[tokio::test]
async fn a_missing_project_pin_logs_ids_only() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    // While it knows a single dispatcher, tracing-core gives a callsite first hit on another
    // test's thread that thread's (none) and caches it as off; a second one prevents that.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    for engine in ENGINES {
        let db = db().await;
        add_account(&db, engine, "d", true).await;
        link(&db, engine, "gone").await;
        assert_eq!(resolve(&db, engine, None).await.unwrap().as_deref(), Some("d"), "{engine}");
    }
    let out = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert_eq!(out.matches("account_project_pin_missing").count(), 2, "{out}");
    for needle in ["engine=\"claude\"", "engine=\"codex\"", "project_id=\"p1\"", "account_id=gone"] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
    assert!(!out.contains("label-d") && !out.contains("puppeteer-pin-"), "{out}");
}
