//! Rewind refuses while another session runs in the same folder: both would
//! write the files at once. Which sessions those are, for the dialog (the
//! preview lists them) and for the refusal of [`super::rewind::rewind_run`].

use serde::Serialize;

use super::snapshots;
use super::RunRegistry;
use crate::db::Db;

/// A session running in the folder a rewind would write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusyRun {
    pub id: String,
    /// `runs.title` as stored (null when none); the UI falls back to the id.
    pub title: Option<String>,
    /// To open the session from the dialog; null only if its run row is gone.
    pub project_id: Option<String>,
}

/// The sessions that block a rewind of `run_id` to `turn`: every other run in
/// the registry that took a snapshot of the same folder.
pub(super) async fn busy_runs(db: &Db, registry: &RunRegistry, run_id: &str, turn: i64) -> Result<Vec<BusyRun>, String> {
    let workspace = snapshots::workspace_of_turn(db, run_id, turn).await?;
    let active: Vec<String> = registry.lock().await.keys().cloned().collect();
    busy_among(db, &active, run_id, &workspace.to_string_lossy()).await
}

/// [`busy_runs`] over the ids in the registry. Sorted by id, as the registry is
/// a `HashMap`: the names the dialog shows first stay the same on every check.
async fn busy_among(db: &Db, active: &[String], run_id: &str, workspace: &str) -> Result<Vec<BusyRun>, String> {
    let mut busy = Vec::new();
    for other in active.iter().filter(|id| *id != run_id) {
        // A snapshot row alone decides; the join only adds the names.
        let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT s.run_id, r.title, r.project_id FROM run_snapshots s LEFT JOIN runs r ON r.id = s.run_id \
             WHERE s.run_id = ? AND s.workspace = ? LIMIT 1",
        )
        .bind(other)
        .bind(workspace)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        if let Some((id, title, project_id)) = row {
            busy.push(BusyRun { id, title, project_id });
        }
    }
    busy.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(busy)
}

/// `folder_busy: [{"id","title","project_id"}, …]` — the code first, then the
/// detail, as the other rewind refusals (`snapshot_damaged: …`).
pub(super) fn folder_busy_error(busy: &[BusyRun]) -> String {
    // A list of plain strings always serialises; `[]` makes the UI fall back
    // to the sentence without names.
    let list = serde_json::to_string(busy).unwrap_or_else(|_| "[]".into());
    format!("folder_busy: {list}")
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn add_run(db: &Db, id: &str, title: Option<&str>) {
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at, title) VALUES (?, 'p1', 'session', 'c', ?)")
            .bind(id)
            .bind(title)
            .execute(db)
            .await
            .unwrap();
    }

    async fn add_snapshot(db: &Db, run_id: &str, turn: i64, workspace: &str) {
        sqlx::query("INSERT INTO run_snapshots (run_id, turn, created_at, workspace, status, manifest_sha) \
             VALUES (?, ?, '2026-12-08T00:00:00.000Z', ?, 'ok', 'm')")
            .bind(run_id)
            .bind(turn)
            .bind(workspace)
            .execute(db)
            .await
            .unwrap();
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[tokio::test]
    async fn sessions_with_a_snapshot_of_the_folder_are_listed_by_id() {
        let db = crate::runs::bookmarks::tests::db_with_run("a").await;
        add_snapshot(&db, "a", 1, "/f").await;
        add_run(&db, "c", Some("Feedback layout")).await;
        add_snapshot(&db, "c", 1, "/f").await;
        add_run(&db, "b", None).await;
        add_snapshot(&db, "b", 1, "/f").await;
        add_snapshot(&db, "b", 2, "/f").await;

        let busy = busy_among(&db, &ids(&["c", "b"]), "a", "/f").await.unwrap();
        assert_eq!(
            busy,
            vec![
                BusyRun { id: "b".into(), title: None, project_id: Some("p1".into()) },
                BusyRun { id: "c".into(), title: Some("Feedback layout".into()), project_id: Some("p1".into()) },
            ]
        );
    }

    #[tokio::test]
    async fn only_other_active_sessions_in_the_same_folder_block() {
        let db = crate::runs::bookmarks::tests::db_with_run("a").await;
        add_snapshot(&db, "a", 1, "/f").await;
        // Another folder.
        add_run(&db, "elsewhere", Some("x")).await;
        add_snapshot(&db, "elsewhere", 1, "/g").await;
        // Running, but no snapshot taken anywhere yet.
        add_run(&db, "fresh", Some("y")).await;
        // A snapshot of the folder, but not running.
        add_run(&db, "stopped", Some("z")).await;
        add_snapshot(&db, "stopped", 1, "/f").await;

        // The run being rewound never blocks itself, even when it is active.
        let busy = busy_among(&db, &ids(&["a", "elsewhere", "fresh"]), "a", "/f").await.unwrap();
        assert_eq!(busy, vec![]);
    }

    #[tokio::test]
    async fn the_lookup_starts_from_the_folder_of_the_turn() {
        let db = crate::runs::bookmarks::tests::db_with_run("a").await;
        add_snapshot(&db, "a", 1, "/f").await;
        add_run(&db, "b", Some("B")).await;
        add_snapshot(&db, "b", 1, "/f").await;
        let registry = crate::runs::new_registry();
        // An empty registry: nothing runs, nothing blocks.
        assert_eq!(busy_runs(&db, &registry, "a", 1).await.unwrap(), vec![]);
        // A turn without a snapshot fails as the preview does.
        assert_eq!(busy_runs(&db, &registry, "a", 9).await.unwrap_err(), "snapshot_not_found");
    }

    // The refusal through `rewind` itself, with a session really running. A
    // stale fingerprint would fail with `files_changed`: getting `folder_busy`
    // shows the check still comes first, before the restore and the log cut.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_rewind_is_refused_while_another_session_runs_in_the_folder() {
        let db = crate::runs::bookmarks::tests::db_with_run("a").await;
        add_snapshot(&db, "a", 1, "/f").await;
        add_run(&db, "b", Some("Feedback layout")).await;
        add_snapshot(&db, "b", 1, "/f").await;
        let registry = running("b").await;

        let e = super::super::rewind::rewind(&db, &registry, "a", 1, "stale").await.unwrap_err();
        let b = BusyRun { id: "b".into(), title: Some("Feedback layout".into()), project_id: Some("p1".into()) };
        assert_eq!(e, folder_busy_error(&[b]));

        // Once it stopped, the same rewind gets past the check.
        registry.lock().await.clear();
        let e = super::super::rewind::rewind(&db, &registry, "a", 1, "stale").await.unwrap_err();
        assert!(!e.starts_with("folder_busy"), "{e}");
    }

    /// A registry where `run_id` runs, its "sidecar" being `cat`.
    #[cfg(unix)]
    async fn running(run_id: &str) -> RunRegistry {
        use crate::runs::stdin_writer::SidecarInput;
        use crate::runs::{RunHandles, TurnGate};
        use std::sync::Arc;
        use tokio::sync::Mutex;

        let mut child = tokio::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        let registry = crate::runs::new_registry();
        registry.lock().await.insert(
            run_id.to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate::default(),
                generation: 0,
            },
        );
        registry
    }

    #[test]
    fn the_refusal_carries_the_code_then_the_sessions_as_json() {
        let busy = vec![
            BusyRun { id: "bb297d52-1".into(), title: Some("Fix: the dialog".into()), project_id: Some("p1".into()) },
            BusyRun { id: "c".into(), title: None, project_id: None },
        ];
        let e = folder_busy_error(&busy);
        assert!(e.starts_with("folder_busy: "), "{e}");
        assert_eq!(e.split(':').next(), Some("folder_busy"));
        let list: serde_json::Value = serde_json::from_str(&e["folder_busy: ".len()..]).unwrap();
        assert_eq!(
            list,
            serde_json::json!([
                { "id": "bb297d52-1", "title": "Fix: the dialog", "project_id": "p1" },
                { "id": "c", "title": null, "project_id": null },
            ])
        );
    }
}
