//! A fork keeps the quote sets of the steers in the log it retains, like those
//! of its prompts (`runs::fork`), and none of a steer past its cut.

use crate::db::Db;
use crate::runs::quotes::{self, QuoteInput};
use crate::runs::RunRegistry;
use serde_json::{json, Value};

struct Fixture {
    db: Db,
    registry: RunRegistry,
    dir: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A finished Claude run `src` whose log is `text` (shaped like `fork.rs`'s own fixture).
async fn fixture(text: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("puppeteer-fork-steer-{}", uuid::Uuid::new_v4()));
    let log = crate::data_root::get().run_log(&dir, "src");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, text).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', ?, 'c')")
        .bind(dir.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, created_at, finished_at)
         VALUES ('src', 'p1', 'session', 'done', 'claude', 's1', '/t/s1.jsonl', 'c', 'f')",
    )
    .execute(&db)
    .await
    .unwrap();
    Fixture { db, registry: crate::runs::new_registry(), dir }
}

fn prompt(text: &str, turn: i64) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "turn": turn })
}

fn steer(text: &str, set: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "steer": true, "steer_id": format!("id-{set}"), "quote_set": set })
}

fn assistant(uuid: &str) -> Value {
    json!({ "type": "assistant", "uuid": uuid, "session_id": "s1", "parent_tool_use_id": null,
            "message": { "content": [{ "type": "text", "text": "ok" }] } })
}

#[tokio::test]
async fn a_fork_copies_the_sets_of_the_steers_it_keeps() {
    let two = prompt("two", 2);
    let records = [
        prompt("one", 1),
        json!({ "type": "system", "subtype": "init", "session_id": "s1" }),
        assistant("a1"),
        steer("before", "set-a"),
        two.clone(),
        assistant("a2"),
        steer("inside", "set-b"),
        prompt("three", 3),
        steer("after", "set-c"),
        assistant("a3"),
    ];
    let text: String = records.iter().map(|r| format!("{r}\n")).collect();
    let f = fixture(&text).await;
    let own = QuoteInput {
        kind: "entry".into(),
        source_run_id: Some("src".into()),
        source_entry_id: Some("a1".into()),
        start_offset: Some(0),
        end_offset: Some(2),
        excerpt: "ok".into(),
        ..Default::default()
    };
    for set in ["set-a", "set-b", "set-c"] {
        quotes::save(&f.db, "src", set, vec![own.clone()]).await.unwrap();
    }

    let at = text.find(&two.to_string()).unwrap() as u64;
    let out = crate::runs::fork::fork(&f.db, &f.registry, "src", Some(at)).await.unwrap();
    let copied = quotes::of_run(&f.db, &out.run.id).await.unwrap();
    let mut shape: Vec<_> = copied.iter().map(|q| (q.quote_set.as_str(), q.source_run_id.as_deref())).collect();
    shape.sort();
    // The steer after the cut is not in the fork; a quote of the source's own
    // message points at the fork's copy of it.
    let fork_id = Some(out.run.id.as_str());
    assert_eq!(shape, [("set-a", fork_id), ("set-b", fork_id)]);
    assert_eq!(quotes::of_run(&f.db, "src").await.unwrap().len(), 3, "the source keeps its own");
}
