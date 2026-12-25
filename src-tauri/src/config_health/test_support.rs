//! Shared fixtures of the config health tests: a migrated in-memory database
//! and small insert helpers.

use std::path::PathBuf;
use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::{Check, HealthIssue};
use crate::db::Db;

/// Migrated, one connection. Foreign keys are off so a test can leave a
/// reference dangling the way an old backup or another writer can.
pub(crate) async fn memory_db() -> Db {
    let options = SqliteConnectOptions::from_str("sqlite::memory:").unwrap().foreign_keys(false);
    let db = SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

pub(crate) async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A live project whose folder is `path`.
pub(crate) async fn project(db: &Db, id: &str, name: &str, path: &str) {
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
        .bind(id)
        .bind(name)
        .bind(path)
        .execute(db)
        .await
        .unwrap();
}

pub(crate) async fn set_project(db: &Db, id: &str, column: &str, value: Option<&str>) {
    sqlx::query(&format!("UPDATE projects SET {column} = ? WHERE id = ?"))
        .bind(value)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

pub(crate) async fn project_value(db: &Db, id: &str, column: &str) -> Option<String> {
    sqlx::query_scalar(&format!("SELECT {column} FROM projects WHERE id = ?"))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

pub(crate) async fn set(db: &Db, key: &str, value: &str) {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .unwrap();
}

pub(crate) async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

pub(crate) async fn schedule(db: &Db, id: &str, project_id: &str, name: &str, engine: Option<&str>) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, enabled, created_at, updated_at) \
         VALUES (?, ?, ?, 'p', ?, '{}', 1, 'c', 'c')",
    )
    .bind(id)
    .bind(project_id)
    .bind(name)
    .bind(engine)
    .execute(db)
    .await
    .unwrap();
}

/// Mark every cached model list of `engine` as scanning.
pub(crate) async fn mark_scanning(db: &Db, engine: &str) {
    let key = format!("{engine}_models_cache_by_account");
    let raw = setting(db, &key).await.expect("scan the engine first");
    let mut map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw).unwrap();
    for entry in map.values_mut() {
        entry["scanning"] = serde_json::json!("2026-12-25T00:00:00Z");
    }
    set(db, &key, &serde_json::to_string(&map).unwrap()).await;
}

/// A fresh empty folder under the system temp dir.
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-health-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(crate) async fn run(check: &dyn Check, db: &Db) -> Vec<HealthIssue> {
    check.run(db).await.unwrap()
}

pub(crate) fn ids(issues: &[HealthIssue]) -> Vec<&str> {
    issues.iter().map(|i| i.id.as_str()).collect()
}
