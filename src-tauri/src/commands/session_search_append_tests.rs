//! Edge cases of the incremental index pass ([`index_run`]): a log that only
//! grew is read from its last indexed record on; anything else that may have
//! moved what is indexed (rewind, a rewritten mirror log, …) is rebuilt, and
//! either way the index ends as a full rebuild of the log would leave it.

use super::tests::{assistant, count, db, find, project, tool_result, user, write_log};
use super::*;
use std::fs;
use std::path::PathBuf;

fn log_path(dir: &Path, run: &str) -> PathBuf {
    dir.join(".puppeteer/runs").join(format!("{run}.log"))
}

fn append(dir: &Path, run: &str, content: &str) {
    use std::io::Write;
    let mut f = fs::OpenOptions::new().append(true).open(log_path(dir, run)).unwrap();
    f.write_all(content.as_bytes()).unwrap();
}

/// What `rewind.rs::cut_log` does: cut at `offset`, then add the marker record.
fn cut(dir: &Path, run: &str, offset: usize) {
    let f = fs::OpenOptions::new().write(true).open(log_path(dir, run)).unwrap();
    f.set_len(offset as u64).unwrap();
    drop(f);
    append(dir, run, "{\"type\":\"_puppeteer_rewind\",\"turn\":1,\"at\":\"2026-11-27T00:00:00Z\"}\n");
}

fn thinking_tokens() -> String {
    "{\"type\":\"system\",\"subtype\":\"thinking_tokens\",\"tokens\":120}\n".to_string()
}

fn result_line() -> String {
    "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\"}\n".to_string()
}

async fn rows(db: &Db, run: &str) -> Vec<(i64, i64, String)> {
    sqlx::query_as("SELECT id, log_offset, body FROM session_search_records WHERE run_id = ? ORDER BY log_offset")
        .bind(run)
        .fetch_all(db)
        .await
        .unwrap()
}

async fn pass(db: &Db, run: &str) -> Pass {
    index_run(db, run).await.unwrap().expect("the log changed, so it was read")
}

/// R3: the run's rows are exactly what a rebuild from byte 0 inserts, and a
/// search finds the same hits before and after a forced rebuild.
async fn assert_matches_rebuild(db: &Db, dir: &Path, run: &str, query: &str) {
    let indexed: Vec<(i64, String)> = rows(db, run).await.into_iter().map(|(_, o, b)| (o, b)).collect();
    let (rebuilt, _) = log_records(&log_path(dir, run), 0).unwrap();
    assert_eq!(indexed, rebuilt, "{run}: rows = a rebuild of the log");
    let hits = find(db, query).await;
    sqlx::query("DELETE FROM session_search_runs WHERE run_id = ?").bind(run).execute(db).await.unwrap();
    assert_eq!(pass(db, run).await.mode, Mode::Rebuild);
    assert_eq!(find(db, query).await, hits, "{run}: same hits after a rebuild");
}

#[tokio::test]
async fn a_grown_log_only_adds_its_new_records() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let first = [user("needle one"), assistant(serde_json::json!([{ "type": "text", "text": "needle reply" }]))].concat();
    write_log(&dir, "r1", &[first.as_str(), &result_line()].concat());
    assert_eq!(pass(&db, "r1").await, Pass { mode: Mode::Rebuild, bytes_read: (first.len() + result_line().len()) as u64, records: 2 });
    let before = rows(&db, "r1").await;

    let more = [user("needle two"), tool_result("needle in a tool"), assistant(serde_json::json!([{ "type": "text", "text": "needle three" }]))].concat();
    append(&dir, "r1", &more);
    let p = pass(&db, "r1").await;
    assert_eq!((p.mode, p.records), (Mode::Append, 2));
    // Read from the last indexed record on, not the whole log.
    let anchor = before.last().unwrap().1 as u64;
    assert_eq!(p.bytes_read, fs::metadata(log_path(&dir, "r1")).unwrap().len() - anchor + 1);
    let after = rows(&db, "r1").await;
    assert_eq!(after[..2], before[..], "old rows kept, ids unchanged");
    assert_eq!(after.len(), 4);
    assert_eq!(count(&db, "SELECT log_size FROM session_search_runs").await as u64, fs::metadata(log_path(&dir, "r1")).unwrap().len());
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_rewind_that_shortens_the_log_rebuilds() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let turn1 = [user("needle first"), assistant(serde_json::json!([{ "type": "text", "text": "needle answer one" }]))].concat();
    let turn2 = [user("needle second"), assistant(serde_json::json!([{ "type": "text", "text": "needle answer two" }]))].concat();
    write_log(&dir, "r1", &[turn1.as_str(), &turn2].concat());
    index_run(&db, "r1").await.unwrap();

    cut(&dir, "r1", turn1.len());
    let p = pass(&db, "r1").await;
    assert_eq!((p.mode, p.records), (Mode::Rebuild, 2));
    assert!(find(&db, "second").await.is_empty());
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_rewind_then_a_longer_turn_rebuilds_on_the_moved_anchor() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let turn1 = user("needle first");
    let turn2 = [user("needle short"), assistant(serde_json::json!([{ "type": "text", "text": "needle old reply" }]))].concat();
    write_log(&dir, "r1", &[turn1.as_str(), &turn2].concat());
    index_run(&db, "r1").await.unwrap();
    let old_size = (turn1.len() + turn2.len()) as u64;

    // Cut back to turn 1, then a new turn 2 longer than the old one: the log is
    // bigger than when indexed, but the last indexed record is not where it was.
    cut(&dir, "r1", turn1.len());
    append(&dir, "r1", &[user(&"needle new and much longer ".repeat(8)), assistant(serde_json::json!([{ "type": "text", "text": "needle new reply" }]))].concat());
    assert!(fs::metadata(log_path(&dir, "r1")).unwrap().len() >= old_size);
    assert_eq!(pass(&db, "r1").await.mode, Mode::Rebuild);
    assert!(find(&db, "old reply").await.is_empty(), "the cut turn is gone");
    assert_eq!(find(&db, "new reply").await.len(), 1);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_cut_after_the_last_text_rereads_from_that_text() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let text = [user("needle ask"), assistant(serde_json::json!([{ "type": "text", "text": "needle answer" }]))].concat();
    // A long non-text tail after the last indexed record.
    let tail = [tool_result(&"x".repeat(400)), result_line()].concat();
    write_log(&dir, "r1", &[text.as_str(), &tail].concat());
    index_run(&db, "r1").await.unwrap();

    // The tail is replaced by lines of other lengths, past the old size: the
    // old size now falls inside a line, so reading from it would lose a record.
    cut(&dir, "r1", text.len());
    append(&dir, "r1", &[user("needle after the cut"), tool_result(&"y".repeat(500)), user("needle last")].concat());
    let p = pass(&db, "r1").await;
    assert_eq!((p.mode, p.records), (Mode::Append, 2));
    assert_eq!(find(&db, "after the cut").await.len(), 1);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_resync_that_rewrites_the_log() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let common = user("needle shared start");
    write_log(&dir, "r1", &[common.as_str(), &user("needle from copy A")].concat());
    index_run(&db, "r1").await.unwrap();

    // A mirror sync rewrites the whole file; when the transcript only grew, the
    // new log starts with the old one, so only the new turns are added.
    write_log(&dir, "r1", &[common.as_str(), &user("needle from copy A"), &user("needle later in A")].concat());
    assert_eq!(pass(&db, "r1").await.mode, Mode::Append);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;

    // Re-sync from a diverged copy (CA-R01): same start, other turns, longer.
    write_log(&dir, "r1", &[common.as_str(), &user("needle from copy B, which ran on"), &user("needle more of B")].concat());
    assert_eq!(pass(&db, "r1").await.mode, Mode::Rebuild);
    assert!(find(&db, "copy A").await.is_empty());
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn noise_lines_and_their_later_removal() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    // A log from before CA-35: thinking_tokens lines between the records.
    let old = [user("needle q"), thinking_tokens(), thinking_tokens(), assistant(serde_json::json!([{ "type": "text", "text": "needle a" }])), thinking_tokens()].concat();
    write_log(&dir, "r1", &old);
    index_run(&db, "r1").await.unwrap();
    // New turns (after CA-35) carry none: appended as usual.
    append(&dir, "r1", &[user("needle q2"), assistant(serde_json::json!([{ "type": "text", "text": "needle a2" }]))].concat());
    assert_eq!(pass(&db, "r1").await.mode, Mode::Append);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;

    // The same log written again without the noise: every offset moves.
    let clean = [user("needle q"), assistant(serde_json::json!([{ "type": "text", "text": "needle a" }])), user("needle q2"), assistant(serde_json::json!([{ "type": "text", "text": "needle a2" }]))].concat();
    write_log(&dir, "r1", &clean);
    assert_eq!(pass(&db, "r1").await.mode, Mode::Rebuild);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_half_written_last_line_is_read_once_complete() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    let done = user("needle whole");
    let next = user("needle was half written");
    write_log(&dir, "r1", &[done.as_str(), &next[..next.len() / 2]].concat());
    index_run(&db, "r1").await.unwrap();
    assert_eq!(find(&db, "half written").await.len(), 0);

    append(&dir, "r1", &next[next.len() / 2..]);
    assert_eq!(pass(&db, "r1").await, Pass { mode: Mode::Append, bytes_read: (done.len() + next.len()) as u64, records: 1 });
    assert_eq!(find(&db, "half written").await.len(), 1);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_log_without_text_yet_is_read_whole() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    write_log(&dir, "r1", &"{\"type\":\"system\",\"subtype\":\"init\"}\n".to_string());
    assert_eq!(pass(&db, "r1").await.records, 0);
    // No record to anchor on: read again from the start.
    append(&dir, "r1", &user("needle first text"));
    assert_eq!(pass(&db, "r1").await.mode, Mode::Rebuild);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_touched_but_unchanged_log_adds_nothing() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    write_log(&dir, "r1", &[user("needle a"), user("needle b")].concat());
    index_run(&db, "r1").await.unwrap();
    let before = rows(&db, "r1").await;
    // Same bytes, new mtime.
    sqlx::query("UPDATE session_search_runs SET log_mtime_ns = 1").execute(&db).await.unwrap();
    let p = pass(&db, "r1").await;
    assert_eq!((p.mode, p.records), (Mode::Append, 0));
    assert_eq!(rows(&db, "r1").await, before);
    assert!(index_run(&db, "r1").await.unwrap().is_none(), "stat recorded again");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn trash_and_restore_keep_the_index_incremental() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    write_log(&dir, "r1", &user("needle before trash"));
    index_run(&db, "r1").await.unwrap();
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").execute(&db).await.unwrap();
    // A mirror sync can still update a trashed run's log.
    append(&dir, "r1", &user("needle while trashed"));
    assert_eq!(pass(&db, "r1").await.mode, Mode::Append);
    assert!(find(&db, "needle").await.is_empty());
    sqlx::query("UPDATE runs SET deleted_at = NULL").execute(&db).await.unwrap();
    assert_eq!(find(&db, "needle").await.len(), 2);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_deleted_run_or_a_lost_log_leaves_no_rows() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01"), ("r2", "2026-01-02")]).await;
    write_log(&dir, "r1", &user("needle one"));
    write_log(&dir, "r2", &user("needle two"));
    index_run(&db, "r1").await.unwrap();
    index_run(&db, "r2").await.unwrap();

    // The log is gone: nothing of the run can be found any more.
    fs::remove_file(log_path(&dir, "r1")).unwrap();
    assert_eq!(pass(&db, "r1").await.records, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_runs WHERE run_id = 'r1'").await, 0);

    // A deleted (purged) run: its rows went with it, and a late refresh adds none.
    append(&dir, "r2", &user("needle late"));
    sqlx::query("DELETE FROM runs WHERE id = 'r2'").execute(&db).await.unwrap();
    assert!(index_run(&db, "r2").await.is_err());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_records").await, 0);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn two_refreshes_at_once_add_each_record_once() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    write_log(&dir, "r1", &user("needle one"));
    index_run(&db, "r1").await.unwrap();
    append(&dir, "r1", &[user("needle two"), user("needle three")].concat());
    let (a, b) = tokio::join!(index_run(&db, "r1"), index_run(&db, "r1"));
    a.unwrap();
    b.unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_records").await, 3);
    assert_matches_rebuild(&db, &dir, "r1", "needle").await;
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_large_log_appends_without_reading_it_again() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
    // ~6 MB: turns with a large tool result each.
    let turn = [user("needle ask"), tool_result(&"z".repeat(30_000)), assistant(serde_json::json!([{ "type": "text", "text": "needle done" }]))].concat();
    write_log(&dir, "r1", &turn.repeat(200));
    let first = pass(&db, "r1").await;
    assert_eq!((first.mode, first.records), (Mode::Rebuild, 400));
    assert!(first.bytes_read > 6_000_000);

    let extra = [user("needle one more"), assistant(serde_json::json!([{ "type": "text", "text": "needle ok" }]))].concat();
    append(&dir, "r1", &extra);
    let p = pass(&db, "r1").await;
    assert_eq!((p.mode, p.records), (Mode::Append, 2));
    let anchor_line = assistant(serde_json::json!([{ "type": "text", "text": "needle done" }])).len();
    assert_eq!(p.bytes_read, (anchor_line + extra.len() + 1) as u64);
    assert_matches_rebuild(&db, &dir, "r1", "one more").await;
    let _ = fs::remove_dir_all(&dir);
}
