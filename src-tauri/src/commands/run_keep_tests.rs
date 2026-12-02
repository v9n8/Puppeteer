use super::keep_reason_sql;
use crate::commands::runs::trash_all_runs_inner;
use crate::db::Db;

async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let dir = std::env::temp_dir().join("puppeteer-run-keep");
    for (id, path) in [("p1", dir.join("p1")), ("p2", dir.join("p2"))] {
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
            .bind(id)
            .bind(id)
            .bind(path.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
    }
    db
}

/// Insert runs as `(id, project, engine, status, pinned, protected, archived, conductor)`.
async fn insert(db: &Db, rows: &[(&str, &str, &str, &str, i64, i64, bool, Option<&str>)]) {
    for (id, project, engine, status, pinned, protected, archived, conductor) in rows {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, pinned, protected, archived_at, role, conductor_run_id) \
             VALUES (?, ?, 'session', ?, ?, 'c', ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(status)
        .bind(engine)
        .bind(pinned)
        .bind(protected)
        .bind(archived.then_some("2026-11-01T00:00:00Z"))
        .bind(if conductor.is_some() { "worker" } else { "conductor" })
        .bind(conductor)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn reasons(db: &Db) -> Vec<(String, Option<String>)> {
    sqlx::query_as(&format!("SELECT id, {} FROM runs r ORDER BY id", keep_reason_sql("r")))
        .fetch_all(db)
        .await
        .unwrap()
}

async fn live(db: &Db) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM runs WHERE deleted_at IS NULL ORDER BY id").fetch_all(db).await.unwrap()
}

fn r(id: &str, reason: Option<&str>) -> (String, Option<String>) {
    (id.to_string(), reason.map(str::to_string))
}

#[tokio::test]
async fn reason_follows_precedence() {
    let db = test_db().await;
    insert(
        &db,
        &[
            ("all", "p1", "claude", "running", 1, 1, true, None),
            ("archived", "p1", "claude", "done", 0, 0, true, None),
            ("pin_prot_arch", "p1", "claude", "done", 1, 1, true, None),
            ("plain", "p1", "claude", "done", 0, 0, false, None),
            ("prot_arch", "p1", "claude", "error", 0, 1, true, None),
        ],
    )
    .await;
    assert_eq!(
        reasons(&db).await,
        [
            r("all", Some("running")),
            r("archived", Some("archived")),
            r("pin_prot_arch", Some("pinned")),
            r("plain", None),
            r("prot_arch", Some("protected")),
        ]
    );
}

#[tokio::test]
async fn clear_all_keeps_held_runs_and_their_trees() {
    let db = test_db().await;
    insert(
        &db,
        &[
            ("plain", "p1", "claude", "done", 0, 0, false, None),
            ("pinned", "p1", "claude", "done", 1, 0, false, None),
            ("protected", "p1", "claude", "done", 0, 1, false, None),
            ("archived", "p1", "claude", "done", 0, 0, true, None),
            ("running", "p1", "claude", "running", 0, 0, false, None),
            // Pinned worker under a plain conductor.
            ("c1", "p1", "claude", "done", 0, 0, false, None),
            ("c1w", "p1", "claude", "done", 1, 0, false, Some("c1")),
            // Archived worker under a plain conductor.
            ("c2", "p1", "claude", "done", 0, 0, false, None),
            ("c2w", "p1", "claude", "done", 0, 0, true, Some("c2")),
            // Plain worker of a pinned conductor.
            ("c3", "p1", "claude", "done", 1, 0, false, None),
            ("c3w", "p1", "claude", "done", 0, 0, false, Some("c3")),
            // Plain tree.
            ("c4", "p1", "claude", "done", 0, 0, false, None),
            ("c4w", "p1", "claude", "error", 0, 0, false, Some("c4")),
            // Another project is never touched.
            ("elsewhere", "p2", "claude", "done", 0, 0, false, None),
        ],
    )
    .await;
    let want = [
        r("archived", Some("archived")),
        r("c1", Some("tree")),
        r("c1w", Some("pinned")),
        r("c2", Some("tree")),
        r("c2w", Some("archived")),
        r("c3", Some("pinned")),
        r("c3w", Some("tree")),
        r("c4", None),
        r("c4w", None),
        r("elsewhere", None),
        r("pinned", Some("pinned")),
        r("plain", None),
        r("protected", Some("protected")),
        r("running", Some("running")),
    ];
    assert_eq!(reasons(&db).await, want);

    let registry = crate::runs::new_registry();
    let trashed = trash_all_runs_inner(&db, &registry, None, "p1").await.unwrap();
    assert_eq!(trashed, 3, "plain, c4, c4w");
    assert_eq!(
        live(&db).await,
        [
            "archived", "c1", "c1w", "c2", "c2w", "c3", "c3w", "elsewhere", "pinned", "protected", "running"
        ]
    );
    let archived: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE archived_at IS NOT NULL")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(archived, 2, "archived runs stay in the archive");
}

#[tokio::test]
async fn a_trashed_held_worker_no_longer_keeps_its_conductor() {
    let db = test_db().await;
    insert(
        &db,
        &[("c", "p1", "claude", "done", 0, 0, false, None), ("w", "p1", "claude", "done", 1, 0, false, Some("c"))],
    )
    .await;
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'w'").execute(&db).await.unwrap();
    assert_eq!(reasons(&db).await, [r("c", None), r("w", Some("pinned"))]);
    let registry = crate::runs::new_registry();
    assert_eq!(trash_all_runs_inner(&db, &registry, None, "p1").await.unwrap(), 1);
    assert!(live(&db).await.is_empty());
}

#[tokio::test]
async fn codex_runs_follow_the_same_rule() {
    let db = test_db().await;
    insert(
        &db,
        &[
            ("archived", "p1", "codex", "done", 0, 0, true, None),
            ("c", "p1", "codex", "done", 0, 0, false, None),
            ("cw", "p1", "codex", "done", 1, 0, false, Some("c")),
            ("pinned", "p1", "codex", "done", 1, 0, false, None),
            ("plain", "p1", "codex", "done", 0, 0, false, None),
        ],
    )
    .await;
    let registry = crate::runs::new_registry();
    assert_eq!(trash_all_runs_inner(&db, &registry, None, "p1").await.unwrap(), 1);
    assert_eq!(live(&db).await, ["archived", "c", "cw", "pinned"]);
}

/// Any running or held member keeps every other member of its tree: its conductor,
/// its sibling workers and its own workers. A trashed member holds nothing.
#[tokio::test]
async fn one_holding_member_keeps_the_whole_tree() {
    let db = test_db().await;
    insert(
        &db,
        &[
            // Pinned worker beside a plain sibling.
            ("a", "p1", "claude", "done", 0, 0, false, None),
            ("a1", "p1", "claude", "done", 1, 0, false, Some("a")),
            ("a2", "p1", "claude", "done", 0, 0, false, Some("a")),
            // Running worker beside a plain sibling.
            ("b", "p1", "claude", "done", 0, 0, false, None),
            ("b1", "p1", "claude", "running", 0, 0, false, Some("b")),
            ("b2", "p1", "codex", "error", 0, 0, false, Some("b")),
            // Lone running worker under a plain conductor.
            ("c", "p1", "claude", "done", 0, 0, false, None),
            ("c1", "p1", "claude", "running", 0, 0, false, Some("c")),
            // Running conductor.
            ("d", "p1", "claude", "running", 0, 0, false, None),
            ("d1", "p1", "claude", "done", 0, 0, false, Some("d")),
            ("d2", "p1", "claude", "done", 0, 0, false, Some("d")),
            // Pinned sibling already in the Trash.
            ("e", "p1", "claude", "done", 0, 0, false, None),
            ("e1", "p1", "claude", "done", 1, 0, false, Some("e")),
            ("e2", "p1", "claude", "done", 0, 0, false, Some("e")),
        ],
    )
    .await;
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'e1'").execute(&db).await.unwrap();
    assert_eq!(
        reasons(&db).await,
        [
            r("a", Some("tree")),
            r("a1", Some("pinned")),
            r("a2", Some("tree")),
            r("b", Some("tree")),
            r("b1", Some("running")),
            r("b2", Some("tree")),
            r("c", Some("tree")),
            r("c1", Some("running")),
            r("d", Some("running")),
            r("d1", Some("tree")),
            r("d2", Some("tree")),
            r("e", None),
            r("e1", Some("pinned")),
            r("e2", None),
        ]
    );

    let registry = crate::runs::new_registry();
    assert_eq!(trash_all_runs_inner(&db, &registry, None, "p1").await.unwrap(), 2, "e and e2");
    assert_eq!(live(&db).await, ["a", "a1", "a2", "b", "b1", "b2", "c", "c1", "d", "d1", "d2"]);
}
