//! Value checks for the global defaults a settings backup brings: an effort level, a permission
//! mode or a response style this machine does not take is skipped with a warning in the import
//! report, not written for runs to drop unseen. A module of its own because `settings_backup.rs`
//! is over the file-size cap.

use super::{Bundle, ImportReport, Upsert};
use crate::commands::response_styles::DEFAULT_STYLE_KEY;
use crate::db::Db;

const STYLE_KEY: &str = "default_style";

fn skipped(report: &mut ImportReport, key: &str, value: &str) {
    tracing::warn!(event = "import_setting_skipped", key, value);
    report.warnings.push(format!("Settings with a value this machine does not take were skipped: {key} ({value})"));
}

/// The value `import_settings` checks, guards and writes for `key`: runs read these defaults
/// trimmed, so the bypass guard must see that same string. Other settings keep their spaces.
pub(super) fn cleaned(key: &str, value: &str) -> String {
    match key {
        STYLE_KEY | "default_effort" | "default_permission_mode" => value.trim().to_string(),
        _ => value.to_string(),
    }
}

/// True when `import_settings` must not write `key` now: `default_style` waits for the styles
/// ([`import_default_style`]); an effort level or a permission mode no run takes is skipped.
/// '' is unset for both, so it travels. `value` is already [`cleaned`]; the bypass guard of
/// `import_settings` still applies.
pub(super) fn held(key: &str, value: &str, report: &mut ImportReport) -> bool {
    let odd = match key {
        STYLE_KEY => return true,
        "default_effort" => !value.is_empty() && !crate::commands::runs::EFFORT_LEVELS.contains(&value),
        "default_permission_mode" => !value.is_empty() && !crate::commands::runs::is_valid_permission_mode(value),
        _ => false,
    };
    if odd {
        skipped(report, key, value);
    }
    odd
}

async fn scalar(db: &Db, sql: &str, bind: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar(sql).bind(bind).fetch_optional(db).await.map_err(|e| e.to_string())
}

/// The id `value` names on this machine: "No style" (or ''), a global style here, or a global
/// style of the bundle found here by name (`import_response_style` keeps a local style of the
/// same name under its own id). `None`: no such style.
async fn local_style(db: &Db, bundle: &Bundle, value: &str) -> Result<Option<String>, String> {
    if value.is_empty() || value == DEFAULT_STYLE_KEY {
        return Ok(Some(value.to_string()));
    }
    if let Some(id) = scalar(db, "SELECT id FROM response_styles WHERE project_id IS NULL AND id = ?", value).await? {
        return Ok(Some(id));
    }
    let Some(entry) = bundle.response_styles.iter().find(|s| s.id == value && s.project.is_none()) else {
        return Ok(None);
    };
    scalar(db, "SELECT id FROM response_styles WHERE project_id IS NULL AND name = ? COLLATE NOCASE", entry.name.trim()).await
}

/// Write the bundle's global `default_style`, after its styles are imported, when it names a
/// style usable here; else skip it with a warning.
pub(super) async fn import_default_style(db: &Db, bundle: &Bundle, report: &mut ImportReport) {
    let Some(value) = bundle.settings.get(STYLE_KEY).map(|v| cleaned(STYLE_KEY, v)) else { return };
    let current = match scalar(db, "SELECT value FROM settings WHERE key = ?", STYLE_KEY).await {
        Ok(current) => current,
        Err(e) => return report.record("settings", STYLE_KEY, Err(e)),
    };
    // Same as here: `import_settings` already counted it unchanged.
    if current.as_ref() == Some(&value) {
        return;
    }
    let target = match local_style(db, bundle, &value).await {
        Ok(Some(target)) => target,
        Ok(None) => return skipped(report, STYLE_KEY, &value),
        Err(e) => return report.record("settings", STYLE_KEY, Err(e)),
    };
    let result = if current.as_ref() == Some(&target) {
        Ok(Upsert::Unchanged)
    } else {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(STYLE_KEY)
            .bind(&target)
            .execute(db)
            .await
            .map(|_| if current.is_some() { Upsert::Updated } else { Upsert::Created })
            .map_err(|e| e.to_string())
    };
    report.record("settings", STYLE_KEY, result);
}

#[cfg(test)]
mod tests {
    use super::super::{import_settings, FORMAT, VERSION};
    use super::*;

    async fn test_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    fn bundle(settings: &[(&str, &str)], styles: serde_json::Value) -> Bundle {
        let settings: std::collections::BTreeMap<&str, &str> = settings.iter().copied().collect();
        serde_json::from_value(serde_json::json!({
            "format": FORMAT,
            "version": VERSION,
            "exported_at": "now",
            "settings": settings,
            "response_styles": styles,
        }))
        .unwrap()
    }

    fn style(id: &str, name: &str) -> serde_json::Value {
        serde_json::json!({ "id": id, "name": name, "body": "Be short.", "created_at": "c", "updated_at": "c" })
    }

    async fn setting(db: &Db, key: &str) -> Option<String> {
        scalar(db, "SELECT value FROM settings WHERE key = ?", key).await.unwrap()
    }

    async fn add_global_style(db: &Db, id: &str, name: &str) {
        sqlx::query("INSERT INTO response_styles (id, name, body, position, created_at, updated_at) VALUES (?, ?, 'Body', 0, 'c', 'c')")
            .bind(id)
            .bind(name)
            .execute(db)
            .await
            .unwrap();
    }

    /// The settings part of an import, in the order `apply_bundle` runs it (the styles are seeded).
    async fn import(db: &Db, file: &Bundle) -> ImportReport {
        let mut report = ImportReport::default();
        import_settings(db, file, &mut report).await;
        import_default_style(db, file, &mut report).await;
        report
    }

    const SKIPPED: &str = "Settings with a value this machine does not take were skipped";

    #[tokio::test]
    async fn odd_effort_and_mode_are_skipped_with_a_warning() {
        let db = test_db().await;
        let report = import(&db, &bundle(&[("default_effort", "ultra"), ("default_permission_mode", "yolo"), ("theme", "dark")], serde_json::json!([]))).await;
        assert_eq!(setting(&db, "default_effort").await, None);
        assert_eq!(setting(&db, "default_permission_mode").await, None);
        assert_eq!(setting(&db, "theme").await.as_deref(), Some("dark"), "the rest still goes in");
        assert_eq!(report.warnings, [format!("{SKIPPED}: default_effort (ultra)"), format!("{SKIPPED}: default_permission_mode (yolo)")]);
    }

    #[tokio::test]
    async fn valid_values_are_written() {
        let db = test_db().await;
        let report = import(&db, &bundle(&[("default_effort", "xhigh"), ("default_permission_mode", "plan")], serde_json::json!([]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(setting(&db, "default_effort").await.as_deref(), Some("xhigh"));
        assert_eq!(setting(&db, "default_permission_mode").await.as_deref(), Some("plan"));
        // '' is "the engine decides": it travels too.
        let report = import(&db, &bundle(&[("default_effort", "")], serde_json::json!([]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(setting(&db, "default_effort").await.as_deref(), Some(""));
    }

    #[tokio::test]
    async fn unknown_default_style_is_skipped_with_a_warning() {
        let db = test_db().await;
        add_global_style(&db, "style-here", "Here").await;
        // A project style of the bundle is not a global default either.
        let project_style = serde_json::json!([{ "id": "style-p", "name": "P", "body": "B", "created_at": "c", "updated_at": "c",
            "project": { "name": "a", "path": "/a" } }]);
        for (value, styles) in [("style-gone", serde_json::json!([])), ("style-p", project_style)] {
            let report = import(&db, &bundle(&[(STYLE_KEY, value)], styles)).await;
            assert_eq!(setting(&db, STYLE_KEY).await, None, "{value}");
            assert_eq!(report.warnings, [format!("{SKIPPED}: default_style ({value})")]);
        }
        // A global style of this machine is written.
        let report = import(&db, &bundle(&[(STYLE_KEY, "style-here")], serde_json::json!([]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(setting(&db, STYLE_KEY).await.as_deref(), Some("style-here"));
        assert_eq!(report.counts["settings"].created, 1);
    }

    #[tokio::test]
    async fn imported_style_by_name_is_mapped() {
        let db = test_db().await;
        // The bundle's style matched this machine's style of the same name, which keeps its id.
        add_global_style(&db, "style-local", "Terse").await;
        let report = import(&db, &bundle(&[(STYLE_KEY, "style-theirs")], serde_json::json!([style("style-theirs", "terse")]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(setting(&db, STYLE_KEY).await.as_deref(), Some("style-local"));
        // The same backup again: unchanged, counted once.
        let report = import(&db, &bundle(&[(STYLE_KEY, "style-theirs")], serde_json::json!([style("style-theirs", "terse")]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!((report.counts["settings"].unchanged, report.counts["settings"].updated), (1, 0));
    }

    #[tokio::test]
    async fn no_style_and_default_key_are_written() {
        let db = test_db().await;
        for value in [DEFAULT_STYLE_KEY, ""] {
            let report = import(&db, &bundle(&[(STYLE_KEY, value)], serde_json::json!([]))).await;
            assert!(report.warnings.is_empty(), "{value}: {:?}", report.warnings);
            assert_eq!(setting(&db, STYLE_KEY).await.as_deref(), Some(value));
        }
        // Equal to this machine's value: counted unchanged once.
        let report = import(&db, &bundle(&[(STYLE_KEY, "")], serde_json::json!([]))).await;
        assert_eq!((report.counts["settings"].unchanged, report.counts["settings"].created), (1, 0));
    }

    #[tokio::test]
    async fn padded_values_are_checked_and_written_trimmed() {
        let db = test_db().await;
        // Runs read these defaults trimmed, so the bypass guard must see the trimmed value too.
        for mode in [" bypassPermissions", "\tbypassPermissions\n"] {
            let report = import(&db, &bundle(&[("default_permission_mode", mode)], serde_json::json!([]))).await;
            assert_eq!(setting(&db, "default_permission_mode").await, None, "{mode:?}");
            assert_eq!(report.warnings, ["Settings that let a run do more were skipped: default_permission_mode"], "{mode:?}");
        }
        let padded = [("default_permission_mode", " plan "), ("default_effort", "\thigh"), (STYLE_KEY, " default ")];
        let report = import(&db, &bundle(&padded, serde_json::json!([]))).await;
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        for (key, value) in [("default_permission_mode", "plan"), ("default_effort", "high"), (STYLE_KEY, DEFAULT_STYLE_KEY)] {
            assert_eq!(setting(&db, key).await.as_deref(), Some(value), "{key}");
        }
        // The same padded backup again: unchanged, each counted once.
        let report = import(&db, &bundle(&padded, serde_json::json!([]))).await;
        assert_eq!((report.counts["settings"].unchanged, report.counts["settings"].updated), (3, 0));
    }

    #[tokio::test]
    async fn bypass_guard_still_applies() {
        let db = test_db().await;
        let report = import(&db, &bundle(&[("default_permission_mode", "bypassPermissions")], serde_json::json!([]))).await;
        assert_eq!(setting(&db, "default_permission_mode").await, None);
        assert_eq!(report.warnings, ["Settings that let a run do more were skipped: default_permission_mode"]);
    }
}
