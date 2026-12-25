use super::*;

async fn db_with(rows: &[&str]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in rows {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

const SHOP: &[&str] = &[
    "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
    "INSERT INTO repos (id, project_id, name, path, created_at) VALUES ('rp1', 'p1', 'api', '/w/shop/api', 'c')",
    "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES \
         ('r1', 'p1', 'session', 'done', 'claude', '2026-01-01'), \
         ('r2', 'p1', 'session', 'done', 'claude', '2026-01-02'), \
         ('r3', 'p1', 'session', 'done', 'claude', '2026-01-03')",
];

async fn deleted_at(db: &Db, table: &str, id: &str) -> Option<String> {
    sqlx::query_scalar(&format!("SELECT deleted_at FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn trashing_a_project_stamps_only_the_project_and_keeps_its_rows() {
    let db = db_with(SHOP).await;
    let registry = crate::runs::new_registry();
    let run_ids = trash_project_inner(&db, &registry, "p1").await.unwrap();
    assert_eq!(run_ids.len(), 3, "every run is handed back for the conductor state");
    assert!(deleted_at(&db, "projects", "p1").await.is_some());
    for r in ["r1", "r2", "r3"] {
        assert_eq!(deleted_at(&db, "runs", r).await, None, "{r} must not be stamped");
    }
    let repos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM repos WHERE project_id = 'p1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(repos, 1, "links stay until a purge");
    assert!(list_projects_inner(&db).await.unwrap().is_empty());
    // Idempotent: a second trash keeps the first stamp.
    let first = deleted_at(&db, "projects", "p1").await;
    trash_project_inner(&db, &registry, "p1").await.unwrap();
    assert_eq!(deleted_at(&db, "projects", "p1").await, first);
    assert!(trash_project_inner(&db, &registry, "nope").await.is_err());
}

#[tokio::test]
async fn a_project_with_a_running_session_is_not_trashed() {
    let db = db_with(SHOP).await;
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r2'").execute(&db).await.unwrap();
    let err = trash_project_inner(&db, &crate::runs::new_registry(), "p1").await.unwrap_err();
    assert!(err.contains("still running"), "{err}");
    assert_eq!(deleted_at(&db, "projects", "p1").await, None);
}

#[tokio::test]
async fn adding_the_path_again_restores_the_same_project_with_its_sessions() {
    let db = db_with(SHOP).await;
    trash_project_inner(&db, &crate::runs::new_registry(), "p1").await.unwrap();
    // A session trashed on its own stays in the Trash after the project comes back.
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r3'").execute(&db).await.unwrap();

    assert_eq!(restore_trashed_path(&db, "/w/other").await.unwrap(), None);
    assert_eq!(restore_trashed_path(&db, "/w/shop").await.unwrap().as_deref(), Some("p1"));
    let project = project_by_id(&db, "p1").await.unwrap();
    assert_eq!((project.id.as_str(), project.path.as_str(), project.run_count), ("p1", "/w/shop", 2));
    let listed: Vec<String> = list_projects_inner(&db).await.unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(listed, ["p1"]);
    // A live path is not "restored" (add_project then fails on UNIQUE as before).
    assert_eq!(restore_trashed_path(&db, "/w/shop").await.unwrap(), None);
}

#[tokio::test]
async fn restore_project_brings_back_sessions_not_trashed_on_their_own() {
    let db = db_with(SHOP).await;
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").execute(&db).await.unwrap();
    trash_project_inner(&db, &crate::runs::new_registry(), "p1").await.unwrap();
    restore_project_inner(&db, "p1").await.unwrap();
    assert_eq!(deleted_at(&db, "projects", "p1").await, None);
    assert!(deleted_at(&db, "runs", "r1").await.is_some());
    assert_eq!(project_by_id(&db, "p1").await.unwrap().run_count, 2);
    assert!(restore_project_inner(&db, "nope").await.is_err());
}

/// A purged project cleans up each of its runs like a purged session: log,
/// task folder, transcript, input file (unless another run still uses it),
/// conductor row, tombstone and usage flag. A worker of another project
/// spawned by one of its sessions is detached and stays.
#[tokio::test]
async fn purging_a_project_cleans_up_every_run_like_a_purged_session() {
    let dir = std::env::temp_dir().join(format!("puppeteer-purge-project-{}", Uuid::new_v4()));
    let runs_dir = dir.join(".puppeteer").join("runs");
    std::fs::create_dir_all(runs_dir.join("c")).unwrap();
    let input = dir.join("tasks").join("t1").join("input.md");
    let shared = dir.join("tasks").join("t2").join("input.md");
    std::fs::create_dir_all(input.parent().unwrap()).unwrap();
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    let transcript = dir.join("transcript.jsonl");
    for f in [&input, &shared, &transcript] {
        std::fs::write(f, "x").unwrap();
    }
    let sid = Uuid::new_v4().to_string();
    let path = dir.to_string_lossy().into_owned();
    let db = db_with(&[
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'other', '/w/other', 'c')",
    ])
    .await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('p1', 'shop', ?, 'c', 'd')")
        .bind(&path)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, role, conductor_run_id, session_id, transcript_path, input_path) VALUES \
             ('c', 'p1', 'session', 'done', 'claude', 'c', 'conductor', NULL, ?1, ?2, ?3), \
             ('w', 'p1', 'session', 'done', 'claude', 'c', 'worker', 'c', NULL, NULL, NULL), \
             ('r', 'p1', 'analyze_issue', 'done', 'claude', 'c', NULL, NULL, NULL, NULL, ?4), \
             ('x', 'p2', 'analyze_issue', 'done', 'claude', 'c', NULL, NULL, NULL, NULL, ?4), \
             ('lw', 'p2', 'session', 'done', 'claude', 'c', 'worker', 'c', NULL, NULL, NULL)",
    )
    .bind(&sid)
    .bind(transcript.to_string_lossy().into_owned())
    .bind(input.to_string_lossy().into_owned())
    .bind(shared.to_string_lossy().into_owned())
    .execute(&db)
    .await
    .unwrap();
    for sql in [
        "INSERT INTO conductor_sessions (id, project_id, goal, status, max_workers, created_at) VALUES ('c', 'p1', '', 'done', 3, 'c')",
        "INSERT INTO run_usage (id, run_id, project_id, engine, created_at) VALUES ('u1', 'c', 'p1', 'claude', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    for id in ["c", "w", "r"] {
        std::fs::write(runs_dir.join(format!("{id}.log")), "x").unwrap();
    }
    let registry = crate::runs::new_registry();
    let cst = crate::conductor::ConductorState::new();
    let token = cst.register_session("c", "p1", 3);

    // Not in the Trash: refused.
    assert!(purge_project_inner(&db, &registry, None, "p2").await.is_err());

    let outcome = purge_project_inner(&db, &registry, Some(&cst), "p1").await.unwrap();
    let mut ids = outcome.deleted_ids.clone();
    ids.sort();
    assert_eq!(ids, ["c", "r", "w"]);
    assert!(outcome.leftover_files.is_empty(), "{:?}", outcome.leftover_files);
    for id in ["c", "w", "r"] {
        assert!(!runs_dir.join(format!("{id}.log")).exists(), "{id} log left behind");
    }
    assert!(!runs_dir.join("c").exists(), "task folder left behind");
    assert!(!transcript.exists(), "transcript left behind");
    assert!(!input.exists(), "input file used by no other run left behind");
    assert!(shared.exists(), "input file still used by run x of another project");
    let count = |sql: &'static str| {
        let db = db.clone();
        async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&db).await.unwrap() }
    };
    assert_eq!(count("SELECT COUNT(*) FROM projects WHERE id = 'p1'").await, 0);
    assert_eq!(count("SELECT COUNT(*) FROM conductor_sessions").await, 0);
    assert_eq!(count("SELECT COUNT(*) FROM deleted_sessions WHERE project_id = 'p1'").await, 1);
    assert_eq!(count("SELECT deleted_run FROM run_usage WHERE id = 'u1'").await, 1);
    assert!(cst.resolve_token(&token).is_none(), "conductor token must be revoked");
    let detached: Option<String> = sqlx::query_scalar("SELECT conductor_run_id FROM runs WHERE id = 'lw'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(detached, None, "a live worker of another project is detached, not deleted");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_project_with_a_running_session_is_not_purged() {
    let db = db_with(SHOP).await;
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").execute(&db).await.unwrap();
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r2'").execute(&db).await.unwrap();
    let err = purge_project_inner(&db, &crate::runs::new_registry(), None, "p1").await.unwrap_err();
    assert!(err.contains("still running"), "{err}");
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&db).await.unwrap();
    assert_eq!(runs, 3, "nothing is deleted");
}
