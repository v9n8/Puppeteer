//! The import side of the home remap; the pure rules are tested in `home_remap_tests.rs`, which
//! a scratch crate can run without the app.

use super::tests::test_db;
use super::*;
use serde_json::json;

/// A path of the other OS than the one running the test; unique, so a stray folder is noticed.
fn foreign_path() -> &'static str {
    if cfg!(windows) {
        "/dv83-foreign/x"
    } else {
        r"Q:\dv83-foreign\x"
    }
}

fn project(name: &str, path: &str) -> ProjectEntry {
    serde_json::from_value(json!({
        "id": "x", "name": name, "path": path, "default_engine": "claude", "created_at": "c",
    }))
    .unwrap()
}

#[tokio::test]
async fn import_skips_foreign_project_without_creating_dirs() {
    let db = test_db().await;
    let path = foreign_path();
    let err = import_project(&db, &project("elsewhere", path), true).await.unwrap_err();
    assert!(err.contains("is from another OS"), "{err}");
    assert!(!Path::new(path).exists());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects").fetch_one(&db).await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn foreign_project_matching_local_name_still_imports() {
    let db = test_db().await;
    let here = std::env::temp_dir().join(format!("puppeteer-dv83-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&here).unwrap();
    let here = here.to_string_lossy().into_owned();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'web', ?, 'c')")
        .bind(&here)
        .execute(&db)
        .await
        .unwrap();

    let path = foreign_path();
    let (_, id, _) = import_project(&db, &project("web", path), true).await.unwrap();
    assert_eq!(id, "p1");
    let stored: String = sqlx::query_scalar("SELECT path FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
    assert_eq!(stored, here);
    assert!(!Path::new(path).exists());
    let _ = std::fs::remove_dir_all(&here);
}

#[test]
fn windows_bundle_refs_follow_the_project_path() {
    let app = r"C:\Users\a\p";
    let at = "2026-01-01T00:00:00Z";
    let r = json!({ "name": "p", "path": app });
    let mut bundle: Bundle = serde_json::from_value(json!({
        "format": FORMAT, "version": VERSION, "exported_at": at, "home_dir": r"C:\Users\a",
        "projects": [{ "id": "p", "name": "p", "path": app, "default_engine": "claude", "created_at": at,
            "repos": [{ "name": "r", "path": r"C:\Users\a\p\r", "created_at": at }] }],
        "notes": [{ "id": "n", "title": "t", "content": "c", "position": 0, "created_at": at, "updated_at": at,
            "project": r }],
        "response_styles": [{ "id": "s", "name": "S", "body": "b", "created_at": at, "updated_at": at, "project": r }],
        "session_flags": {
            "flags": [{ "id": "f", "project": r, "name": "F", "color": "red" }],
            "hidden": [{ "project": r, "flag_id": "f" }] },
        "slack_threads": [{ "id": "t", "title": "T", "position": 0, "created_at": at, "updated_at": at,
            "channel_id": "C1", "thread_ts": "1.0", "project": r }],
        "worktree_scripts": { "scripts": [{ "project": r, "phase": "setup", "program": "npm" }] },
        "mcp_sources": [
            { "server": "web", "kind": "url", "reference": "https://x/y" },
            { "server": "local", "kind": "file", "reference": "rel/dir" }],
    }))
    .unwrap();

    remap_bundle_paths(&mut bundle, Some("/Users/b"));
    let v = serde_json::to_value(&bundle).unwrap();
    assert_eq!(v["projects"][0]["path"], "/Users/b/p");
    assert_eq!(v["projects"][0]["repos"][0]["path"], "/Users/b/p/r");
    for at in ["/notes/0", "/response_styles/0", "/session_flags/flags/0", "/session_flags/hidden/0", "/slack_threads/0", "/worktree_scripts/scripts/0"] {
        let got = v.pointer(&format!("{at}/project/path"));
        assert_eq!(got, Some(&json!("/Users/b/p")), "{at}");
    }
    assert_eq!(v["mcp_sources"][0]["reference"], "https://x/y");
    assert_eq!(v["mcp_sources"][1]["reference"], "rel/dir");
}
