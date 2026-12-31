use super::*;
use serde_json::json;
use sqlx::SqlitePool;

async fn db() -> SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/w/p', 'c')")
        .execute(&db)
        .await
        .unwrap();
    for (id, session) in [("ra", "sa"), ("rb", "sb")] {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, title, title_auto, created_at, mirrored) \
             VALUES (?, 'p1', 'session', 'done', 'claude', ?, ?, 1, 'c', 1)",
        )
        .bind(id)
        .bind(session)
        .bind(format!("title {id}"))
        .execute(&db)
        .await
        .unwrap();
    }
    db
}

async fn run(db: &SqlitePool, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn merge(db: &SqlitePool) -> MergeReport {
    let mut tx = db.begin().await.unwrap();
    let report = merge_into(&mut tx, "ra", "rb").await.unwrap().expect("card B merged");
    tx.commit().await.unwrap();
    report
}

async fn one<T>(db: &SqlitePool, sql: &str) -> T
where
    T: Send + Unpin + for<'r> sqlx::Decode<'r, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite>,
{
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_flag_and_a_user_title_move_when_the_kept_card_has_none() {
    let db = db().await;
    run(&db, "UPDATE runs SET flag_id = 'f1' WHERE id = 'rb'").await;
    run(&db, "UPDATE runs SET flag_set_at = '2026-12-01T00:00:00Z', title = 'Named by me', title_auto = 0, pinned = 1 WHERE id = 'rb'")
        .await;
    merge(&db).await;

    let row: (String, i64, Option<String>, Option<String>, i64) =
        sqlx::query_as("SELECT title, title_auto, flag_id, flag_set_at, pinned FROM runs WHERE id = 'ra'")
            .fetch_one(&db)
            .await
            .unwrap();
    // The flag keeps the time the user set it, not the merge's.
    assert_eq!(row, ("Named by me".into(), 0, Some("f1".into()), Some("2026-12-01T00:00:00Z".into()), 1));
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM runs WHERE id = 'rb'").await, 0);
    // B's session lives on in the kept run: no tombstone.
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM deleted_sessions").await, 0);
}

#[tokio::test]
async fn the_kept_card_keeps_its_own_user_title_flag_and_pr() {
    let db = db().await;
    run(&db, "UPDATE runs SET title = 'Mine', title_auto = 0, flag_id = 'fa', pr_url = 'u/a', pr_number = 1 WHERE id = 'ra'").await;
    run(&db, "UPDATE runs SET title = 'Theirs', title_auto = 0, flag_id = 'fb', pr_url = 'u/b', pr_number = 2 WHERE id = 'rb'")
        .await;
    merge(&db).await;
    let row: (String, Option<String>, Option<String>, Option<i64>) =
        sqlx::query_as("SELECT title, flag_id, pr_url, pr_number FROM runs WHERE id = 'ra'").fetch_one(&db).await.unwrap();
    assert_eq!(row, ("Mine".into(), Some("fa".into()), Some("u/a".into()), Some(1)));
}

#[tokio::test]
async fn an_app_title_on_card_b_does_not_replace_the_kept_one_and_a_pr_moves_whole() {
    let db = db().await;
    run(&db, "UPDATE runs SET pr_repo = 'o/r', pr_number = 7, pr_url = 'u/7', git_branch = 'feat' WHERE id = 'rb'").await;
    merge(&db).await;
    let row: (String, i64, Option<String>, Option<i64>, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT title, title_auto, pr_repo, pr_number, pr_url, git_branch FROM runs WHERE id = 'ra'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(row, ("title ra".into(), 1, Some("o/r".into()), Some(7), Some("u/7".into()), Some("feat".into())));
}

#[tokio::test]
async fn bookmarks_quotes_and_links_move_and_references_point_at_the_kept_card() {
    let db = db().await;
    run(
        &db,
        "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES \
         ('ba', 'ra', 10, 'question', 'a', 'c'), ('b1', 'rb', 10, 'question', 'clash', 'c'), \
         ('b2', 'rb', 50, 'question', 'b only', 'c')",
    )
    .await;
    run(
        &db,
        "INSERT INTO run_quotes (id, run_id, quote_set, position, kind, excerpt, created_at, prompt_offset) VALUES \
         ('q1', 'rb', 's1', 0, 'prompt', 'x', 'c', 50), ('q2', 'rb', 's1', 1, 'entry', 'y', 'c', NULL), \
         ('q3', 'ra', 's9', 0, 'entry', 'z', 'c', NULL)",
    )
    .await;
    run(&db, "UPDATE run_quotes SET source_run_id = 'rb' WHERE id = 'q3'").await;
    run(&db, "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at, run_id) VALUES ('n1', 't', '', 'p1', 0, 'c', 'c', 'rb')").await;
    run(
        &db,
        "INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES \
         ('n1', 'rb', 'p1', 'manual', 'c'), ('n1', 'ra', 'p1', 'manual', 'c')",
    )
    .await;
    run(&db, "INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at) VALUES ('rb', 'server:x', 0, 'c')").await;
    run(
        &db,
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, forked_from_run_id) VALUES \
         ('fork', 'p1', 'session', 'done', 'claude', 'c', 'rb')",
    )
    .await;
    // Both cards have open side chats: all of them stay open on the kept card.
    run(
        &db,
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id) VALUES \
         ('side_a', 'p1', 'session', 'done', 'claude', 'c', 'ra'), ('side_b', 'p1', 'session', 'done', 'claude', 'c', 'rb'), \
         ('side_b2', 'p1', 'session', 'done', 'claude', 'c', 'rb')",
    )
    .await;
    run(&db, "INSERT INTO remote_audit (id, ts, run_id, action, result) VALUES ('au', 'c', 'rb', 'start_run', 'accepted')").await;
    // An agent in B proposed a schedule: its card links to the kept card.
    run(
        &db,
        "INSERT INTO schedules (id, project_id, name, prompt, timing, proposed, proposed_by_run_id, created_at, updated_at) \
         VALUES ('s1', 'p1', 'n', 'p', '{}', 1, 'rb', 'c', 'c')",
    )
    .await;

    let report = merge(&db).await;

    // Equal offsets in two different logs are not a clash: every bookmark moves, B's
    // waiting above A's offsets (11 = A's highest + 1) for `reanchor`.
    assert_eq!(report.bookmarks, vec![("b1".to_string(), 10), ("b2".to_string(), 50)]);
    assert_eq!(report.quotes_moved, 2);
    assert_eq!(report.prompt_quotes, vec!["q1".to_string()]);
    let bookmarks: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT id, run_id, log_offset FROM run_bookmarks ORDER BY id").fetch_all(&db).await.unwrap();
    let at = |id: &str, offset: i64| (id.to_string(), "ra".to_string(), offset);
    assert_eq!(bookmarks, vec![at("b1", 21), at("b2", 61), at("ba", 10)]);
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM run_quotes WHERE run_id = 'ra'").await, 3);
    assert_eq!(one::<String>(&db, "SELECT source_run_id FROM run_quotes WHERE id = 'q3'").await, "ra");
    assert_eq!(one::<String>(&db, "SELECT run_id FROM notes WHERE id = 'n1'").await, "ra");
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM note_runs WHERE note_id = 'n1'").await, 1);
    assert_eq!(one::<String>(&db, "SELECT run_id FROM run_mcp_overrides").await, "ra");
    assert_eq!(one::<String>(&db, "SELECT forked_from_run_id FROM runs WHERE id = 'fork'").await, "ra");
    assert_eq!(one::<String>(&db, "SELECT side_of_run_id FROM runs WHERE id = 'side_b'").await, "ra");
    assert_eq!(one::<String>(&db, "SELECT side_of_run_id FROM runs WHERE id = 'side_b2'").await, "ra");
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM runs WHERE side_of_run_id = 'ra' AND archived_at IS NULL").await, 3);
    assert_eq!(one::<String>(&db, "SELECT run_id FROM remote_audit").await, "ra");
    assert_eq!(one::<String>(&db, "SELECT proposed_by_run_id FROM schedules WHERE id = 's1'").await, "ra");
}

#[tokio::test]
async fn card_b_usage_rows_go_so_the_chain_counts_once() {
    let db = db().await;
    run(
        &db,
        "INSERT INTO run_usage (id, run_id, project_id, engine, input_tokens, output_tokens, total_tokens, created_at) VALUES \
         ('ua', 'ra', 'p1', 'claude', 100, 10, 110, 'c'), ('ub', 'rb', 'p1', 'claude', 40, 4, 44, 'c')",
    )
    .await;
    merge(&db).await;
    assert_eq!(one::<i64>(&db, "SELECT SUM(total_tokens) FROM run_usage").await, 110);
}

#[tokio::test]
async fn a_failed_merge_keeps_both_cards() {
    let db = db().await;
    run(&db, "DROP TABLE remote_audit").await;
    let mut tx = db.begin().await.unwrap();
    assert!(merge_into(&mut tx, "ra", "rb").await.is_err());
    drop(tx);
    assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM runs WHERE id IN ('ra', 'rb')").await, 2);
}

#[test]
fn a_record_is_found_again_in_the_merged_log() {
    let old = "copy\nB prompt\nB answer\n";
    let new = "A prompt\nA answer\ncopy\nB prompt\nB answer\nC prompt\n";
    // B's log sits in the middle of the merged one (a chain of three): matched by line.
    assert_eq!(reanchored(old, new, 5), (new.find("B prompt").unwrap() as u64, true));
    // The same line twice: the one nearest the shifted place.
    let new = "B prompt\nA answer\ncopy\nB prompt\nB answer\n";
    assert_eq!(reanchored(old, new, 5), (new.rfind("B prompt").unwrap() as u64, true));
    // Not a line start, or a line the new log lacks: the shifted place, not found.
    let long = format!("{}\n", "x".repeat(39));
    assert_eq!(reanchored(old, &long, 6), (6 + 40 - 23, false));
    assert_eq!(reanchored(old, "something else entirely\n", 5), (5 + 24 - 23, false));
    assert_eq!(offset_shift(10, 4), -6);
}

/// Card B was resumed (or trashed) after the walk looked at it: nothing is merged.
#[tokio::test]
async fn a_card_that_started_running_is_not_merged() {
    for change in ["status = 'running'", "deleted_at = 'c'"] {
        let db = db().await;
        run(&db, "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES ('b1', 'rb', 0, 'question', 'x', 'c')").await;
        run(&db, &format!("UPDATE runs SET {change} WHERE id = 'rb'")).await;
        let mut tx = db.begin().await.unwrap();
        assert!(merge_into(&mut tx, "ra", "rb").await.unwrap().is_none(), "{change}");
        tx.rollback().await.unwrap();
        assert_eq!(one::<i64>(&db, "SELECT COUNT(*) FROM runs WHERE id IN ('ra', 'rb')").await, 2);
        assert_eq!(one::<String>(&db, "SELECT run_id FROM run_bookmarks WHERE id = 'b1'").await, "rb");
    }
}

/// Both first prompts bookmarked (both at offset 0): both bookmarks survive, B's on B's
/// prompt in the merged log. A turn bookmarked on both cards keeps one bookmark.
#[tokio::test]
async fn bookmarks_at_the_same_offset_of_two_logs_both_survive() {
    let db = db().await;
    let old = "B first\nB second\n";
    let new = "A first\nA second\nB first\nB second\n";
    run(
        &db,
        "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES \
         ('ba', 'ra', 0, 'question', 'A first', 'c'), ('ba2', 'ra', 25, 'question', 'B second', 'c'), \
         ('bb', 'rb', 0, 'question', 'B first', 'c'), ('bb2', 'rb', 8, 'question', 'B second', 'c')",
    )
    .await;
    let report = merge(&db).await;
    assert_eq!(session_merge_reanchor(&db, &report, Some(old), new).await, (1, 1));
    let bookmarks: Vec<(String, i64)> =
        sqlx::query_as("SELECT id, log_offset FROM run_bookmarks WHERE run_id = 'ra' ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(bookmarks, vec![("ba".into(), 0), ("ba2".into(), 25), ("bb".into(), 17)]);
}

/// No log of card B to read: its bookmarks get their own offsets back.
#[tokio::test]
async fn without_card_b_log_bookmarks_keep_their_offsets() {
    let db = db().await;
    run(&db, "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES ('bb', 'rb', 40, 'question', 'x', 'c')").await;
    let report = merge(&db).await;
    assert_eq!(session_merge_reanchor(&db, &report, None, "").await, (1, 0));
    assert_eq!(one::<i64>(&db, "SELECT log_offset FROM run_bookmarks WHERE id = 'bb'").await, 40);
}

/// A clash on a place no record match gave (here: B's log unreadable) is not the same
/// turn bookmarked twice: B's bookmark stays, past the kept run's offsets.
#[tokio::test]
async fn a_clash_without_a_record_match_keeps_both_bookmarks() {
    let db = db().await;
    run(
        &db,
        "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES \
         ('ba', 'ra', 40, 'question', 'A turn', 'c'), ('bb', 'rb', 40, 'question', 'B turn', 'c')",
    )
    .await;
    let report = merge(&db).await;
    assert_eq!(session_merge_reanchor(&db, &report, None, "").await, (0, 0));
    let bookmarks: Vec<(String, i64)> =
        sqlx::query_as("SELECT id, log_offset FROM run_bookmarks WHERE run_id = 'ra' ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(bookmarks, vec![("ba".into(), 40), ("bb".into(), 81)]);
}

async fn session_merge_reanchor(db: &SqlitePool, report: &MergeReport, old: Option<&str>, new: &str) -> (u64, u64) {
    reanchor(db, report, old, new).await
}

#[test]
fn card_b_log_is_folded_after_the_kept_one_without_its_copies() {
    let kept = "A1\nA2\n";
    assert_eq!(folded(kept, "A2\nB1\nB2\n"), "A1\nA2\nB1\nB2\n");
    // A line A also has, after B's own start, stays: only the leading copies go.
    assert_eq!(folded(kept, "B1\nA1\n"), "A1\nA2\nB1\nA1\n");
    assert_eq!(folded("", "B1\n"), "B1\n");
    assert_eq!(folded("A1", "B1"), "A1\nB1");
}

fn prompt(text: &str, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({"type": "user", "message": {"role": "user", "content": text}, "at": 2});
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    format!("{v}\n")
}

fn answer(text: &str) -> String {
    format!("{}\n", serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}))
}

/// A's copy of a prompt sent from the app holds its quote set and the app's time, B's
/// copy the transcript's: B's copies still go, matched by their prompts.
#[test]
fn copies_of_app_sent_prompts_are_found_by_their_text() {
    let mark = "{\"type\":\"_puppeteer_turn_end\",\"at\":9,\"duration_ms\":4200}\n";
    let kept = [prompt("one", json!({})), answer("r1"), prompt("two", json!({"quote_set": "qa", "at": 1})), answer("r2"), mark.into()].concat();
    let own = [prompt("three", json!({})), answer("r3")].concat();
    let dropped = [prompt("two", json!({})), answer("r2"), own.clone()].concat();
    assert_eq!(folded(&kept, &dropped), format!("{kept}{own}"));
    // B's own first prompt says what an earlier prompt of A said, at another time: not a copy.
    let dropped = [prompt("one", json!({"at": 5})), answer("r1b")].concat();
    assert_eq!(folded(&kept, &dropped), format!("{kept}{dropped}"));
    // Only copies: nothing of B is added.
    let dropped = [prompt("two", json!({})), answer("r2")].concat();
    assert_eq!(folded(&kept, &dropped), kept);
}

/// A merged card's folder stays, marked as the kept run's, and so does one already
/// handed over to it; other folders are left alone.
#[test]
fn a_merged_card_folders_are_handed_over() {
    let parent = std::env::temp_dir().join(format!("puppeteer-merge-{}", uuid::Uuid::new_v4()));
    for dir in ["rb/mcp-results", "rc", "rx"] {
        std::fs::create_dir_all(parent.join(dir)).unwrap();
    }
    std::fs::write(parent.join("rb/mcp-results/r.txt"), "x").unwrap();
    std::fs::write(parent.join("rc/.merged-into"), "rb").unwrap();
    std::fs::write(parent.join("rb.log"), "log").unwrap();
    hand_over(&parent, "rb", "ra");
    assert!(parent.join("rb/mcp-results/r.txt").is_file());
    let owners: Vec<_> = ["rb", "rc", "rx"].iter().map(|d| merged_owner(&parent.join(d))).collect();
    assert_eq!(owners, [Some("ra".to_string()), Some("ra".to_string()), None]);
    std::fs::remove_dir_all(&parent).unwrap();
}
