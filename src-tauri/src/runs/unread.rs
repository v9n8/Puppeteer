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
//! The project tabs, the Dock badge and the palette's "next unread session"
//! need every project's unread runs, not only the loaded ones (UX-107):
//! `list_unread_runs`. History's "Mark all as read" is `mark_project_runs_read`.
//!
//! The state stays on this machine: no settings backup. The phone
//! app shows the mark in its run browser and reads a run it opens ([`mark_read`],
//! FX-20) or says it showed a turn's end on screen (`remote::read_mark`, FX-22).

use std::sync::OnceLock;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::db::Db;

/// Sent to every window when a run's unread state changed.
pub const UNREAD_EVENT: &str = "run:unread";

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct UnreadPayload {
    pub run_id: String,
    /// Lets a window count the run on its project's tab before it loaded that project.
    pub project_id: String,
    pub unread: bool,
    /// When it became unread; None once read.
    pub unread_at: Option<String>,
    /// Marked unread by hand: every window showing the run keeps the mark until
    /// the user leaves the run and opens it again (FX-19).
    pub held: bool,
}

/// A run that is unread now, with what a window needs to count and open it.
#[derive(Clone, Debug, Serialize, PartialEq, sqlx::FromRow)]
pub struct UnreadRun {
    pub run_id: String,
    pub project_id: String,
    pub unread_at: String,
    pub status: String,
}

/// Stamp a run whose turn just ended unread. A worker is left alone, and a run
/// already unread keeps its first stamp (the oldest unread finish). A run
/// marked `running` again (resumed meanwhile) is not stamped.
/// Returns the payload to announce when the run is unread now.
pub(crate) async fn stamp_finished(db: &Db, run_id: &str) -> Option<UnreadPayload> {
    let row: Option<(Option<String>, String)> = sqlx::query_as(
        "UPDATE runs SET unread_at = COALESCE(unread_at, ?) WHERE id = ? AND conductor_run_id IS NULL \
         AND status != 'running' AND side_of_run_id IS NULL RETURNING unread_at, project_id",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| tracing::warn!(event = "run_unread_stamp_failed", run_id = %run_id, error = %e))
    .ok()
    .flatten();
    row.map(|(unread_at, project_id)| UnreadPayload { run_id: run_id.to_string(), project_id, unread: true, unread_at, held: false })
}

/// The turn of `run_id` ended: stamp it unread and tell the windows. A window
/// showing it to the user clears it again at once. A snoozed session is back
/// first (TU-11): a snoozed run is never unread.
pub(crate) async fn mark_finished_unread(app: &AppHandle, db: &Db, run_id: &str) {
    super::snooze::unsnooze_on_activity(db, run_id).await;
    if let Some(payload) = stamp_finished(db, run_id).await {
        emit(app, payload);
    }
}

/// Set or clear the unread mark by hand or on reading. Returns the payload to
/// announce, None when nothing changed (already in that state, or no such run).
/// Only the user marks a run unread, so that payload holds the mark (`held`).
pub(crate) async fn set_unread(db: &Db, run_id: &str, unread: bool) -> Result<Option<UnreadPayload>, String> {
    let changed: Option<(Option<String>, String)> = if unread {
        sqlx::query_as(
            "UPDATE runs SET unread_at = ? WHERE id = ? AND unread_at IS NULL RETURNING unread_at, project_id",
        )
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(run_id)
        .fetch_optional(db)
        .await
    } else {
        sqlx::query_as(
            "UPDATE runs SET unread_at = NULL WHERE id = ? AND unread_at IS NOT NULL RETURNING unread_at, project_id",
        )
        .bind(run_id)
        .fetch_optional(db)
        .await
    }
    .map_err(|e| e.to_string())?;
    Ok(changed.map(|(unread_at, project_id)| UnreadPayload { run_id: run_id.to_string(), project_id, unread, unread_at, held: unread }))
}

/// A snooze came due (TU-11): the run is unread again like a finished turn, not
/// held like a mark by hand. Returns the payload to announce, None when it was
/// already unread.
pub(crate) async fn due_unread(db: &Db, run_id: &str) -> Result<Option<UnreadPayload>, String> {
    Ok(set_unread(db, run_id, true).await?.map(|payload| UnreadPayload { held: false, ..payload }))
}

/// [`due_unread`], told to the windows.
pub(crate) async fn mark_due_unread(app: &AppHandle, db: &Db, run_id: &str) {
    match due_unread(db, run_id).await {
        Ok(Some(payload)) => emit(app, payload),
        Ok(None) => {}
        Err(e) => tracing::warn!(event = "run_unread_due_failed", run_id = %run_id, error = %e),
    }
}

/// The app, so a path holding only the database (the phone's) can tell the
/// windows. Set once at startup; unset in tests, where nothing is emitted.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

/// The user read the run on the phone (FX-20, FX-22): clear the mark and tell
/// the windows. Returns whether it was unread.
pub(crate) async fn mark_read(db: &Db, run_id: &str) -> bool {
    match set_unread(db, run_id, false).await {
        Ok(Some(payload)) => {
            if let Some(app) = APP.get() {
                emit(app, payload);
            }
            true
        }
        Ok(None) => false,
        Err(e) => {
            tracing::warn!(event = "run_unread_clear_failed", run_id = %run_id, error = %e);
            false
        }
    }
}

/// Every unread run the user can open: not a worker, not in the Trash (itself
/// or through its project), not archived (put away: its mark stays, and comes
/// back with it, FX-19), not snoozed (TU-11). Oldest unread first.
pub(crate) async fn list_unread(db: &Db) -> Result<Vec<UnreadRun>, String> {
    sqlx::query_as(
        "SELECT r.id AS run_id, r.project_id, r.unread_at, r.status FROM runs r \
         JOIN projects p ON p.id = r.project_id \
         WHERE r.unread_at IS NOT NULL AND r.conductor_run_id IS NULL AND r.archived_at IS NULL \
           AND r.deleted_at IS NULL AND p.deleted_at IS NULL AND r.side_of_run_id IS NULL \
           AND r.snoozed_until IS NULL \
         ORDER BY r.unread_at, r.id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

/// "Mark all as read" in History: clear every unread run of one project.
/// Returns one payload per run it cleared.
pub(crate) async fn mark_project_read(db: &Db, project_id: &str) -> Result<Vec<UnreadPayload>, String> {
    let ids: Vec<String> = sqlx::query_scalar(
        "UPDATE runs SET unread_at = NULL WHERE project_id = ? AND unread_at IS NOT NULL AND deleted_at IS NULL \
         RETURNING id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(ids
        .into_iter()
        .map(|run_id| UnreadPayload { run_id, project_id: project_id.to_string(), unread: false, unread_at: None, held: false })
        .collect())
}

pub(super) fn emit(app: &AppHandle, payload: UnreadPayload) {
    if let Err(e) = app.emit(UNREAD_EVENT, payload) {
        tracing::warn!(event = "run_unread_emit_failed", error = %e);
    }
}

#[tauri::command]
pub async fn set_run_unread(app: AppHandle, db: State<'_, Db>, run_id: String, unread: bool) -> Result<(), String> {
    // Marked unread by hand: it must be in sight, so a snooze ends (TU-11).
    if unread {
        super::snooze::unsnooze_on_activity(db.inner(), &run_id).await;
    }
    if let Some(payload) = set_unread(db.inner(), &run_id, unread).await? {
        emit(&app, payload);
    }
    Ok(())
}

#[tauri::command]
pub async fn list_unread_runs(db: State<'_, Db>) -> Result<Vec<UnreadRun>, String> {
    list_unread(db.inner()).await
}

#[tauri::command]
pub async fn mark_project_runs_read(app: AppHandle, db: State<'_, Db>, project_id: String) -> Result<(), String> {
    for payload in mark_project_read(db.inner(), &project_id).await? {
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

    /// A turn already resumed (the row `running` again) is not stamped by the
    /// end of the turn before it.
    #[tokio::test]
    async fn a_running_run_is_not_stamped() {
        let db = test_db().await;
        sqlx::query("UPDATE runs SET status = 'running' WHERE id = 's'").execute(&db).await.unwrap();
        assert_eq!(stamp_finished(&db, "s").await, None);
        assert_eq!(unread_at(&db, "s").await, None);
        sqlx::query("UPDATE runs SET status = 'done' WHERE id = 's'").execute(&db).await.unwrap();
        assert!(stamp_finished(&db, "s").await.is_some());
    }

    #[tokio::test]
    async fn a_finished_turn_stamps_the_run_but_never_a_worker() {
        let db = test_db().await;
        let first = stamp_finished(&db, "s").await.expect("stamped");
        assert_eq!((first.project_id.as_str(), first.unread, first.held), ("p1", true, false));
        let first = first.unread_at.expect("stamp");
        assert_eq!(unread_at(&db, "s").await.as_deref(), Some(first.as_str()));
        assert!(stamp_finished(&db, "c").await.is_some(), "a conductor reports for itself");
        assert_eq!(stamp_finished(&db, "w").await, None);
        assert_eq!(unread_at(&db, "w").await, None);
        assert_eq!(stamp_finished(&db, "missing").await, None);
        // Still unread from the last turn: the first stamp stays (oldest unread first).
        assert_eq!(stamp_finished(&db, "s").await.and_then(|p| p.unread_at).as_deref(), Some(first.as_str()));
    }

    #[tokio::test]
    async fn set_unread_turns_the_mark_on_and_off_and_reports_only_changes() {
        let db = test_db().await;
        let on = set_unread(&db, "s", true).await.unwrap().expect("changed");
        assert!(on.unread);
        assert!(on.held, "a mark by hand holds in every window showing the run");
        assert_eq!((on.run_id.as_str(), on.project_id.as_str()), ("s", "p1"));
        assert_eq!(unread_at(&db, "s").await, on.unread_at);
        assert_eq!(set_unread(&db, "s", true).await.unwrap(), None, "already unread");

        let off = set_unread(&db, "s", false).await.unwrap().expect("changed");
        assert_eq!(off, UnreadPayload { run_id: "s".into(), project_id: "p1".into(), unread: false, unread_at: None, held: false });
        assert_eq!(unread_at(&db, "s").await, None);
        assert_eq!(set_unread(&db, "s", false).await.unwrap(), None, "already read");
        assert_eq!(set_unread(&db, "missing", false).await.unwrap(), None);
    }

    #[tokio::test]
    async fn list_runs_returns_the_unread_stamp() {
        let db = test_db().await;
        let at = stamp_finished(&db, "s").await.and_then(|p| p.unread_at);
        let runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
        let of = |id: &str| runs.iter().find(|r| r.id == id).unwrap().unread_at.clone();
        assert_eq!(of("s"), at);
        assert_eq!(of("c"), None);
    }

    /// A second project `p2` with an unread session `t`, a trashed one `gone`, and
    /// a trashed project `p3` whose session `lost` is unread; `w` of p1 marked by hand.
    async fn seed_more(db: &Db) {
        sqlx::query(
            "INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES
             ('p2', 'q', '/tmp/q', 'c', NULL), ('p3', 'r', '/tmp/r', 'c', 'gone')",
        )
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, created_at, unread_at, deleted_at) VALUES
             ('t', 'p2', 'session', 'failed', 'c', '2026-12-01T00:00:00Z', NULL),
             ('gone', 'p2', 'session', 'done', 'c', '2026-12-01T00:00:00Z', 'x'),
             ('lost', 'p3', 'session', 'done', 'c', '2026-12-01T00:00:00Z', NULL)",
        )
        .execute(db)
        .await
        .unwrap();
        sqlx::query("UPDATE runs SET unread_at = '2026-12-01T00:00:00Z' WHERE id = 'w'").execute(db).await.unwrap();
        sqlx::query("UPDATE runs SET unread_at = '2026-12-02T00:00:00Z' WHERE id IN ('s', 'c')").execute(db).await.unwrap();
    }

    #[tokio::test]
    async fn every_project_lists_its_unread_runs_oldest_first_but_no_worker_and_nothing_trashed() {
        let db = test_db().await;
        seed_more(&db).await;
        let list = list_unread(&db).await.unwrap();
        let ids: Vec<(&str, &str)> = list.iter().map(|r| (r.run_id.as_str(), r.project_id.as_str())).collect();
        assert_eq!(ids, [("t", "p2"), ("c", "p1"), ("s", "p1")]);
        assert_eq!(list[0].status, "failed");
        assert_eq!(list[0].unread_at, "2026-12-01T00:00:00Z");
    }

    #[tokio::test]
    async fn an_archived_run_is_put_away_so_it_is_not_listed_but_keeps_its_mark() {
        let db = test_db().await;
        seed_more(&db).await;
        sqlx::query("UPDATE runs SET archived_at = 'x' WHERE id = 't'").execute(&db).await.unwrap();
        let ids: Vec<String> = list_unread(&db).await.unwrap().into_iter().map(|r| r.run_id).collect();
        assert_eq!(ids, ["c", "s"]);
        assert!(unread_at(&db, "t").await.is_some(), "un-archiving brings the dot back");
    }

    #[tokio::test]
    async fn mark_all_read_clears_only_the_chosen_project() {
        let db = test_db().await;
        seed_more(&db).await;
        let mut cleared = mark_project_read(&db, "p1").await.unwrap();
        cleared.sort_by(|a, b| a.run_id.cmp(&b.run_id));
        let ids: Vec<&str> = cleared.iter().map(|p| p.run_id.as_str()).collect();
        assert_eq!(ids, ["c", "s", "w"]);
        assert!(cleared.iter().all(|p| !p.unread && p.unread_at.is_none() && p.project_id == "p1"));
        for id in ["s", "c", "w"] {
            assert_eq!(unread_at(&db, id).await, None, "{id}");
        }
        assert!(unread_at(&db, "t").await.is_some(), "another project keeps its marks");
        assert!(unread_at(&db, "lost").await.is_some());
        assert_eq!(mark_project_read(&db, "p1").await.unwrap(), Vec::new(), "nothing left to clear");
    }

    #[tokio::test]
    async fn reading_on_the_phone_clears_the_mark_once() {
        let db = test_db().await;
        stamp_finished(&db, "s").await.expect("stamped");
        assert!(mark_read(&db, "s").await, "cleared");
        assert_eq!(unread_at(&db, "s").await, None);
        assert!(!mark_read(&db, "s").await, "already read");
        assert!(!mark_read(&db, "missing").await);
    }

    #[tokio::test]
    async fn the_phone_run_list_carries_the_unread_mark() {
        let db = test_db().await;
        stamp_finished(&db, "s").await.expect("stamped");
        let runs = crate::remote::forwarder::build_run_list(&db, None).await;
        let json = |id: &str| serde_json::to_value(runs.iter().find(|r| r.id == id).unwrap()).unwrap();
        assert_eq!(json("s")["unread"], true);
        // Off the wire when read, like `archived`: an older Controller sees nothing new.
        assert!(json("c").get("unread").is_none());
    }

    /// The phone reads a run when it opens it, and when it reports that it
    /// showed a turn's end on screen (`mark_run_read`, FX-22). The host never
    /// guesses that a turn was seen: the forwarder marks nothing. The handlers
    /// need a live room, so the source is checked.
    #[test]
    fn the_phone_marks_a_run_read_on_open_and_when_it_says_it_showed_a_turn_end() {
        let call = "crate::runs::unread::mark_read(";
        let handler = include_str!("../remote/handler.rs").replace("\r\n", "\n");
        let open = body(&handler, "async fn handle_open_run(");
        assert_eq!(open.matches(call).count(), 1);
        assert!(open.find("accept(ctx, action").unwrap() < open.find(call).unwrap(), "only once the open is accepted");

        let fwd = include_str!("../remote/forwarder.rs").replace("\r\n", "\n");
        assert!(!fwd.contains("crate::runs::unread::"), "a turn's end is read only when the phone says so");
        assert!(!include_str!("unread.rs").contains(&["fn mark", "_seen("].concat()), "no guess left");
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
        let b = &format!("{b}{}", concat!(include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n"));
        let hook = b.find("super::unread::mark_finished_unread(&app, &db_pool, &run_id).await;").expect("hook");
        assert_eq!(b.matches("unread::mark_finished_unread(").count(), 1);
        assert!(b.find("super::drain_end::settle(").unwrap() < hook, "after the final status is written");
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
