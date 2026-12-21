//! Migration 0060 (UX-174): `runs.mirrored` is added with default 0, and old sessions that the
//! mirror import made (started_at = created_at, not a fork) are backfilled to 1.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0060: every migration up to 0059 applied.
async fn db_before_0060() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0060" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

/// (type, notnull, default) of a `runs` column.
async fn column(db: &super::Db, name: &str) -> Option<(String, i64, Option<String>)> {
    let sql = "SELECT type, \"notnull\", dflt_value FROM pragma_table_info('runs') WHERE name = ?";
    sqlx::query_as(sql).bind(name).fetch_optional(db).await.unwrap()
}

async fn mirrored(db: &super::Db, id: &str) -> i64 {
    sqlx::query_scalar("SELECT mirrored FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn old_mirrored_sessions_are_backfilled_and_others_stay_zero() {
    let db = db_before_0060().await;
    assert_eq!(column(&db, "mirrored").await, None);
    let title = column(&db, "title").await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    let at = "2026-12-01T07:29:59+00:00";
    let later = "2026-12-01T07:30:05+00:00";
    // (id, type, started_at, forked_at)
    let rows: [(&str, &str, Option<&str>, Option<&str>); 5] = [
        ("mirror", "session", Some(at), None),
        ("app", "session", Some(later), None),
        ("never_started", "session", None, None),
        ("fork", "session", Some(at), Some(at)),
        ("issue", "analyze_issue", Some(at), None),
    ];
    for (id, kind, started, forked) in rows {
        sqlx::query("INSERT INTO runs (id, project_id, type, started_at, created_at, forked_at) VALUES (?, 'p1', ?, ?, ?, ?)")
            .bind(id)
            .bind(kind)
            .bind(started)
            .bind(at)
            .bind(forked)
            .execute(&db)
            .await
            .unwrap();
    }

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(column(&db, "mirrored").await, Some(("INTEGER".into(), 1, Some("0".into()))));
    assert_eq!(column(&db, "title").await, title);
    assert_eq!(mirrored(&db, "mirror").await, 1);
    for id in ["app", "never_started", "fork", "issue"] {
        assert_eq!(mirrored(&db, id).await, 0, "{id}");
    }

    let fresh = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&fresh).await.unwrap();
    assert_eq!(column(&fresh, "mirrored").await, Some(("INTEGER".into(), 1, Some("0".into()))));
}
