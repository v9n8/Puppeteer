//! Archive a session (CA-08): `runs.archived_at` puts it away from History and the
//! Board without deleting it. Independent of the Trash (`deleted_at`): nothing is
//! purged, search still finds it, and the History / Board filter it on screen.
//!
//! A conductor takes the workers that are not archived yet along, all under one
//! stamp, so unarchiving it brings back exactly that set (like a Trash restore).
//! A new message from the user (desktop or phone) unarchives the session on its
//! own: [`unarchive_on_activity`] and the `run:unarchived` event the windows toast.
//!
//! Every archive change sends the paired phone fresh lists ([`notify_lists_changed`]),
//! so its Inbox drops or brings back the session at once.

use std::sync::OnceLock;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::db::Db;
use crate::runs::RunRegistry;

/// Sent when a session left the archive because a message was sent to it.
pub const UNARCHIVED_EVENT: &str = "run:unarchived";

/// The app, for [`UNARCHIVED_EVENT`]: the message paths that unarchive only hold
/// the database. Set once at startup; unset in tests, where nothing is emitted.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

/// What [`set_run_archived`] changed.
#[derive(Debug, Serialize, PartialEq)]
pub struct ArchiveOutcome {
    /// The session and the workers that moved with it; empty when nothing changed.
    pub run_ids: Vec<String>,
    /// The stamp now on those runs; None after an unarchive.
    pub archived_at: Option<String>,
}

#[derive(Clone, Serialize)]
struct UnarchivedPayload {
    run_id: String,
    run_ids: Vec<String>,
}

fn err(e: sqlx::Error) -> String {
    e.to_string()
}

#[tauri::command]
pub async fn set_run_archived(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    archived: bool,
) -> Result<ArchiveOutcome, String> {
    let outcome = if archived {
        let now = chrono::Utc::now().to_rfc3339();
        let run_ids = archive_tree(db.inner(), registry.inner(), &run_id, &now).await?;
        ArchiveOutcome { run_ids, archived_at: Some(now) }
    } else {
        ArchiveOutcome { run_ids: unarchive_tree(db.inner(), &run_id).await?, archived_at: None }
    };
    if !outcome.run_ids.is_empty() {
        notify_lists_changed();
    }
    Ok(outcome)
}

/// Sessions moved in or out of the archive: a paired Controller gets fresh run lists
/// (no-op with Remote Control off, and in tests, where `APP` is unset).
pub(crate) fn notify_lists_changed() {
    if let Some(bus) = APP.get().and_then(|app| app.try_state::<crate::remote::RemoteBus>()) {
        bus.publish(crate::remote::RemoteRunEvent::ListsChanged);
    }
}

/// Refuse while the session or a worker of it is active: a live process (a turn,
/// or background tasks keeping it up) or a status still `running`.
async fn ensure_archivable(db: &Db, registry: &RunRegistry, run_id: &str) -> Result<(), String> {
    let status: Option<String> = sqlx::query_scalar("SELECT status FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(err)?;
    let status = status.ok_or_else(|| "run not found".to_string())?;
    let workers: Vec<(String, String)> =
        sqlx::query_as("SELECT id, status FROM runs WHERE conductor_run_id = ?1 AND id != ?1")
            .bind(run_id)
            .fetch_all(db)
            .await
            .map_err(err)?;
    let (live, worker_live) = {
        let reg = registry.lock().await;
        (reg.contains_key(run_id), workers.iter().any(|(id, _)| reg.contains_key(id)))
    };
    if live || status == "running" {
        return Err("Session is still running — stop it before archiving".to_string());
    }
    if worker_live || workers.iter().any(|(_, s)| s == "running") {
        return Err("A worker of this session is still running — stop it before archiving".to_string());
    }
    Ok(())
}

/// Stamp the session and its workers not archived yet with `now`. Returns the ids
/// stamped: empty when the session already is archived. The agent's
/// `session_archive` repeats this cascade and [`unarchive_tree`]'s
/// (`sidecar-mcp/lib/session-tools.mjs`): change both.
pub(crate) async fn archive_tree(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    now: &str,
) -> Result<Vec<String>, String> {
    ensure_archivable(db, registry, run_id).await?;
    let already: Option<String> = sqlx::query_scalar("SELECT archived_at FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(err)?;
    if already.is_some() {
        return Ok(Vec::new());
    }
    const TREE: &str = "(id = ?1 OR conductor_run_id = ?1) AND archived_at IS NULL";
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM runs WHERE {TREE} ORDER BY id"))
        .bind(run_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(err)?;
    sqlx::query(&format!("UPDATE runs SET archived_at = ?2 WHERE {TREE}"))
        .bind(run_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    tx.commit().await.map_err(err)?;
    for id in &ids {
        crate::runs::auto_send::cancel_pending(db, id).await;
        crate::runs::warm_idle::discard(registry, id).await;
    }
    Ok(ids)
}

/// Clear the session's stamp and that of the workers archived with it (same
/// stamp); a worker archived on its own earlier stays archived. Returns the ids.
pub(crate) async fn unarchive_tree(db: &Db, run_id: &str) -> Result<Vec<String>, String> {
    // A side chat (TU-09) reads as not archived: closed is closed, and reopening
    // one would be a second open side chat of its main session.
    let at: Option<Option<String>> =
        sqlx::query_scalar("SELECT CASE WHEN side_of_run_id IS NULL THEN archived_at END FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .map_err(err)?;
    let Some(at) = at.ok_or_else(|| "run not found".to_string())? else {
        return Ok(Vec::new());
    };
    const TREE: &str = "(id = ?1 OR (conductor_run_id = ?1 AND archived_at = ?2))";
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM runs WHERE {TREE} ORDER BY id"))
        .bind(run_id)
        .bind(&at)
        .fetch_all(&mut *tx)
        .await
        .map_err(err)?;
    sqlx::query(&format!("UPDATE runs SET archived_at = NULL WHERE {TREE}"))
        .bind(run_id)
        .bind(&at)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    tx.commit().await.map_err(err)?;
    Ok(ids)
}

/// The user sent `run_id` a message (or resumed it): an archived session comes
/// back to History, and the windows hear it to say why. True when it was archived.
/// A failure only costs the unarchive, never the message.
pub(crate) async fn unarchive_on_activity(db: &Db, run_id: &str) -> bool {
    let run_ids = match unarchive_tree(db, run_id).await {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(event = "run_unarchive_failed", run_id = %run_id, error = %e);
            return false;
        }
    };
    if run_ids.is_empty() {
        return false;
    }
    if let Some(app) = APP.get() {
        let _ = app.emit(UNARCHIVED_EVENT, UnarchivedPayload { run_id: run_id.to_string(), run_ids });
    }
    notify_lists_changed();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::session_flags::tests::{add_run, test_db};

    async fn archived_at(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT archived_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(db).await.unwrap();
    }

    /// A conductor `c` with workers `w1`, `w2`, and a plain session `s`.
    async fn tree() -> Db {
        let db = test_db().await;
        for id in ["c", "w1", "w2", "s"] {
            add_run(&db, id, "p1", None).await;
        }
        exec(&db, "UPDATE runs SET status = 'done'").await;
        exec(&db, "UPDATE runs SET role = 'conductor' WHERE id = 'c'").await;
        exec(&db, "UPDATE runs SET conductor_run_id = 'c', role = 'worker' WHERE id IN ('w1', 'w2')").await;
        db
    }

    #[tokio::test]
    async fn archive_and_unarchive_a_session() {
        let db = tree().await;
        let reg = RunRegistry::default();
        assert_eq!(archive_tree(&db, &reg, "s", "t1").await.unwrap(), ["s"]);
        assert_eq!(archived_at(&db, "s").await.as_deref(), Some("t1"));
        assert_eq!(archived_at(&db, "c").await, None);
        // Archiving again changes nothing, the first stamp stays.
        assert!(archive_tree(&db, &reg, "s", "t2").await.unwrap().is_empty());
        assert_eq!(archived_at(&db, "s").await.as_deref(), Some("t1"));

        assert_eq!(unarchive_tree(&db, "s").await.unwrap(), ["s"]);
        assert_eq!(archived_at(&db, "s").await, None);
        assert!(unarchive_tree(&db, "s").await.unwrap().is_empty());
        assert!(unarchive_tree(&db, "gone").await.is_err());
        assert!(archive_tree(&db, &reg, "gone", "t").await.is_err());
    }

    #[tokio::test]
    async fn a_conductor_takes_its_workers_and_brings_back_only_those() {
        let db = tree().await;
        let reg = RunRegistry::default();
        // w2 was archived on its own before.
        assert_eq!(archive_tree(&db, &reg, "w2", "t0").await.unwrap(), ["w2"]);
        assert_eq!(archive_tree(&db, &reg, "c", "t1").await.unwrap(), ["c", "w1"]);
        assert_eq!(archived_at(&db, "w1").await.as_deref(), Some("t1"));
        assert_eq!(archived_at(&db, "w2").await.as_deref(), Some("t0"));

        assert_eq!(unarchive_tree(&db, "c").await.unwrap(), ["c", "w1"]);
        assert_eq!(archived_at(&db, "w1").await, None);
        assert_eq!(archived_at(&db, "w2").await.as_deref(), Some("t0"), "archived on its own: stays");
    }

    #[tokio::test]
    async fn a_running_session_or_worker_is_refused_and_nothing_changes() {
        let db = tree().await;
        let reg = RunRegistry::default();
        exec(&db, "UPDATE runs SET status = 'running' WHERE id = 's'").await;
        let e = archive_tree(&db, &reg, "s", "t").await.unwrap_err();
        assert!(e.contains("still running"), "{e}");

        exec(&db, "UPDATE runs SET status = 'running' WHERE id = 'w2'").await;
        let e = archive_tree(&db, &reg, "c", "t").await.unwrap_err();
        assert!(e.contains("worker"), "{e}");
        for id in ["s", "c", "w1", "w2"] {
            assert_eq!(archived_at(&db, id).await, None, "{id}");
        }
    }

    #[tokio::test]
    async fn activity_unarchives_the_session_once() {
        let db = tree().await;
        let reg = RunRegistry::default();
        archive_tree(&db, &reg, "c", "t1").await.unwrap();
        assert!(unarchive_on_activity(&db, "c").await);
        assert_eq!(archived_at(&db, "c").await, None);
        assert_eq!(archived_at(&db, "w1").await, None);
        // Not archived (any more), or unknown: nothing to do.
        assert!(!unarchive_on_activity(&db, "c").await);
        assert!(!unarchive_on_activity(&db, "gone").await);
    }

    /// The phone's run list says which sessions are archived (its Inbox leaves
    /// them out); the field stays off the wire when unset, for older Controllers.
    #[tokio::test]
    async fn the_remote_run_list_marks_archived_sessions() {
        let db = tree().await;
        archive_tree(&db, &RunRegistry::default(), "s", "t1").await.unwrap();
        let runs = crate::remote::forwarder::build_run_list(&db, None).await;
        let json = |id: &str| serde_json::to_value(runs.iter().find(|r| r.id == id).unwrap()).unwrap();
        assert_eq!(json("s")["archived"], true);
        assert!(json("c").get("archived").is_none());
    }

    // The message paths are glue in runs.rs (over the size ceiling): check in the
    // source that a user's message and a user's resume both unarchive, and that
    // an agent-driven one (stamp_activity = false) does not.
    #[test]
    fn user_message_and_resume_unarchive() {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        let section = |from: &str, to: &str| {
            let body = &src[src.find(from).unwrap()..];
            body[..body.find(to).unwrap()].to_string()
        };
        let hook = "crate::commands::run_archive::unarchive_on_activity(";
        for body in [
            section("pub(crate) async fn send_user_message_inner(", "\n}\n"),
            section("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let at = body.find(hook).expect("unarchive hook");
            assert!(body[..at].trim_end().ends_with("if stamp_activity {"), "the hook opens a stamp_activity block");
            assert_eq!(body.matches(hook).count(), 1);
        }
    }

    // Q5: the first message of a session never started (start_run) unarchives it
    // too; any start stamps the run active, so it never runs from the archive.
    #[test]
    fn starting_a_run_unarchives_it() {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        let body = &src[src.find("pub(crate) async fn start_run_inner(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let hook = "crate::commands::run_archive::unarchive_on_activity(db, &payload.run_id)";
        assert_eq!(body.matches(hook).count(), 1, "one unarchive hook in start_run_inner");
        let running = body.find("super::start_mark::mark_running(").expect("the mark-running update");
        assert!(body.find(hook).unwrap() > running, "unarchive once the run is marked running");
    }

    // CR R-4: the phone's Inbox hears every archive change from the desktop, not
    // only the auto-archive's (which publishes in `archive_auto`).
    #[test]
    fn archive_changes_send_the_phone_fresh_lists() {
        let src = include_str!("run_archive.rs").replace("\r\n", "\n");
        let body = |from: &str| {
            let b = &src[src.find(from).unwrap()..];
            b[..b.find("\n}\n").unwrap()].to_string()
        };
        let set = body("pub async fn set_run_archived(");
        assert!(set.contains("if !outcome.run_ids.is_empty() {\n        notify_lists_changed();"));
        let activity = body("pub(crate) async fn unarchive_on_activity(");
        assert!(activity.contains("notify_lists_changed();\n    true"), "after a real unarchive only");
        let sidecar = concat!(include_str!("../runs/sidecar.rs"), include_str!("../runs/sidecar/drain_tick.rs"), include_str!("../runs/sidecar/drain_line.rs"), include_str!("../runs/sidecar/drain_result.rs"), include_str!("../runs/sidecar/drain_tail.rs"));
        assert!(sidecar.contains("if session_tools.lists_changed(v) {"), "an agent's session tools too");
    }

    /// The app's database file with a conductor `c` and its worker `w1`, both idle.
    async fn conductor_with_worker() -> crate::db::test_support::AppDb {
        let app = crate::db::test_support::AppDb::open().await;
        app.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p1', 'c')").await;
        for id in ["c", "w1"] {
            add_run(&app.db, id, "p1", None).await;
        }
        app.exec("UPDATE runs SET status = 'done'").await;
        app.exec("UPDATE runs SET role = 'conductor' WHERE id = 'c'").await;
        app.exec("UPDATE runs SET conductor_run_id = 'c', role = 'worker' WHERE id = 'w1'").await;
        app
    }

    /// Another writer holds the write lock when the user archives: the archive waits for it
    /// instead of failing with "database is locked".
    #[tokio::test]
    async fn archive_waits_for_a_concurrent_writer() {
        let app = conductor_with_worker().await;
        let reg = RunRegistry::default();
        let ids = app.under_concurrent_writer(archive_tree(&app.db, &reg, "c", "t1")).await.unwrap();
        assert_eq!(ids, ["c", "w1"]);
        for id in ["c", "w1"] {
            assert_eq!(archived_at(&app.db, id).await.as_deref(), Some("t1"), "{id}");
        }
        app.close().await;
    }

    /// The same for unarchiving (a click, or the user's next message to an archived session).
    #[tokio::test]
    async fn unarchive_waits_for_a_concurrent_writer() {
        let app = conductor_with_worker().await;
        archive_tree(&app.db, &RunRegistry::default(), "c", "t1").await.unwrap();
        let ids = app.under_concurrent_writer(unarchive_tree(&app.db, "c")).await.unwrap();
        assert_eq!(ids, ["c", "w1"]);
        for id in ["c", "w1"] {
            assert_eq!(archived_at(&app.db, id).await, None, "{id}");
        }
        app.close().await;
    }
}
