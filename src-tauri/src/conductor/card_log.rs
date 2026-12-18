//! Where a conductor's result-card records go, so none is lost (CO-31).
//!
//! A live conductor's records go into its log buffer, which its drain writes
//! to the file on a tick and once more as its sidecar exits. A record pushed
//! after that last write (a wake skipped right as the conductor's turn ended
//! and its sidecar closed) stayed in a buffer nothing writes again. So each
//! record pushed is remembered until the exit, and the exit adds to the file
//! those it does not hold. A conductor no longer live gets its records in
//! its file straight away.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use crate::db::Db;

/// Records pushed into each conductor's live buffer since its sidecar started.
static PUSHED: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Push `record` into the live log buffer of `conductor_run_id`.
pub async fn push(conductor_run_id: &str, log_buf: &tokio::sync::Mutex<crate::runs::LogBuf>, record: String) {
    log_buf.lock().await.push_str(&record);
    noted(conductor_run_id, record);
}

/// `record` went into the conductor's live buffer by another way.
pub fn noted(conductor_run_id: &str, record: String) {
    PUSHED.lock().unwrap_or_else(|e| e.into_inner()).entry(conductor_run_id.to_string()).or_default().push(record);
}

/// A deleted conductor's records are needed by nothing now.
pub fn forget(run_id: &str) {
    PUSHED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// The conductor's sidecar exited and its drain wrote the log a last time:
/// the records pushed since it started that the file lacks go in now. True
/// when one did. Called before any resume, which would write after them.
pub async fn settle_exit(db: &Db, conductor_run_id: &str) -> bool {
    let records = PUSHED.lock().unwrap_or_else(|e| e.into_inner()).remove(conductor_run_id).unwrap_or_default();
    if records.is_empty() {
        return false;
    }
    let Some(path) = log_path(db, conductor_run_id).await else { return false };
    let run_id = conductor_run_id.to_string();
    // A conductor's log runs to megabytes; read it off the async runtime.
    tokio::task::spawn_blocking(move || {
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let mut added = false;
        for record in records.iter().filter(|r| !content.contains(r.trim_end())) {
            match crate::runs::turn_cut::append_line(&path, record) {
                Ok(()) => added = true,
                Err(e) => tracing::warn!(event = "worker_results_card_failed", run_id = %run_id, error = %e),
            }
        }
        added
    })
    .await
    .unwrap_or(false)
}

/// Append `record` to the log file of a conductor no longer live. True when
/// it went in.
pub async fn append(db: &Db, conductor_run_id: &str, record: &str) -> bool {
    let Some(path) = log_path(db, conductor_run_id).await else { return false };
    if let Err(e) = crate::runs::turn_cut::append_line(&path, record) {
        tracing::warn!(event = "worker_results_card_failed", run_id = %conductor_run_id, error = %e);
        return false;
    }
    true
}

/// The conductor's log file, when it is the one our own drain writes; a CLI
/// transcript is not ours to edit.
async fn log_path(db: &Db, conductor_run_id: &str) -> Option<PathBuf> {
    match crate::commands::runs::fetch_run_log_row(db, conductor_run_id).await {
        Ok(row) => match crate::commands::runs::resolve_log_source(&row, conductor_run_id) {
            Some((crate::commands::runs::LogSource::Conventional, path)) => Some(path),
            _ => None,
        },
        Err(e) => {
            tracing::warn!(event = "worker_results_card_failed", run_id = %conductor_run_id, error = %e);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record the drain wrote before its last flush is not added twice; one
    /// pushed after it goes into the file at the exit, once.
    #[tokio::test]
    async fn a_record_pushed_after_the_last_flush_reaches_the_file_at_the_exit() {
        let dir = std::env::temp_dir().join(format!("puppeteer-card-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".puppeteer/runs")).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', ?, '2026-01-01')")
            .bind(dir.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, status, created_at) VALUES ('c-late-card', 'p', 'session', 'claude', 'done', '2026-01-01')")
            .execute(&db)
            .await
            .unwrap();
        let flushed = "{\"type\":\"_puppeteer_worker_results\",\"workers\":[{\"id\":\"w-a\"}]}\n";
        let late = "{\"type\":\"_puppeteer_worker_results\",\"workers\":[{\"id\":\"w-b\"}],\"nudge\":false}\n";
        let log = dir.join(".puppeteer/runs/c-late-card.log");
        // The drain's last write held the buffer as it was then.
        let buf = tokio::sync::Mutex::new(crate::runs::LogBuf::new());
        buf.lock().await.push_str("{\"type\":\"result\"}\n");
        push("c-late-card", &buf, flushed.to_string()).await;
        std::fs::write(&log, buf.lock().await.pending()).unwrap();
        push("c-late-card", &buf, late.to_string()).await;

        assert!(settle_exit(&db, "c-late-card").await);
        let content = std::fs::read_to_string(&log).unwrap();
        assert_eq!((content.matches("w-a").count(), content.matches("w-b").count()), (1, 1), "{content}");
        assert!(!settle_exit(&db, "c-late-card").await, "settled once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A rebuild from the transcript keeps the cards (CF-01), so the exit
    /// finds them all in the file and adds none.
    #[tokio::test]
    async fn a_rebuilt_log_keeps_its_cards_so_the_exit_adds_none() {
        use serde_json::json;
        /// Removes the test's files even when an assert fails.
        struct Cleanup(Vec<std::path::PathBuf>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for p in &self.0 {
                    let _ = std::fs::remove_file(p);
                    let _ = std::fs::remove_dir_all(p);
                }
            }
        }
        let dir = std::env::temp_dir().join(format!("puppeteer-card-rebuild-{}", uuid::Uuid::new_v4()));
        let mut cleanup = Cleanup(vec![dir.clone()]);
        let cwd = dir.join("proj").to_string_lossy().to_string();
        std::fs::create_dir_all(&cwd).unwrap();
        let nudge = |n: u8| format!("[session] A worker you spawned has finished its turn. #{n}");
        let user = |t: &str| json!({"type": "user", "cwd": cwd, "message": {"role": "user", "content": t}}).to_string();
        let reply = |t: &str| {
            json!({"type": "assistant", "cwd": cwd, "message": {"role": "assistant", "content": [{"type": "text", "text": t}]}})
                .to_string()
        };
        let transcript = dir.join("s1.jsonl");
        let turns = [user(&nudge(1)), reply("one"), user(&nudge(2)), reply("two")];
        std::fs::write(&transcript, turns.map(|l| l + "\n").concat()).unwrap();

        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', ?, '2026-01-01')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let run = format!("c-rebuilt-{}", uuid::Uuid::new_v4());
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, status, session_id, transcript_synced_size, created_at) VALUES (?, 'p', 'session', 'claude', 'done', 's1', 1, '2026-01-01')")
            .bind(&run)
            .execute(&db)
            .await
            .unwrap();
        let cards = [
            "{\"type\":\"_puppeteer_worker_results\",\"workers\":[{\"id\":\"w-a\"}]}\n",
            "{\"type\":\"_puppeteer_worker_results\",\"workers\":[{\"id\":\"w-b\"}],\"nudge\":false}\n",
        ];
        let runs_dir = crate::data_root::get().runs_dir(&cwd);
        std::fs::create_dir_all(&runs_dir).unwrap();
        let log = runs_dir.join(format!("{run}.log"));
        cleanup.0.push(log.clone());
        let old = format!("{}\n{}{}\n{}\n{}", user(&nudge(1)), cards[0], reply("one"), user(&nudge(2)), cards[1]);
        std::fs::write(&log, old).unwrap();
        for card in cards {
            noted(&run, card.to_string());
        }

        let synced = crate::commands::sessions::upsert_session_run_core(
            &db, "p", "proj", &cwd, &cwd, "s1", "claude", &transcript,
            crate::commands::sessions::parse_transcript, false, false,
        )
        .await
        .unwrap();
        assert!(matches!(synced, crate::commands::sessions::SyncOutcome::Updated(_)));
        let rebuilt = std::fs::read_to_string(&log).unwrap();
        assert!(!settle_exit(&db, &run).await, "every card is already in the file");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), rebuilt);
        assert_eq!((rebuilt.matches("w-a").count(), rebuilt.matches("w-b").count()), (1, 1), "{rebuilt}");
    }
}
