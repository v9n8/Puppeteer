//! Test helpers for a database that is busy or refuses the final status write.
//!
//! [`BusyDb`] is a temp-file WAL database, migrated, with project `p1`. Another
//! connection can hold its write lock (`BEGIN IMMEDIATE`), so a write from the
//! pool waits up to the pool's busy timeout, as in the app when `sidecar-mcp`
//! or a long transaction holds the database. Readers are not blocked (WAL).

use std::path::PathBuf;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Connection, SqliteConnection};

use crate::db::Db;

pub(crate) struct BusyDb {
    pub db: Db,
    dir: PathBuf,
    opts: SqliteConnectOptions,
    holder: Option<SqliteConnection>,
}

/// A fresh database whose pool waits up to `busy_timeout` for a held lock.
pub(crate) async fn busy_db(busy_timeout: Duration) -> BusyDb {
    let dir = std::env::temp_dir().join(format!("puppeteer-busy-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let opts = SqliteConnectOptions::new()
        .filename(dir.join("data.db"))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    let db = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(opts.clone().busy_timeout(busy_timeout))
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
        .execute(&db)
        .await
        .unwrap();
    BusyDb { db, dir, opts, holder: None }
}

impl BusyDb {
    /// Another connection takes the write lock and keeps it until [`release`](Self::release).
    pub(crate) async fn hold(&mut self) {
        let mut holder = SqliteConnection::connect_with(&self.opts).await.unwrap();
        sqlx::query("BEGIN IMMEDIATE").execute(&mut holder).await.unwrap();
        self.holder = Some(holder);
    }

    pub(crate) async fn release(&mut self) {
        if let Some(mut holder) = self.holder.take() {
            sqlx::query("COMMIT").execute(&mut holder).await.unwrap();
            let _ = holder.close().await;
        }
    }
}

impl Drop for BusyDb {
    fn drop(&mut self) {
        // Best effort: Windows keeps the files while a connection is open.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A `running` session row `run_id` in project `p1`.
pub(crate) async fn running_row(db: &Db, run_id: &str) {
    sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES (?, 'p1', 'session', 'running', 'claude', 'c')")
        .bind(run_id)
        .execute(db)
        .await
        .unwrap();
}

/// Every status UPDATE of `runs` fails (not as "busy", so no short retry
/// waits on it) while [`refuse_status_writes`] is on.
pub(crate) async fn install_status_switch(db: &Db) {
    for sql in [
        "CREATE TABLE fail_switch (flag INTEGER NOT NULL)",
        "INSERT INTO fail_switch (flag) VALUES (0)",
        "CREATE TRIGGER fail_status BEFORE UPDATE OF status ON runs \
         WHEN (SELECT flag FROM fail_switch) = 1 BEGIN SELECT RAISE(ABORT, 'held'); END",
    ] {
        sqlx::query(sql).execute(db).await.unwrap();
    }
}

pub(crate) async fn refuse_status_writes(db: &Db, on: bool) {
    sqlx::query("UPDATE fail_switch SET flag = ?").bind(on as i64).execute(db).await.unwrap();
}
