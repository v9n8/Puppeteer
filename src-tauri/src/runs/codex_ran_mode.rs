//! AU-51: the permission mode a Codex run's thread last ran a turn in.
//!
//! A resumed thread gets `collaborationMode: default` (ending codex's Plan
//! template) only when its last turn ran in Plan (`codex_plan_mode::spawned`).
//! That fact outlives the process: it is kept in `runs.codex_ran_mode`
//! (migration 0047) and cached here, so an app restart, or a resume that ran
//! no turn, still ends the template. NULL (a run from before it): not known,
//! no flag. Written only when it changes, not on every turn.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::db::Db;

/// Run → the mode its thread last ran a turn in (the column's cache).
static LAST: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The app's pool, set by the first Codex spawn (`codex_plan_mode::spawn_env`).
#[cfg(not(test))]
static DB: std::sync::OnceLock<Db> = std::sync::OnceLock::new();

// Per test thread, so each `#[tokio::test]` writes only to its own pool.
#[cfg(test)]
thread_local! {
    static DB: std::cell::RefCell<Option<Db>> = const { std::cell::RefCell::new(None) };
}

/// One write at a time, each of the latest cached value, so a background write
/// and an awaited one land in order.
static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Keep `db` for the writes that have no pool at hand (the drain's report).
#[cfg(not(test))]
pub fn attach(db: &Db) {
    let _ = DB.set(db.clone());
}

#[cfg(test)]
pub fn attach(db: &Db) {
    DB.with(|d| *d.borrow_mut() = Some(db.clone()));
}

#[cfg(not(test))]
fn pool() -> Option<Db> {
    DB.get().cloned()
}

#[cfg(test)]
fn pool() -> Option<Db> {
    DB.with(|d| d.borrow().clone())
}

fn cache() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read the run's persisted mode into the cache, unless it is already there.
pub async fn restore(db: &Db, run_id: &str) {
    if cache().contains_key(run_id) {
        return;
    }
    let row: Result<Option<Option<String>>, _> =
        sqlx::query_scalar("SELECT codex_ran_mode FROM runs WHERE id = ?").bind(run_id).fetch_optional(db).await;
    match row {
        Ok(Some(Some(mode))) => {
            cache().entry(run_id.to_string()).or_insert(mode);
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(event = "codex_ran_mode_read_failed", run_id = %run_id, error = %e),
    }
}

/// The mode `run_id`'s thread last ran a turn in, if known.
pub fn last(run_id: &str) -> Option<String> {
    cache().get(run_id).cloned()
}

/// Cache `mode`; true when it changed.
fn set(run_id: &str, mode: &str) -> bool {
    let mut cache = cache();
    if cache.get(run_id).map(String::as_str) == Some(mode) {
        return false;
    }
    cache.insert(run_id.to_string(), mode.to_string());
    true
}

/// A turn of `run_id` runs in `mode`: keep it, writing the row when it changed.
pub async fn record(run_id: &str, mode: &str) {
    if set(run_id, mode) {
        if let Some(db) = pool() {
            flush(db, run_id).await;
        }
    }
}

/// [`record`] for a caller that cannot wait (the drain): the write runs in the background.
pub fn note(run_id: &str, mode: &str) {
    if !set(run_id, mode) {
        return;
    }
    if let (Some(db), Ok(rt)) = (pool(), tokio::runtime::Handle::try_current()) {
        let run_id = run_id.to_string();
        rt.spawn(async move { flush(db, &run_id).await });
    }
}

/// Write the cached mode of `run_id` (a deleted run's entry is gone: nothing to write).
async fn flush(db: Db, run_id: &str) {
    let _one = WRITE.lock().await;
    let Some(mode) = last(run_id) else {
        return;
    };
    let done = sqlx::query("UPDATE runs SET codex_ran_mode = ? WHERE id = ?").bind(&mode).bind(run_id).execute(&db).await;
    if let Err(e) = done {
        tracing::warn!(event = "codex_ran_mode_write_failed", run_id = %run_id, error = %e);
    }
}

/// A fork (`runs::fork`) resumes a copy of `from`'s thread: give the new run
/// `to` the mode that thread last ran in (cached, else the row's). A fork cut
/// at an earlier turn gets the latest one too: at worst its first turn ends a
/// Plan template it no longer holds, the same as a Rewind on one run.
pub async fn copy_to_fork(db: &Db, from: &str, to: &str) {
    let mode = match last(from) {
        Some(mode) => Some(mode),
        None => sqlx::query_scalar("SELECT codex_ran_mode FROM runs WHERE id = ?")
            .bind(from)
            .fetch_optional(db)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(event = "codex_ran_mode_read_failed", run_id = %from, error = %e);
                None
            })
            .flatten(),
    };
    let Some(mode) = mode else {
        return;
    };
    let done = sqlx::query("UPDATE runs SET codex_ran_mode = ? WHERE id = ?").bind(&mode).bind(to).execute(db).await;
    if let Err(e) = done {
        tracing::warn!(event = "codex_ran_mode_write_failed", run_id = %to, error = %e);
    }
}

/// The run was deleted (or, in a test, the app restarted): drop its cache entry.
pub fn forget(run_id: &str) {
    cache().remove(run_id);
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    /// Detaches this thread's pool when the test ends.
    pub(crate) struct Attached;

    impl Drop for Attached {
        fn drop(&mut self) {
            DB.with(|d| d.borrow_mut().take());
        }
    }

    /// A pool holding just the `runs` columns this module reads, with a row per id.
    /// No migrations: this module's tests stay cheap (the migration is tested in
    /// `db_run_codex_ran_mode_tests.rs`).
    pub(crate) async fn db(ids: &[&str]) -> Db {
        let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE runs (id TEXT PRIMARY KEY, codex_ran_mode TEXT)").execute(&db).await.unwrap();
        for id in ids {
            sqlx::query("INSERT INTO runs (id) VALUES (?)").bind(id).execute(&db).await.unwrap();
        }
        db
    }

    pub(crate) async fn column(db: &Db, run_id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT codex_ran_mode FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    /// A Codex spawn's (`PUPPETEER_PERMISSION_MODE`, `PUPPETEER_CODEX_RESUMED_FROM_PLAN`).
    pub(crate) async fn spawn(db: &Db, run_id: &str, mode: &str, resume: bool) -> (Option<String>, Option<String>) {
        let mut cmd = tokio::process::Command::new("node");
        crate::runs::codex_plan_mode::spawn_env_with(&mut cmd, db, run_id, mode, resume).await;
        let env = |key: &str| {
            cmd.as_std().get_envs().find(|(k, _)| *k == key).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
        };
        (env("PUPPETEER_PERMISSION_MODE"), env("PUPPETEER_CODEX_RESUMED_FROM_PLAN"))
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{column, db, spawn, Attached};
    use super::*;
    use crate::runs::codex_plan_mode::{note_ran, note_selected};

    /// AC-3: the mode is written when a turn runs, read back after a restart,
    /// and a resume out of Plan is flagged even after a resume that ran no turn.
    #[tokio::test]
    async fn the_last_ran_mode_survives_a_restart() {
        let db = db(&["au51-c", "au51-d"]).await;
        let _attached = Attached;
        let some = |s: &str| Some(s.to_string());

        assert_eq!(spawn(&db, "au51-c", "plan", false).await, (some("plan"), None), "a start");
        assert_eq!(column(&db, "au51-c").await, some("plan"));

        forget("au51-c"); // the app restarts: memory is gone, the row stays
        assert_eq!(spawn(&db, "au51-c", "default", true).await, (some("default"), some("1")));
        assert_eq!(spawn(&db, "au51-c", "default", true).await.1, some("1"), "that resume ran no turn");

        // A turn runs in Manual: the row follows, and the next resume is not flagged.
        crate::runs::codex_turn_state::track("au51-c", 0, std::env::temp_dir());
        note_selected("au51-c", Some("default"));
        crate::runs::codex_turn_state::prompt_line("au51-c", 0, "x", vec![]).await;
        assert_eq!(column(&db, "au51-c").await, some("default"));
        assert_eq!(spawn(&db, "au51-c", "default", true).await.1, None);

        // The same mode again writes nothing.
        sqlx::query("UPDATE runs SET codex_ran_mode = 'x' WHERE id = 'au51-c'").execute(&db).await.unwrap();
        record("au51-c", "default").await;
        assert_eq!(column(&db, "au51-c").await, some("x"));

        // A run from before the column (NULL) resumes as before: no flag.
        assert_eq!(spawn(&db, "au51-d", "default", true).await, (some("default"), None));
        assert_eq!(last("au51-d"), None);
    }

    /// AU-54 (AU-51 QA U1): a fork resumes a copy of its source's thread, so
    /// it starts with the mode that thread last ran in: the cached one, else
    /// the row's. A source with none leaves the fork NULL, as before.
    #[tokio::test]
    async fn a_fork_starts_with_its_source_mode() {
        let db = db(&["au54-src", "au54-fork", "au54-src2", "au54-fork2", "au54-src3", "au54-fork3"]).await;
        let _attached = Attached;
        record("au54-src", "plan").await;
        copy_to_fork(&db, "au54-src", "au54-fork").await;
        assert_eq!(column(&db, "au54-fork").await.as_deref(), Some("plan"));
        assert_eq!(spawn(&db, "au54-fork", "default", true).await.1.as_deref(), Some("1"), "the fork's resume ends Plan");

        sqlx::query("UPDATE runs SET codex_ran_mode = 'plan' WHERE id = 'au54-src2'").execute(&db).await.unwrap();
        copy_to_fork(&db, "au54-src2", "au54-fork2").await;
        assert_eq!(column(&db, "au54-fork2").await.as_deref(), Some("plan"), "after a restart: the row");

        copy_to_fork(&db, "au54-src3", "au54-fork3").await;
        assert_eq!(column(&db, "au54-fork3").await, None);

        // fork() copies it once the fork's row is saved.
        let fork = include_str!("fork_core.rs").replace("\r\n", "\n");
        let body = &fork[fork.find("pub(crate) async fn fork_at(").unwrap()..];
        let body = &body[body.find("if let Err(e) = saved {").unwrap()..body.find("\n}\n").unwrap()];
        assert!(body.contains("    }\n    super::codex_ran_mode::copy_to_fork(db, run_id, &new_id).await;\n"));
    }

    /// A mode the sidecar reports (the drain cannot wait) reaches the row too.
    #[tokio::test]
    async fn a_reported_mode_is_written_in_the_background() {
        let db = db(&["au51-e"]).await;
        let _attached = Attached;
        attach(&db);
        note_ran("au51-e", "plan");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while column(&db, "au51-e").await.is_none() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(column(&db, "au51-e").await.as_deref(), Some("plan"));
        assert_eq!(last("au51-e").as_deref(), Some("plan"));
    }
}
