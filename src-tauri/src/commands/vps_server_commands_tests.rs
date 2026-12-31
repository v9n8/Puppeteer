//! `list_server_commands`: one server's `vps_run` log, newest first, paged by a `(created_at, id)` cursor.

use super::*;
use crate::db::test_support::memory_db;

/// `created_at` of row `n`: one second apart, so string order = time order.
fn at(n: u32) -> String {
    format!("2026-12-01T{:02}:{:02}:{:02}.000Z", n / 3600, (n / 60) % 60, n % 60)
}

async fn add(db: &Db, id: &str, server: &str, project: Option<&str>, created_at: &str) {
    sqlx::query(
        "INSERT INTO server_commands (id, server_id, project_id, run_id, command, exit_code, ok, duration_ms, \
         output_tail, created_at) VALUES (?, ?, ?, 'r1', 'uptime', 0, 1, 12, 'up', ?)",
    )
    .bind(id)
    .bind(server)
    .bind(project)
    .bind(created_at)
    .execute(db)
    .await
    .unwrap();
}

/// `count` rows for `v1`, ids `c000`.. in time order.
async fn seed(db: &Db, count: u32) {
    for n in 0..count {
        add(db, &format!("c{n:03}"), "v1", Some("p1"), &at(n)).await;
    }
}

fn ids(rows: &[ServerCommand]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

#[tokio::test]
async fn lists_newest_first_with_project_names() {
    let db = memory_db().await;
    add(&db, "live", "v1", Some("p1"), &at(1)).await;
    add(&db, "trashed", "v1", Some("p2"), &at(2)).await;
    add(&db, "none", "v1", None, &at(3)).await;
    add(&db, "gone", "v1", Some("no-such-project"), &at(4)).await;
    add(&db, "other-server", "v2", Some("p1"), &at(5)).await;
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'").execute(&db).await.unwrap();

    let rows = server_commands(&db, "v1", None, None, None).await.unwrap();
    assert_eq!(ids(&rows), ["gone", "none", "trashed", "live"], "newest first, only v1");
    let names: Vec<Option<&str>> = rows.iter().map(|r| r.project_name.as_deref()).collect();
    assert_eq!(names, [None, None, None, Some("proj")], "only a live Project has a name");
    assert_eq!(rows[2].project_id.as_deref(), Some("p2"), "the id stays for a trashed Project");
    assert!(server_commands(&db, "missing", None, None, None).await.unwrap().is_empty());
}

#[tokio::test]
async fn limit_defaults_to_50_and_caps_at_200() {
    let db = memory_db().await;
    seed(&db, 230).await;
    let len = |limit: Option<i64>| {
        let db = db.clone();
        async move { server_commands(&db, "v1", limit, None, None).await.unwrap().len() }
    };
    assert_eq!(len(None).await, 50);
    assert_eq!(len(Some(500)).await, 200);
    assert_eq!(len(Some(i64::MAX)).await, 200);
    assert_eq!(len(Some(201)).await, 200);
    assert_eq!(len(Some(7)).await, 7);
    assert_eq!(len(Some(0)).await, 1, "a zero or negative limit never means unlimited");
    assert_eq!(len(Some(-3)).await, 1);
}

#[tokio::test]
async fn before_returns_only_older_rows() {
    let db = memory_db().await;
    seed(&db, 120).await;
    let first = server_commands(&db, "v1", None, None, None).await.unwrap();
    assert_eq!(first[0].id, "c119");
    let cursor = first.last().unwrap().created_at.clone();
    let next = server_commands(&db, "v1", None, Some(&cursor), None).await.unwrap();
    assert_eq!(next[0].id, "c069", "the next page starts right after the last row shown");
    assert!(next.iter().all(|r| r.created_at < cursor), "no overlap");
    let last = server_commands(&db, "v1", None, Some(&at(20)), None).await.unwrap();
    assert_eq!(last.len(), 20);
    assert!(server_commands(&db, "v1", None, Some(&at(0)), None).await.unwrap().is_empty());
    // A blank cursor is no cursor (the backend does not trust the UI's value).
    assert_eq!(ids(&server_commands(&db, "v1", Some(3), Some(""), None).await.unwrap()), ["c119", "c118", "c117"]);

    // Same millisecond: the id breaks the tie, so the order is stable.
    add(&db, "tie-a", "v1", None, &at(500)).await;
    add(&db, "tie-b", "v1", None, &at(500)).await;
    assert_eq!(ids(&server_commands(&db, "v1", Some(2), None, None).await.unwrap()), ["tie-b", "tie-a"]);
}

#[tokio::test]
async fn cursor_id_pages_through_rows_of_one_millisecond() {
    let db = memory_db().await;
    add(&db, "old", "v1", None, &at(1)).await;
    for id in ["tie-a", "tie-b", "tie-c"] {
        add(&db, id, "v1", None, &at(2)).await;
    }
    let first = server_commands(&db, "v1", Some(2), None, None).await.unwrap();
    assert_eq!(ids(&first), ["tie-c", "tie-b"]);
    let last = first.last().unwrap();
    let next = server_commands(&db, "v1", Some(2), Some(&last.created_at), Some(&last.id)).await.unwrap();
    assert_eq!(ids(&next), ["tie-a", "old"], "the rest of the tie first, none skipped or repeated");
    let end = server_commands(&db, "v1", Some(2), Some(&at(1)), Some("old")).await.unwrap();
    assert!(end.is_empty());

    // Without an id the whole tie counts as shown; a blank id is no id.
    let legacy = server_commands(&db, "v1", Some(2), Some(&at(2)), None).await.unwrap();
    assert_eq!(ids(&legacy), ["old"]);
    let blank = server_commands(&db, "v1", Some(2), Some(&at(2)), Some(" ")).await.unwrap();
    assert_eq!(ids(&blank), ["old"]);
    // An id without a time is no cursor.
    assert_eq!(ids(&server_commands(&db, "v1", Some(1), None, Some("tie-b")).await.unwrap()), ["tie-c"]);
}

#[tokio::test]
async fn oversized_cursor_is_refused() {
    let db = memory_db().await;
    let long = "x".repeat(MAX_CURSOR_LEN + 1);
    assert!(server_commands(&db, "v1", None, Some(&long), None).await.is_err());
    assert!(server_commands(&db, "v1", None, Some(&at(1)), Some(&long)).await.is_err());
    let max = "x".repeat(MAX_CURSOR_LEN);
    assert!(server_commands(&db, "v1", None, Some(&at(1)), Some(&max)).await.is_ok());
}

async fn query_plan(db: &Db, sql: &str, binds: &[&str]) -> Vec<String> {
    let explain = format!("EXPLAIN QUERY PLAN {sql}");
    let mut query = sqlx::query(&explain);
    for bind in binds {
        query = query.bind(*bind);
    }
    query
        .fetch_all(db)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect()
}

#[tokio::test]
async fn paged_query_uses_the_server_time_index() {
    let db = memory_db().await;
    let first = query_plan(&db, FIRST_PAGE_SQL, &["v1", "50"]).await;
    assert!(
        first.iter().any(|d| d.contains("idx_server_commands_server_created (server_id=?)")),
        "plan: {first:?}"
    );
    // The cursor narrows the index range itself, so a later page reads no rows already shown.
    let next = query_plan(&db, NEXT_PAGE_SQL, &["v1", &at(2), "id", "50"]).await;
    assert!(
        next.iter().any(|d| d.contains("idx_server_commands_server_created (server_id=? AND created_at<?)")),
        "plan: {next:?}"
    );
}

#[tokio::test]
async fn ok_and_exit_code_round_trip() {
    let db = memory_db().await;
    sqlx::query(
        "INSERT INTO server_commands (id, server_id, command, exit_code, ok, duration_ms, output_tail, created_at) \
         VALUES ('t', 'v1', 'sleep 99', NULL, 0, 30000, NULL, ?), ('f', 'v1', 'false', -1073741510, 0, 3, 'x', ?)",
    )
    .bind(at(1))
    .bind(at(0))
    .execute(&db)
    .await
    .unwrap();
    let rows = server_commands(&db, "v1", None, None, None).await.unwrap();
    assert_eq!(
        rows[0],
        ServerCommand {
            id: "t".into(),
            server_id: "v1".into(),
            project_id: None,
            project_name: None,
            run_id: None,
            source: "vps_run".into(),
            command: "sleep 99".into(),
            exit_code: None,
            ok: false,
            duration_ms: 30000,
            output_tail: None,
            created_at: at(1),
        }
    );
    assert_eq!(rows[1].exit_code, Some(-1073741510));
    let json = serde_json::to_value(&rows[1]).unwrap();
    let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "command", "created_at", "duration_ms", "exit_code", "id", "ok", "output_tail", "project_id",
            "project_name", "run_id", "server_id", "source"
        ]
    );
    assert_eq!(json["ok"], serde_json::Value::Bool(false));
}

#[test]
fn registered_and_desktop_only() {
    assert!(include_str!("../handlers.rs").contains("crate::commands::vps_server_commands::list_server_commands,"));
    assert!(!crate::remote::command::ALLOW_LIST.contains(&"list_server_commands"));
}
