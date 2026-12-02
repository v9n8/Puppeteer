//! Unread sessions (UX-106): `runs.unread_at` marks a session whose turn ended
//! and that the user has not read since; NULL = read. Kept in the database so
//! the History dot and the Dock badge survive a restart or a webview reload.
//!
//! The turn's end stamps it ([`mark_finished_unread`], from the sidecar drain and
//! a failed start); a conductor's worker never is, its conductor reports for it.
//! The windows clear it when the user actually looks at the session
//! (`set_run_unread`, from `stores/unreadRuns.ts`). Every change goes to every
//! window as [`UNREAD_EVENT`].
//!
//! Remote Control: `set_run_unread` is allowed and not audited, like a pin, a
//! flag or the archive. The state stays on this machine: no settings backup.

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::db::Db;

/// Sent to every window when a run's unread state changed.
pub const UNREAD_EVENT: &str = "run:unread";

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct UnreadPayload {
    pub run_id: String,
    pub unread: bool,
    /// When it became unread; None once read.
    pub unread_at: Option<String>,
}

/// Stamp a run whose turn just ended unread. A worker is left alone, and a run
/// already unread keeps its first stamp (the oldest unread finish).
/// Returns the stamp when the run is unread now.
pub(crate) async fn stamp_finished(db: &Db, run_id: &str) -> Option<String> {
    sqlx::query_scalar(
        "UPDATE runs SET unread_at = COALESCE(unread_at, ?) WHERE id = ? AND conductor_run_id IS NULL \
         RETURNING unread_at",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| tracing::warn!(event = "run_unread_stamp_failed", run_id = %run_id, error = %e))
    .ok()
    .flatten()
}

/// The turn of `run_id` ended: stamp it unread and tell the windows. A window
/// showing it to the user clears it again at once.
pub(crate) async fn mark_finished_unread(app: &AppHandle, db: &Db, run_id: &str) {
    if let Some(at) = stamp_finished(db, run_id).await {
        emit(app, UnreadPayload { run_id: run_id.to_string(), unread: true, unread_at: Some(at) });
    }
}

/// Set or clear the unread mark by hand or on reading. Returns the payload to
/// announce, None when nothing changed (already in that state, or no such run).
pub(crate) async fn set_unread(db: &Db, run_id: &str, unread: bool) -> Result<Option<UnreadPayload>, String> {
    let changed: Option<Option<String>> = if unread {
        sqlx::query_scalar("UPDATE runs SET unread_at = ? WHERE id = ? AND unread_at IS NULL RETURNING unread_at")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(run_id)
            .fetch_optional(db)
            .await
    } else {
        sqlx::query_scalar("UPDATE runs SET unread_at = NULL WHERE id = ? AND unread_at IS NOT NULL RETURNING unread_at")
            .bind(run_id)
            .fetch_optional(db)
            .await
    }
    .map_err(|e| e.to_string())?;
    Ok(changed.map(|unread_at| UnreadPayload { run_id: run_id.to_string(), unread, unread_at }))
}

fn emit(app: &AppHandle, payload: UnreadPayload) {
    if let Err(e) = app.emit(UNREAD_EVENT, payload) {
        tracing::warn!(event = "run_unread_emit_failed", error = %e);
    }
}

#[tauri::command]
pub async fn set_run_unread(app: AppHandle, db: State<'_, Db>, run_id: String, unread: bool) -> Result<(), String> {
    if let Some(payload) = set_unread(db.inner(), &run_id, unread).await? {
        emit(&app, payload);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    async fn test_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        seed(&db).await;
        db
    }

    /// A project with a session `s`, a conductor `c` and its worker `w`.
    async fn seed(db: &Db) {
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p', 'c')")
            .execute(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, role, conductor_run_id, created_at) VALUES
             ('s', 'p1', 'session', 'done', NULL, NULL, 'c'),
             ('c', 'p1', 'session', 'done', 'conductor', NULL, 'c'),
             ('w', 'p1', 'session', 'done', 'worker', 'c', 'c')",
        )
        .execute(db)
        .await
        .unwrap();
    }

    async fn unread_at(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT unread_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn the_migration_keeps_old_runs_read() {
        let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        for entry in std::fs::read_dir(&all).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.as_str() < "0041" {
                std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
            }
        }
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&db).await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        seed(&db).await;

        sqlx::migrate!("./migrations").run(&db).await.unwrap();

        for id in ["s", "c", "w"] {
            assert_eq!(unread_at(&db, id).await, None, "{id}");
        }
    }

    #[tokio::test]
    async fn a_finished_turn_stamps_the_run_but_never_a_worker() {
        let db = test_db().await;
        let first = stamp_finished(&db, "s").await.expect("stamped");
        assert_eq!(unread_at(&db, "s").await.as_deref(), Some(first.as_str()));
        assert!(stamp_finished(&db, "c").await.is_some(), "a conductor reports for itself");
        assert_eq!(stamp_finished(&db, "w").await, None);
        assert_eq!(unread_at(&db, "w").await, None);
        assert_eq!(stamp_finished(&db, "missing").await, None);
        // Still unread from the last turn: the first stamp stays (oldest unread first).
        assert_eq!(stamp_finished(&db, "s").await.as_deref(), Some(first.as_str()));
    }

    #[tokio::test]
    async fn set_unread_turns_the_mark_on_and_off_and_reports_only_changes() {
        let db = test_db().await;
        let on = set_unread(&db, "s", true).await.unwrap().expect("changed");
        assert!(on.unread);
        assert_eq!(on.run_id, "s");
        assert_eq!(unread_at(&db, "s").await, on.unread_at);
        assert_eq!(set_unread(&db, "s", true).await.unwrap(), None, "already unread");

        let off = set_unread(&db, "s", false).await.unwrap().expect("changed");
        assert_eq!(off, UnreadPayload { run_id: "s".into(), unread: false, unread_at: None });
        assert_eq!(unread_at(&db, "s").await, None);
        assert_eq!(set_unread(&db, "s", false).await.unwrap(), None, "already read");
        assert_eq!(set_unread(&db, "missing", false).await.unwrap(), None);
    }

    #[tokio::test]
    async fn list_runs_returns_the_unread_stamp() {
        let db = test_db().await;
        let at = stamp_finished(&db, "s").await;
        let runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
        let of = |id: &str| runs.iter().find(|r| r.id == id).unwrap().unread_at.clone();
        assert_eq!(of("s"), at);
        assert_eq!(of("c"), None);
    }

    /// The body of `fn_start` (up to its closing brace at column 0) in `src`.
    fn body<'a>(src: &'a str, fn_start: &str) -> &'a str {
        let b = &src[src.find(fn_start).expect(fn_start)..];
        &b[..b.find("\n}\n").unwrap()]
    }

    #[test]
    fn a_finished_turn_stamps_the_run_after_its_status_and_before_run_done() {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let b = body(&src, "pub async fn drain_sidecar(");
        let hook = b.find("super::unread::mark_finished_unread(&app, &db_pool, &run_id).await;").expect("hook");
        assert_eq!(b.matches("unread::mark_finished_unread(").count(), 1);
        assert!(b.find("\"UPDATE runs SET status = ?, finished_at = ?").unwrap() < hook);
        assert!(hook < b.find("run:done:").unwrap());
    }

    #[test]
    fn a_failed_start_stamps_the_run_before_run_done() {
        let src = include_str!("start_failed.rs").replace("\r\n", "\n");
        let b = body(&src, "pub(crate) async fn mark_start_failed(");
        let hook = b.find("crate::runs::unread::mark_finished_unread(app, db, run_id).await;").expect("hook");
        assert!(hook < b.find("run:done:").unwrap());
    }
}
