//! Turn numbers for Rewind (`sessions.rewind`).
//!
//! Right before a prompt goes to the sidecar, the run gets its next turn
//! number; the prompt's line in the run log carries it and Rewind cuts the
//! conversation there. The ledger is `run_turns` (migration 0059): each turn
//! adds a `'turn'` row. Rows from the time Rewind kept file snapshots (`ok`,
//! `skipped`, `pruned`) stay as history, so numbering continues after them,
//! and fork copies rows to keep it going.
//!
//! No workspace file is read: Rewind takes back the conversation only.

use chrono::{SecondsFormat, Utc};

use crate::db::Db;

pub const FEATURE: &str = "sessions.rewind";

/// Record the run's next turn. One statement, so the number is taken under
/// SQLite's write lock; a clash on `UNIQUE(run_id, turn)` comes back as `Err`.
pub(crate) async fn record(db: &Db, run_id: &str) -> Result<i64, String> {
    sqlx::query_scalar(
        "INSERT INTO run_turns (run_id, turn, created_at, status)
         VALUES (?, (SELECT COALESCE(MAX(turn), 0) + 1 FROM run_turns WHERE run_id = ?), ?, 'turn')
         RETURNING turn",
    )
    .bind(run_id)
    .bind(run_id)
    .bind(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true))
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())
}

/// The turn the next prompt of `run_id` carries. None when Rewind is off, or
/// when the write failed (logged): the prompt is then not rewindable, the turn
/// still runs.
pub async fn before_turn(db: &Db, run_id: &str) -> Option<i64> {
    if !crate::features::is_on(db, FEATURE).await {
        return None;
    }
    match record(db, run_id).await {
        Ok(turn) => Some(turn),
        Err(e) => {
            tracing::warn!(event = "turn_record_failed", run_id = %run_id, error = %e);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    async fn db_with_runs(project: &Path, rewind: bool) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(project.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c'), ('r2', 'p1', 'session', 'c')")
            .execute(&db)
            .await
            .unwrap();
        let value = if rewind { "true" } else { "false" };
        crate::commands::settings::set_setting(&db, "feature.sessions.rewind", value).await.unwrap();
        db
    }

    async fn rows(db: &Db, run: &str) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT turn, status FROM run_turns WHERE run_id = ? ORDER BY turn")
        .bind(run)
        .fetch_all(db)
        .await
        .unwrap()
    }

    /// Every file under `dir` with its bytes, sorted.
    fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<_> = walkdir::WalkDir::new(dir)
            .into_iter()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().display().to_string(), std::fs::read(e.path()).unwrap()))
            .collect();
        out.sort();
        out
    }

    #[tokio::test]
    async fn turns_count_up_per_run_and_touch_no_file() {
        let ws = crate::storage_cleanup::fs_safe::tests::temp_dir("turns-ws");
        std::fs::write(ws.join("a.txt"), "one").unwrap();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join("src/main.rs"), "fn main() {}").unwrap();
        let before = listing(&ws);
        let db = db_with_runs(&ws, true).await;

        for want in 1..=3 {
            assert_eq!(before_turn(&db, "r1").await, Some(want));
        }
        assert_eq!(before_turn(&db, "r2").await, Some(1), "each run counts on its own");

        let turn = |n: i64| (n, "turn".to_string());
        assert_eq!(rows(&db, "r1").await, vec![turn(1), turn(2), turn(3)]);
        assert_eq!(listing(&ws), before, "the workspace is not touched");
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[tokio::test]
    async fn the_next_turn_follows_old_rows_of_any_status() {
        let db = db_with_runs(Path::new("/nowhere"), true).await;
        for (turn, status) in [(1, "ok"), (2, "ok"), (3, "skipped"), (4, "pruned"), (5, "ok"), (6, "skipped"), (7, "pruned")] {
            sqlx::query("INSERT INTO run_turns (run_id, turn, created_at, status) VALUES ('r1', ?, 'c', ?)")
                .bind(turn)
                .bind(status)
                .execute(&db)
            .await
            .unwrap();
        }
        assert_eq!(before_turn(&db, "r1").await, Some(8));
    }

    #[tokio::test]
    async fn rewind_off_records_nothing() {
        let db = db_with_runs(Path::new("/nowhere"), false).await;
        assert_eq!(before_turn(&db, "r1").await, None);
        assert!(rows(&db, "r1").await.is_empty());
    }

    #[tokio::test]
    async fn a_failed_write_gives_no_turn() {
        let db = db_with_runs(Path::new("/nowhere"), true).await;
        sqlx::query("DROP TABLE run_turns").execute(&db).await.unwrap();
        assert_eq!(before_turn(&db, "r1").await, None);
    }
}
