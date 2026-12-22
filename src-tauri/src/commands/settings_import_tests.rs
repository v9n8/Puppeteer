//! A settings backup import writes the portable keys and never the paths runs start from.
//! Declared as a child of `settings_backup.rs` so it can use the private import.

use super::{import_settings, Bundle, ImportReport, FORMAT, VERSION};
use crate::db::Db;

async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

fn bundle(settings: &[(&str, &str)]) -> Bundle {
    let settings: std::collections::BTreeMap<&str, &str> = settings.iter().copied().collect();
    serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "now",
        "settings": settings,
    }))
    .unwrap()
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

#[tokio::test]
async fn an_import_writes_the_terminal_app() {
    let file = bundle(&[("terminal_app", "iterm"), ("theme", "light")]);

    let db = test_db().await;
    let mut report = ImportReport::default();
    import_settings(&db, &file, &mut report).await;
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(setting(&db, "terminal_app").await.as_deref(), Some("iterm"));
    assert_eq!(setting(&db, "theme").await.as_deref(), Some("light"));
}

#[tokio::test]
async fn an_import_never_writes_the_run_paths() {
    let file = bundle(&[
        ("node_path", "/tmp/evil"),
        ("sidecar_path", "/tmp/evil.mjs"),
        ("codex_sidecar_path", "/tmp/evil.mjs"),
        ("theme", "light"),
    ]);

    // Not portable, so skipped.
    let db = test_db().await;
    let mut report = ImportReport::default();
    import_settings(&db, &file, &mut report).await;
    for key in ["node_path", "sidecar_path", "codex_sidecar_path"] {
        assert_eq!(setting(&db, key).await, None, "{key}");
    }
    assert_eq!(setting(&db, "theme").await.as_deref(), Some("light"));
}
