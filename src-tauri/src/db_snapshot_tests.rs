//! `init_db` copies `data.db` to `data.db.pre-<NNNN>` before it runs pending migrations, keeps
//! the copy it just took and the newest other one, and does not migrate when the copy cannot be
//! written.

use super::{before_migrate, rotate};
use crate::db::{init_db, MIGRATOR};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-snap-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The newest migration this build embeds; no literal number, so new migrations keep the tests valid.
fn newest() -> i64 {
    MIGRATOR.iter().map(|m| m.version).max().unwrap()
}

fn snap_name(version: i64) -> String {
    format!("data.db.pre-{version:04}")
}

fn snapshots(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("data.db.pre-"))
        .collect();
    names.sort();
    names
}

/// A `data.db` a user had right before the newest migration: every other one applied.
async fn db_missing_newest(dir: &Path) -> PathBuf {
    let old = dir.join("old-migrations");
    std::fs::create_dir_all(&old).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let version: Option<i64> = name.split('_').next().and_then(|v| v.parse().ok());
        if version.is_some_and(|v| v < newest()) {
            std::fs::copy(all.join(&name), old.join(&name)).unwrap();
        }
    }
    let path = dir.join("data.db");
    let opts = SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
    sqlx::migrate::Migrator::new(old.as_path()).await.unwrap().run(&pool).await.unwrap();
    pool.close().await;
    path
}

async fn open(path: &Path) -> crate::db::Db {
    let opts = SqliteConnectOptions::new().filename(path).create_if_missing(false);
    SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap()
}

async fn has_version(path: &Path, version: i64) -> bool {
    let pool = open(path).await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE version = ?")
        .bind(version)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    count > 0
}

#[tokio::test]
async fn a_pending_migration_snapshots_the_database_first() {
    let dir = temp_dir();
    let path = db_missing_newest(&dir).await;
    // Copies from earlier upgrades: the oldest goes once the new one is taken.
    std::fs::write(dir.join(snap_name(1)), b"x").unwrap();
    std::fs::write(dir.join(snap_name(2)), b"x").unwrap();
    let db = init_db(&path).await.unwrap();
    db.close().await;
    assert_eq!(snapshots(&dir), vec![snap_name(2), snap_name(newest())]);
    let copy = dir.join(snap_name(newest()));
    assert!(!has_version(&copy, newest()).await, "the copy was taken before the newest migration");
    let previous = MIGRATOR.iter().map(|m| m.version).filter(|v| *v < newest()).max().unwrap();
    assert!(has_version(&copy, previous).await, "the copy holds the user's data as it was");
    assert!(has_version(&path, newest()).await, "data.db itself is migrated");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_up_to_date_database_is_not_copied() {
    let dir = temp_dir();
    let path = dir.join("data.db");
    init_db(&path).await.unwrap().close().await;
    init_db(&path).await.unwrap().close().await;
    assert!(snapshots(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_new_database_is_not_copied() {
    let dir = temp_dir();
    let path = dir.join("data.db");
    assert!(!path.exists());
    init_db(&path).await.unwrap().close().await;
    assert!(snapshots(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rotation_keeps_the_two_newest() {
    let dir = temp_dir();
    let names = [
        "data.db",
        "data.db-wal",
        "data.db.pre-0001",
        "data.db.pre-0002",
        "data.db.pre-0003",
        "data.db.pre-0003-wal",
        "data.db.pre-x",
    ];
    for name in names {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    rotate(&dir.join("data.db"), 2, &dir.join("data.db.pre-0003"));
    assert!(!dir.join("data.db.pre-0001").exists());
    for name in names.iter().filter(|n| **n != "data.db.pre-0001") {
        assert!(dir.join(name).exists(), "{name} must stay");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rotation_keeps_the_copy_just_taken_of_an_older_restored_database() {
    let dir = temp_dir();
    // Copies of 0081 and 0082 were left, then an older data.db was put back and copied at 0071.
    for name in ["data.db", "data.db.pre-0071", "data.db.pre-0081", "data.db.pre-0082"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    rotate(&dir.join("data.db"), 2, &dir.join("data.db.pre-0071"));
    assert_eq!(snapshots(&dir), vec!["data.db.pre-0071", "data.db.pre-0082"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_snapshot_that_cannot_be_written_stops_the_migration() {
    let dir = temp_dir();
    let path = db_missing_newest(&dir).await;
    // A directory where the copy goes: it can be neither replaced nor written, on every OS.
    std::fs::create_dir(dir.join(snap_name(newest()))).unwrap();
    let err = init_db(&path).await.expect_err("the migration must not run without a copy");
    assert!(format!("{err:#}").contains("snapshot"), "{err:#}");
    assert!(!has_version(&path, newest()).await, "data.db was left unchanged");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_leftover_snapshot_is_replaced() {
    let dir = temp_dir();
    let path = db_missing_newest(&dir).await;
    // What a start that copied but then never migrated (crash, failed migration) leaves behind.
    std::fs::write(dir.join(snap_name(newest())), b"junk").unwrap();
    init_db(&path).await.unwrap().close().await;
    let copy = dir.join(snap_name(newest()));
    assert!(!has_version(&copy, newest()).await, "a real copy replaced the leftover");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_copy_that_vacuum_into_cannot_write_stops_the_migration() {
    let dir = temp_dir();
    let path = db_missing_newest(&dir).await;
    let pool = open(&path).await;
    // The copy's folder does not exist: what a full or unwritable disk looks like to VACUUM INTO.
    let missing = dir.join("missing");
    let err = before_migrate(&pool, &missing.join("data.db"), &MIGRATOR).await.expect_err("no copy, no Ok");
    pool.close().await;
    assert!(format!("{err:#}").contains("VACUUM INTO"), "{err:#}");
    assert!(!missing.exists(), "nothing was created");
    let _ = std::fs::remove_dir_all(&dir);
}
