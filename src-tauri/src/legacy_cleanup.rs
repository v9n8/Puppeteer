//! Folders left in the app data dir by removed features, deleted once at startup.

/// Dir that held web page captures (feature removed); deleted at startup.
const LEGACY_WEB_PAGES_DIR: &str = "web-pages";

/// Remove `<app_data>/web-pages/` left over from the removed web page capture
/// feature (the schema, `0001_init.sql`, has no tables for it). Only that exact dir
/// is touched — `slack-threads/` is unrelated.
pub fn remove_legacy_web_pages(app_data: &std::path::Path) {
    let dir = app_data.join(LEGACY_WEB_PAGES_DIR);
    if dir.is_dir() {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => tracing::info!(event = "legacy_web_pages_removed"),
            Err(e) => tracing::warn!(event = "legacy_web_pages_remove_failed", error = %e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_web_pages_dir_is_removed_and_slack_kept() {
        let root = std::env::temp_dir().join(format!(
            "puppeteer-webpages-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("web-pages/w1/files")).unwrap();
        std::fs::write(root.join("web-pages/w1/files/a.png"), b"x").unwrap();
        std::fs::create_dir_all(root.join("slack-threads/s1/files")).unwrap();
        std::fs::write(root.join("slack-threads/s1/files/b.png"), b"y").unwrap();
        remove_legacy_web_pages(&root);
        assert!(!root.join("web-pages").exists());
        assert!(root.join("slack-threads/s1/files/b.png").is_file());
        // Missing dir is a no-op.
        remove_legacy_web_pages(&root);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_web_pages_file_is_left_alone() {
        let root = std::env::temp_dir().join(format!(
            "puppeteer-webpages-file-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("web-pages"), b"x").unwrap();
        // The feature only ever wrote a dir there: a file of that name is someone else's.
        remove_legacy_web_pages(&root);
        assert!(root.join("web-pages").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
