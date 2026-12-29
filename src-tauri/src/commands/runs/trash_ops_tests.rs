use super::*;
use crate::conductor::ConductorState;

struct Fx {
    db: Db,
    dir: PathBuf,
    registry: RunRegistry,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn log(&self, id: &str) -> PathBuf {
        self.dir.join(".puppeteer").join("runs").join(format!("{id}.log"))
    }

    async fn deleted_at(&self, table: &str, id: &str) -> Option<String> {
        sqlx::query_scalar(&format!("SELECT deleted_at FROM {table} WHERE id = ?"))
            .bind(id)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }
}

/// Project `p1` (a temp folder) with session `s` (workers `w1`, `w2`),
/// session `other`, a log per run, and a note link + audit row on `s` and `w1`.
async fn fx() -> Fx {
    let dir = std::env::temp_dir().join(format!("puppeteer-trash-{}", Uuid::new_v4()));
    fs::create_dir_all(dir.join(".puppeteer").join("runs")).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let fx = Fx { db, dir, registry: crate::runs::new_registry() };
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', ?, 'c')")
        .bind(fx.dir.to_string_lossy().to_string())
        .execute(&fx.db)
        .await
        .unwrap();
    fx.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, role, conductor_run_id) VALUES \
         ('s', 'p1', 'session', 'done', 'codex', 'c', 'conductor', NULL), \
         ('w1', 'p1', 'session', 'done', 'codex', 'c', 'worker', 's'), \
         ('w2', 'p1', 'session', 'error', 'codex', 'c', 'worker', 's'), \
         ('other', 'p1', 'session', 'done', 'codex', 'c', 'conductor', NULL)",
    )
    .await;
    fx.exec("INSERT INTO notes (id, position, created_at, updated_at) VALUES ('n1', 0, 'c', 'c')").await;
    fx.exec(
        "INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES \
         ('n1', 's', 'p1', 'manual', 'c'), ('n1', 'w1', 'p1', 'manual', 'c')",
    )
    .await;
    fx.exec(
        "INSERT INTO remote_audit (id, ts, run_id, action, result) VALUES \
         ('a1', 'c', 's', 'send_user_message', 'accepted')",
    )
    .await;
    for id in ["s", "w1", "w2", "other"] {
        fs::write(fx.log(id), "x").unwrap();
    }
    fx
}

const NOW: &str = "2026-11-10T00:00:00+00:00";

#[tokio::test]
async fn trash_keeps_everything_and_restore_brings_the_tree_back() {
    let fx = fx().await;
    let cst = ConductorState::new();
    let token = cst.register_session("s", "p1", 3);

    let mut ids = trash_run_tree(&fx.db, &fx.registry, Some(&cst), "s", NOW).await.unwrap();
    ids.sort();
    assert_eq!(ids, ["s", "w1", "w2"], "the session takes its workers along");
    for id in ["s", "w1", "w2"] {
        assert_eq!(fx.deleted_at("runs", id).await.as_deref(), Some(NOW), "{id}");
        assert!(fx.log(id).exists(), "{id} log must stay until a purge");
    }
    assert_eq!(fx.deleted_at("runs", "other").await, None);
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs").await, 2, "links stay");
    assert_eq!(fx.count("SELECT COUNT(*) FROM remote_audit").await, 1, "audit stays");
    assert!(cst.session("s").is_none() && cst.resolve_token(&token).is_none(), "token revoked");
    let listed: Vec<String> = crate::commands::github::list_runs_inner(&fx.db, "p1")
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(listed, ["other"]);
    // Trashing again changes nothing.
    assert!(trash_run_tree(&fx.db, &fx.registry, None, "s", "later").await.unwrap().is_empty());

    let mut outcome = restore_run_inner(&fx.db, "s").await.unwrap();
    outcome.run_ids.sort();
    assert_eq!(
        outcome,
        RestoreOutcome { run_ids: vec!["s".into(), "w1".into(), "w2".into()], project_restored: false }
    );
    for id in ["s", "w1", "w2"] {
        assert_eq!(fx.deleted_at("runs", id).await, None, "{id}");
    }
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs").await, 2);
}

#[tokio::test]
async fn restoring_a_session_leaves_a_worker_trashed_on_its_own() {
    let fx = fx().await;
    trash_run_tree(&fx.db, &fx.registry, None, "w2", "2026-11-01T00:00:00+00:00").await.unwrap();
    assert_eq!(trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.unwrap().len(), 2);
    restore_run_inner(&fx.db, "s").await.unwrap();
    assert_eq!(fx.deleted_at("runs", "w1").await, None);
    assert!(fx.deleted_at("runs", "w2").await.is_some());
}

#[tokio::test]
async fn a_running_session_or_worker_is_not_trashed() {
    let fx = fx().await;
    fx.exec("UPDATE runs SET status = 'running' WHERE id = 'w2'").await;
    assert!(trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.is_err());
    fx.exec("UPDATE runs SET status = 'done' WHERE id = 'w2'").await;
    fx.exec("UPDATE runs SET status = 'running' WHERE id = 's'").await;
    assert!(trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.is_err());
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE deleted_at IS NOT NULL").await, 0);
    assert!(trash_run_tree(&fx.db, &fx.registry, None, "nope", NOW).await.is_err());
}

#[tokio::test]
async fn restoring_a_session_restores_its_trashed_project() {
    let fx = fx().await;
    trash_run_tree(&fx.db, &fx.registry, None, "other", NOW).await.unwrap();
    fx.exec("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").await;
    let outcome = restore_run_inner(&fx.db, "other").await.unwrap();
    assert_eq!(outcome, RestoreOutcome { run_ids: vec!["other".into()], project_restored: true });
    assert_eq!(fx.deleted_at("projects", "p1").await, None);
    // A live session of a trashed project: only the project comes back.
    fx.exec("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").await;
    let outcome = restore_run_inner(&fx.db, "other").await.unwrap();
    assert_eq!(outcome, RestoreOutcome { run_ids: vec![], project_restored: true });
    assert!(restore_run_inner(&fx.db, "nope").await.is_err());
}

#[tokio::test]
async fn only_runs_in_the_trash_can_be_purged_and_a_purge_cleans_up_as_before() {
    let fx = fx().await;
    assert!(!run_in_trash(&fx.db, "s").await.unwrap());
    fx.exec("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").await;
    assert!(run_in_trash(&fx.db, "s").await.unwrap(), "a run of a trashed project is in the Trash");
    fx.exec("UPDATE projects SET deleted_at = NULL WHERE id = 'p1'").await;
    trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.unwrap();
    assert!(run_in_trash(&fx.db, "w1").await.unwrap());
    assert!(run_in_trash(&fx.db, "nope").await.is_err());

    // The purge is the old delete: rows, logs, links and conductor rows go.
    fx.exec("INSERT INTO conductor_sessions (id, project_id, goal, status, max_workers, created_at) VALUES ('s', 'p1', '', 'done', 3, 'c')").await;
    let outcome = delete_run_tree(&fx.db, &fx.registry, None, "s").await.unwrap();
    assert_eq!(outcome.deleted, 3);
    for id in ["s", "w1", "w2"] {
        assert!(!fx.log(id).exists(), "{id} log left behind");
    }
    assert!(fx.log("other").exists());
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs").await, 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM conductor_sessions").await, 0);
}

/// A worker restored on its own is live: purging its conductor deletes
/// only what is in the Trash and leaves that worker as a plain session.
#[tokio::test]
async fn purging_a_conductor_keeps_and_detaches_a_worker_restored_on_its_own() {
    let fx = fx().await;
    trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.unwrap();
    restore_run_inner(&fx.db, "w2").await.unwrap();
    // A live worker does not block the purge, even while it runs: it is not deleted.
    fx.exec("UPDATE runs SET status = 'running' WHERE id = 'w2'").await;

    let outcome = purge_run_tree(&fx.db, &fx.registry, None, "s").await.unwrap();
    assert_eq!(outcome.deleted, 2);
    assert_eq!(outcome.deleted_ids, ["w1", "s"]);
    assert!(!fx.log("s").exists() && !fx.log("w1").exists());
    assert!(fx.log("w2").exists(), "the live worker keeps its log");
    let left: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id, conductor_run_id FROM runs ORDER BY id")
            .fetch_all(&fx.db)
            .await
            .unwrap();
    assert_eq!(
        left,
        [("other".to_string(), None), ("w2".to_string(), None)],
        "w2 stays, detached from the purged conductor"
    );

    // A worker running inside the Trash still blocks, as before.
    fx.exec("UPDATE runs SET deleted_at = 'd' WHERE id = 'other'").await;
    fx.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, role, conductor_run_id, deleted_at) \
         VALUES ('w3', 'p1', 'session', 'running', 'codex', 'c', 'worker', 'other', 'd')",
    )
    .await;
    assert!(purge_run_tree(&fx.db, &fx.registry, None, "other").await.is_err());
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id IN ('other', 'w3')").await, 2);
}

#[tokio::test]
async fn clear_all_trashes_under_one_stamp_and_skips_protected_and_running() {
    let fx = fx().await;
    fx.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, protected, role, conductor_run_id) VALUES \
         ('kept', 'p1', 'session', 'done', 'codex', 'c', 1, 'conductor', NULL), \
         ('kept_w', 'p1', 'session', 'done', 'codex', 'c', 0, 'worker', 'kept'), \
         ('live', 'p1', 'session', 'running', 'codex', 'c', 0, 'conductor', NULL)",
    )
    .await;
    let trashed = trash_all_runs_inner(&fx.db, &fx.registry, None, "p1").await.unwrap();
    assert_eq!(trashed, 4, "s, w1, w2, other");
    let left: Vec<String> =
        sqlx::query_scalar("SELECT id FROM runs WHERE deleted_at IS NULL ORDER BY id")
            .fetch_all(&fx.db)
            .await
            .unwrap();
    assert_eq!(left, ["kept", "kept_w", "live"], "protected (and its worker) and running are kept");
    let stamps = fx.count("SELECT COUNT(DISTINCT deleted_at) FROM runs WHERE deleted_at IS NOT NULL").await;
    assert_eq!(stamps, 1, "one Clear all, one stamp: a restore brings the tree back together");
    for id in ["s", "w1", "w2", "other"] {
        assert!(fx.log(id).exists());
    }
    // A protected session can still be trashed on its own, as it could be deleted before.
    assert_eq!(trash_run_tree(&fx.db, &fx.registry, None, "kept", NOW).await.unwrap().len(), 2);
}

/// Another writer (a watcher sync, the usage tally) holds the write lock when the user
/// restores a session: the restore waits for it instead of failing with "database is locked".
#[tokio::test]
async fn a_restore_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    app.exec("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/p1', 'c')").await;
    app.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, role, conductor_run_id, deleted_at) VALUES \
         ('s', 'p1', 'session', 'done', 'codex', 'c', 'conductor', NULL, 't'), \
         ('w1', 'p1', 'session', 'done', 'codex', 'c', 'worker', 's', 't')",
    )
    .await;

    let mut outcome = app.under_concurrent_writer(restore_run_inner(&app.db, "s")).await.unwrap();
    outcome.run_ids.sort();
    assert_eq!(outcome, RestoreOutcome { run_ids: vec!["s".into(), "w1".into()], project_restored: false });
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE deleted_at IS NOT NULL")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    app.close().await;
}

/// Side chats: `side1` (open, Claude) and `side2` (closed, Codex) of `other`,
/// `side_s` of `s`, each with a log.
async fn with_side_chats(fx: &Fx) {
    fx.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, forked_from_run_id, side_of_run_id, archived_at) VALUES \
         ('side1', 'p1', 'session', 'done', 'claude', 'c', 'other', 'other', NULL), \
         ('side2', 'p1', 'session', 'done', 'codex', 'c', 'other', 'other', '2026-11-01T00:00:00+00:00'), \
         ('side_s', 'p1', 'session', 'done', 'codex', 'c', 's', 's', NULL)",
    )
    .await;
    for id in ["side1", "side2", "side_s"] {
        fs::write(fx.log(id), "x").unwrap();
    }
}

#[tokio::test]
async fn trashing_a_session_takes_every_side_chat_along_and_restore_brings_them_back() {
    let fx = fx().await;
    with_side_chats(&fx).await;

    let mut ids = trash_run_tree(&fx.db, &fx.registry, None, "other", NOW).await.unwrap();
    ids.sort();
    assert_eq!(ids, ["other", "side1", "side2"], "open and closed side chats go with their session");
    for id in ["other", "side1", "side2"] {
        assert_eq!(fx.deleted_at("runs", id).await.as_deref(), Some(NOW), "{id}");
        assert!(fx.log(id).exists(), "{id} log must stay until a purge");
    }
    assert_eq!(fx.deleted_at("runs", "side_s").await, None, "a side chat of another session stays");

    let mut outcome = restore_run_inner(&fx.db, "other").await.unwrap();
    outcome.run_ids.sort();
    assert_eq!(outcome.run_ids, ["other", "side1", "side2"]);
    for id in ["other", "side1", "side2"] {
        assert_eq!(fx.deleted_at("runs", id).await, None, "{id}");
    }
    let archived: Option<String> = sqlx::query_scalar("SELECT archived_at FROM runs WHERE id = 'side2'")
        .fetch_one(&fx.db)
        .await
        .unwrap();
    assert!(archived.is_some(), "a closed side chat stays closed");
}

/// A tree cut off by an app quit: the banner never lists a trashed run, so the
/// Trash clears the mark, or storage cleanup would keep the tree "in use" forever.
#[tokio::test]
async fn trashing_a_tree_clears_every_interrupted_mark() {
    let fx = fx().await;
    with_side_chats(&fx).await;
    fx.exec(
        "UPDATE runs SET status = 'cancelled', end_reason = 'app_closed', interrupted_pending = 1 \
         WHERE id IN ('s', 'w1', 'side_s')",
    )
    .await;

    trash_run_tree(&fx.db, &fx.registry, None, "s", NOW).await.unwrap();
    for id in ["s", "w1", "side_s"] {
        let (pending, reason, deleted): (i64, Option<String>, Option<String>) =
            sqlx::query_as("SELECT interrupted_pending, end_reason, deleted_at FROM runs WHERE id = ?")
                .bind(id)
                .fetch_one(&fx.db)
                .await
                .unwrap();
        assert_eq!((pending, reason.as_deref(), deleted.as_deref()), (0, Some("app_closed"), Some(NOW)), "{id}");
    }
}

#[tokio::test]
async fn a_running_side_chat_blocks_trash_delete_and_purge() {
    let fx = fx().await;
    with_side_chats(&fx).await;
    fx.exec("UPDATE runs SET status = 'running' WHERE id = 'side2'").await;

    let err = trash_run_tree(&fx.db, &fx.registry, None, "other", NOW).await.unwrap_err();
    assert!(err.contains("side chat"), "{err}");
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE deleted_at IS NOT NULL").await, 0);
    assert!(delete_run_tree(&fx.db, &fx.registry, None, "other").await.is_err());

    fx.exec("UPDATE runs SET deleted_at = 'd' WHERE id IN ('other', 'side1', 'side2')").await;
    assert!(purge_run_tree(&fx.db, &fx.registry, None, "other").await.is_err());
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id IN ('other', 'side1', 'side2')").await, 3);
}

#[tokio::test]
async fn purging_a_session_deletes_every_side_chat_before_it() {
    let fx = fx().await;
    with_side_chats(&fx).await;
    trash_run_tree(&fx.db, &fx.registry, None, "other", NOW).await.unwrap();
    // A side chat left out of the Trash (by a trash from before side chats went along).
    fx.exec(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, forked_from_run_id, side_of_run_id, archived_at) \
         VALUES ('side3', 'p1', 'session', 'done', 'claude', 'c', 'other', 'other', '2026-11-02T00:00:00+00:00')",
    )
    .await;
    fs::write(fx.log("side3"), "x").unwrap();

    let outcome = purge_run_tree(&fx.db, &fx.registry, None, "other").await.unwrap();
    assert_eq!(outcome.deleted_ids, ["side1", "side2", "side3", "other"]);
    for id in ["side1", "side2", "side3", "other"] {
        assert!(!fx.log(id).exists(), "{id} log left behind");
    }
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE side_of_run_id = 'other'").await, 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id = 'side_s'").await, 1);
    assert!(fx.log("side_s").exists(), "a side chat of another session keeps its log");
}

/// The tombstone cannot be written (e.g. another writer holds the lock past the busy
/// timeout): the delete rolls back, so the run is never gone without its tombstone.
#[tokio::test]
async fn a_refused_tombstone_keeps_the_run_and_returns_the_error() {
    let fx = fx().await;
    fx.exec("UPDATE runs SET session_id = 'sid-other' WHERE id = 'other'").await;
    fx.exec("INSERT INTO conductor_sessions (id, project_id, goal, status, max_workers, created_at) VALUES ('other', 'p1', '', 'done', 3, 'c')").await;
    fx.exec("CREATE TRIGGER refuse_tombstone BEFORE INSERT ON deleted_sessions BEGIN SELECT RAISE(ABORT, 'refused'); END").await;

    let err = delete_run_inner(&fx.db, &fx.registry, "other").await.unwrap_err();
    assert!(err.contains("refused"), "{err}");
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id = 'other'").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM conductor_sessions WHERE id = 'other'").await, 1);
    assert!(fx.log("other").exists(), "nothing after the transaction ran");
}

/// Session `other` linked to a Slack thread.
async fn link_other_to_a_thread(fx: &Fx) {
    fx.exec("INSERT INTO slack_threads (id, created_at, updated_at) VALUES ('t1', 'c', 'c')").await;
    fx.exec(
        "INSERT INTO slack_thread_runs (thread_id, run_id, project_id, source, linked_at) \
         VALUES ('t1', 'other', 'p1', 'manual', 'c')",
    )
    .await;
}

/// The link clean-up fails (e.g. the DB is busy past the timeout): the whole delete rolls
/// back, so the run is never gone while its links and usage rows still point at it.
#[tokio::test]
async fn a_refused_link_clean_up_keeps_the_run_and_writes_no_tombstone() {
    let fx = fx().await;
    fx.exec("UPDATE runs SET session_id = 'sid-other' WHERE id = 'other'").await;
    link_other_to_a_thread(&fx).await;
    fx.exec("CREATE TRIGGER refuse_unlink BEFORE DELETE ON slack_thread_runs BEGIN SELECT RAISE(ABORT, 'refused'); END").await;

    let err = delete_run_inner(&fx.db, &fx.registry, "other").await.unwrap_err();
    assert!(err.contains("refused"), "{err}");
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id = 'other'").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM deleted_sessions").await, 0, "no tombstone");
    assert_eq!(fx.count("SELECT COUNT(*) FROM slack_thread_runs").await, 1);
    assert!(fx.log("other").exists(), "nothing after the transaction ran");
}

/// The clean-up runs on the transaction (a pool call would dead-lock this 1-connection pool).
#[tokio::test]
async fn a_delete_drops_links_and_flags_usage_in_its_transaction() {
    let fx = fx().await;
    link_other_to_a_thread(&fx).await;
    fx.exec("INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES ('n1', 'other', 'p1', 'manual', 'c')").await;
    fx.exec("INSERT INTO run_usage (id, run_id, engine, created_at) VALUES ('u1', 'other', 'claude', 'c')").await;

    delete_run_inner(&fx.db, &fx.registry, "other").await.unwrap();
    assert_eq!(fx.count("SELECT COUNT(*) FROM slack_thread_runs WHERE run_id = 'other'").await, 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs WHERE run_id = 'other'").await, 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs").await, 2, "links of other runs stay");
    assert_eq!(fx.count("SELECT deleted_run FROM run_usage WHERE id = 'u1'").await, 1);
}

/// The note-link clean-up fails: the delete rolls back like a failed Slack clean-up.
#[tokio::test]
async fn a_refused_note_link_clean_up_keeps_the_run_and_writes_no_tombstone() {
    let fx = fx().await;
    fx.exec("UPDATE runs SET session_id = 'sid-other' WHERE id = 'other'").await;
    link_other_to_a_thread(&fx).await;
    fx.exec("INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES ('n1', 'other', 'p1', 'manual', 'c')").await;
    fx.exec("CREATE TRIGGER refuse_note_unlink BEFORE DELETE ON note_runs BEGIN SELECT RAISE(ABORT, 'refused'); END").await;

    let err = delete_run_inner(&fx.db, &fx.registry, "other").await.unwrap_err();
    assert!(err.contains("refused"), "{err}");
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id = 'other'").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM deleted_sessions").await, 0, "no tombstone");
    assert_eq!(fx.count("SELECT COUNT(*) FROM note_runs WHERE run_id = 'other'").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM slack_thread_runs WHERE run_id = 'other'").await, 1);
}

/// The usage flag cannot be set: the delete rolls back, so usage never points at a gone run.
#[tokio::test]
async fn a_refused_usage_flag_keeps_the_run_and_writes_no_tombstone() {
    let fx = fx().await;
    fx.exec("UPDATE runs SET session_id = 'sid-other' WHERE id = 'other'").await;
    link_other_to_a_thread(&fx).await;
    fx.exec("INSERT INTO run_usage (id, run_id, engine, created_at) VALUES ('u1', 'other', 'claude', 'c')").await;
    fx.exec("CREATE TRIGGER refuse_usage_flag BEFORE UPDATE ON run_usage BEGIN SELECT RAISE(ABORT, 'refused'); END").await;

    let err = delete_run_inner(&fx.db, &fx.registry, "other").await.unwrap_err();
    assert!(err.contains("refused"), "{err}");
    assert_eq!(fx.count("SELECT COUNT(*) FROM runs WHERE id = 'other'").await, 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM deleted_sessions").await, 0, "no tombstone");
    assert_eq!(fx.count("SELECT deleted_run FROM run_usage WHERE id = 'u1'").await, 0);
    assert_eq!(fx.count("SELECT COUNT(*) FROM slack_thread_runs WHERE run_id = 'other'").await, 1);
}
