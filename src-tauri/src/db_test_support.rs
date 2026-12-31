//! The app's own database file and a second connection writing to it, for tests of a
//! transaction that must wait for another writer instead of failing with "database is locked".
//! The in-memory test pools cannot show this: they have one connection and no busy wait.
//! Also the in-memory database at an older schema that migration tests start from, and the
//! migrated in-memory database most command tests share.

use super::{init_db, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqlitePoolOptions};
use sqlx::Connection;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Applies to `pool` the migrations whose file names pass `keep`, through sqlx like the app
/// does, from a copy of the folder (sqlx reads a whole folder, not a list of files).
pub(crate) async fn migrate_where(pool: &Db, keep: impl Fn(&str) -> bool) {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if keep(&name) {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A database a user had right before `cut`: every migration named below it applied.
pub(crate) async fn db_before(cut: &str) -> Db {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    migrate_where(&pool, |name| name < cut).await;
    pool
}

/// A fully migrated in-memory database with two projects, `p1` and `p2`.
pub(crate) async fn memory_db() -> Db {
    // The DB lives only as long as its one connection. With the default `test_before_acquire`,
    // an acquire cancelled during its liveness ping (a test aborting a task that polls the DB)
    // drops that connection, and the next query opens a fresh, empty DB ("no such table").
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at) VALUES \
         ('p1', 'proj', '/tmp/p1', '2026-01-01'), ('p2', 'proj2', '/tmp/p2', '2026-01-01')",
    )
    .execute(&db)
    .await
    .unwrap();
    db
}

pub(crate) struct AppDb {
    pub(crate) db: Db,
    dir: PathBuf,
}

impl AppDb {
    /// A fresh `data.db` opened as the app opens it (`init_db`: WAL, busy timeout, a pool).
    pub(crate) async fn open() -> AppDb {
        let dir = std::env::temp_dir().join(format!("puppeteer-writer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = init_db(&dir.join("data.db")).await.unwrap();
        AppDb { db, dir }
    }

    pub(crate) async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }

    /// Runs `action` while another connection holds the write lock, with one write made, and
    /// commits it 500 ms later. A transaction that reads before it writes must wait for that
    /// commit; a deferred BEGIN fails at once instead.
    pub(crate) async fn under_concurrent_writer<F: Future>(&self, action: F) -> F::Output {
        let file = SqliteConnectOptions::new().filename(self.dir.join("data.db"));
        let mut other = SqliteConnection::connect_with(&file).await.unwrap();
        sqlx::query("BEGIN IMMEDIATE").execute(&mut other).await.unwrap();
        // A settings row: every migrated database has the table, no trigger fires and no code reads the key.
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('test.concurrent_writer', 'held')")
            .execute(&mut other)
            .await
            .unwrap();
        let commit = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            sqlx::query("COMMIT").execute(&mut other).await.unwrap();
        };
        let (out, ()) = tokio::join!(action, commit);
        other.close().await.unwrap();
        out
    }

    /// Closes the pool before removing the folder (Windows keeps open files).
    pub(crate) async fn close(self) {
        self.db.close().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
