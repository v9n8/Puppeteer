//! The run a schedule opened last (`last_run_id`), as it ended: the list shows
//! the real result instead of "last run at" (C-1).

use serde::Serialize;
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LastRun {
    pub run_id: String,
    pub status: String,
    pub end_reason: Option<String>,
    pub started_at: Option<String>,
    /// `runs.finished_at`.
    pub ended_at: Option<String>,
    /// A running run blocked on a permission prompt. Read from the backend's
    /// pending store, so it holds for a scheduled run no window has opened.
    pub waiting_permission: bool,
}

/// Joined after `FROM schedules`. A plain projection of `runs` (no WHERE) so
/// SQLite flattens it into a primary-key lookup; the renamed columns keep the
/// schedule columns (`id`, `project_id`, `deleted_at`, …) unambiguous. A run in
/// the Trash or purged gives no row.
pub(super) const JOIN: &str = "LEFT JOIN (SELECT id AS lr_id, status AS lr_status, end_reason AS lr_end_reason, \
     started_at AS lr_started_at, finished_at AS lr_ended_at, deleted_at AS lr_deleted_at FROM runs) lr \
     ON lr.lr_id = schedules.last_run_id AND lr.lr_deleted_at IS NULL";
pub(super) const COLUMNS: &str = "lr_id, lr_status, lr_end_reason, lr_started_at, lr_ended_at";

pub(super) fn from_row(r: &sqlx::sqlite::SqliteRow) -> Option<LastRun> {
    // The runner's listing does not join `runs` (`list_for_runner`).
    r.try_column("lr_id").ok()?;
    let run_id: String = r.get::<Option<String>, _>("lr_id")?;
    let status: String = r.get("lr_status");
    let waiting_permission = status == "running" && !crate::runs::permission::pending_for(&run_id).is_empty();
    Some(LastRun {
        run_id,
        status,
        end_reason: r.get("lr_end_reason"),
        started_at: r.get("lr_started_at"),
        ended_at: r.get("lr_ended_at"),
        waiting_permission,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, input};
    use super::super::{get, list, save, Timing};
    use super::LastRun;
    use crate::db::Db;
    use crate::runs::permission::{take_pending, track_pending, PermissionRequestEvent};

    async fn schedule_on(db: &Db, last_run_id: Option<&str>) -> String {
        let id = save(db, input(None, Timing::Interval { every_minutes: 30, anchor: None }), &chrono::Local::now())
            .await
            .unwrap()
            .id;
        sqlx::query("UPDATE schedules SET last_run_id = ? WHERE id = ?")
            .bind(last_run_id)
            .bind(&id)
            .execute(db)
            .await
            .unwrap();
        id
    }

    async fn run(db: &Db, id: &str, status: &str, end_reason: Option<&str>, finished: Option<&str>, deleted: Option<&str>) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, created_at, started_at, finished_at, end_reason, deleted_at) \
             VALUES (?, 'p1', 'session', ?, 'c', '2026-12-31T02:00:00Z', ?, ?, ?)",
        )
        .bind(id)
        .bind(status)
        .bind(finished)
        .bind(end_reason)
        .bind(deleted)
        .execute(db)
        .await
        .unwrap();
    }

    fn last(run_id: &str, status: &str, end_reason: Option<&str>, ended_at: Option<&str>) -> Option<LastRun> {
        Some(LastRun {
            run_id: run_id.into(),
            status: status.into(),
            end_reason: end_reason.map(str::to_string),
            started_at: Some("2026-12-31T02:00:00Z".into()),
            ended_at: ended_at.map(str::to_string),
            waiting_permission: false,
        })
    }

    #[tokio::test]
    async fn list_reports_how_the_last_run_ended() {
        let db = db().await;
        let end = Some("2026-12-31T02:12:00Z");
        run(&db, "r-done", "done", None, end, None).await;
        run(&db, "r-quota", "cancelled", Some("quota"), end, None).await;
        run(&db, "r-live", "running", None, None, None).await;
        run(&db, "r-trash", "done", None, end, Some("2026-12-31T03:00:00Z")).await;
        let cases = [
            (Some("r-done"), last("r-done", "done", None, end)),
            (Some("r-quota"), last("r-quota", "cancelled", Some("quota"), end)),
            (Some("r-live"), last("r-live", "running", None, None)),
            (Some("r-purged"), None),
            (Some("r-trash"), None),
            (None, None),
        ];
        let mut ids = Vec::new();
        for (run_id, _) in &cases {
            ids.push(schedule_on(&db, *run_id).await);
        }
        let listed = list(&db).await.unwrap();
        for (id, (run_id, want)) in ids.iter().zip(cases) {
            let s = listed.iter().find(|s| &s.id == id).unwrap();
            assert_eq!(s.last_run, want, "{run_id:?}");
        }
    }

    #[tokio::test]
    async fn get_returns_the_same_last_run_as_list() {
        let db = db().await;
        run(&db, "r-failed", "failed", Some("no_result"), Some("2026-12-31T02:05:00Z"), None).await;
        let id = schedule_on(&db, Some("r-failed")).await;
        let got = get(&db, &id).await.unwrap().last_run;
        assert_eq!(got, last("r-failed", "failed", Some("no_result"), Some("2026-12-31T02:05:00Z")));
        assert_eq!(list(&db).await.unwrap()[0].last_run, got);
    }

    #[tokio::test]
    async fn a_running_run_with_an_open_prompt_waits_for_permission() {
        let db = db().await;
        // The pending store is process-wide: ids no other test uses.
        let (waiting, done) = ("sh02-last-run-waiting", "sh02-last-run-done");
        run(&db, waiting, "running", None, None, None).await;
        run(&db, done, "done", None, Some("2026-12-31T02:12:00Z"), None).await;
        let waiting_id = schedule_on(&db, Some(waiting)).await;
        let done_id = schedule_on(&db, Some(done)).await;
        assert!(!get(&db, &waiting_id).await.unwrap().last_run.unwrap().waiting_permission);
        for run_id in [waiting, done] {
            let event = PermissionRequestEvent { run_id: run_id.into(), request_id: "q1".into(), ..Default::default() };
            track_pending(event, None);
        }
        let shown = get(&db, &waiting_id).await.unwrap().last_run.unwrap();
        let ended = get(&db, &done_id).await.unwrap().last_run.unwrap();
        for run_id in [waiting, done] {
            take_pending(run_id, "q1");
        }
        assert!(shown.waiting_permission);
        assert!(!ended.waiting_permission, "only a running run waits");
    }

    #[test]
    fn last_run_serializes_as_the_contract() {
        let v = serde_json::to_value(last("r1", "done", None, None)).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["end_reason", "ended_at", "run_id", "started_at", "status", "waiting_permission"]);
    }
}
