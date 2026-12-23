//! The app's own database file and a second connection writing to it, for tests of a
//! transaction that must wait for another writer instead of failing with "database is locked".
//! The in-memory test pools cannot show this: they have one connection and no busy wait.

use super::{init_db, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::Connection;
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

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
