//! A copy of a run (fork, rerun, handoff) keeps its `pr_purpose`: a copied
//! guide stays a guide, a copied review stays a review.

use super::*;
use crate::db::Db;

/// A finished Claude `review_pr` run `src` of PR #44 with `purpose`, and a log
/// a fork can copy (shaped like `runs/fork_steer_quotes_tests.rs`).
async fn fixture(purpose: Option<&str>) -> (Db, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("puppeteer-guide-copy-{}", uuid::Uuid::new_v4()));
    let log = crate::data_root::get().run_log(&dir, "src");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let records = [
        serde_json::json!({ "type": "user", "message": { "role": "user", "content": "guide me" }, "turn": 1 }),
        serde_json::json!({ "type": "system", "subtype": "init", "session_id": "s1" }),
        serde_json::json!({ "type": "assistant", "uuid": "a1", "session_id": "s1", "parent_tool_use_id": null,
                            "message": { "content": [{ "type": "text", "text": "ok" }] } }),
    ];
    std::fs::write(&log, records.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', ?, 'c')")
        .bind(dir.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, ref_number, status, engine, session_id, transcript_path, input_path, pr_purpose, created_at, finished_at)
         VALUES ('src', 'p1', 'review_pr', 44, 'done', 'claude', 's1', '/t/s1.jsonl', '/t/pr-44/guide.md', ?, 'c', 'f')",
    )
    .bind(purpose)
    .execute(&db)
    .await
    .unwrap();
    (db, dir)
}

async fn purpose_of(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT pr_purpose FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_fork_of_a_guide_stays_a_guide_and_of_a_review_a_review() {
    for purpose in [Some(GUIDE_PURPOSE), None] {
        let (db, dir) = fixture(purpose).await;
        let out = crate::runs::fork::fork(&db, &crate::runs::new_registry(), "src", None).await.unwrap();
        assert_eq!(purpose_of(&db, &out.run.id).await.as_deref(), purpose);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What a fork does inside its transaction.
#[tokio::test]
async fn copy_purpose_carries_guide_and_review_alike() {
    for purpose in [Some(GUIDE_PURPOSE), None] {
        let (db, dir) = fixture(purpose).await;
        sqlx::query("INSERT INTO runs (id, project_id, type, ref_number, status, pr_purpose, created_at) VALUES ('copy', 'p1', 'review_pr', 44, 'fetched', 'stale', 'c')")
            .execute(&db)
            .await
            .unwrap();
        copy_purpose(&db, "src", "copy").await.unwrap();
        assert_eq!(purpose_of(&db, "copy").await.as_deref(), purpose);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The body of `pub async fn <name>(` in `src`, up to its closing `}` at column 0.
fn body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("no fn {name}"));
    let rest = &src[start..];
    &rest[..rest.find("\n}\n").unwrap_or_else(|| panic!("{name}: no end"))]
}

/// `rerun_run` and `create_handoff_run` are Tauri commands (no test harness for
/// their `State`): each copies the purpose in its INSERT itself, so no copy is
/// ever committed without it.
#[test]
fn rerun_and_handoff_copy_the_purpose() {
    let runs = include_str!("../commands/runs.rs");
    for name in ["rerun_run", "create_handoff_run"] {
        let body = body(runs, name);
        let insert = &body[body.find("INSERT INTO runs").unwrap_or_else(|| panic!("{name}: no insert"))..];
        let insert = &insert[..insert.find(".execute(").unwrap()];
        assert!(insert.contains("pr_purpose)"), "{name}: pr_purpose not in the column list");
        assert!(insert.contains("(SELECT pr_purpose FROM runs WHERE id = ?)"), "{name}: pr_purpose not copied");
        assert!(insert.contains(".bind(&run_id)"), "{name}: source run id not bound");
    }
}
