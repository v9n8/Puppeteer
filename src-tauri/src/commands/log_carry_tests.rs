//! Result cards survive a run log rebuilt from its transcript (CF-01).

use super::*;
use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn nudge(n: &str) -> String {
    format!("[session] A worker you spawned has finished its turn. #{n}")
}

/// A native (drain-written) user line with string content.
fn user(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

fn reply(text: &str) -> String {
    json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string()
}

fn card(worker: &str) -> String {
    format!("{{\"type\":\"{RECORD_TYPE}\",\"workers\":[{{\"id\":\"{worker}\",\"status\":\"done\"}}]}}")
}

fn idle_card(worker: &str) -> String {
    format!("{{\"type\":\"{RECORD_TYPE}\",\"workers\":[{{\"id\":\"{worker}\"}}],\"nudge\":false}}")
}

fn lines(ls: &[String]) -> String {
    ls.iter().map(|l| format!("{l}\n")).collect()
}

fn carried(old: &[String], rebuilt: &[String]) -> String {
    carry(&lines(old), &lines(rebuilt)).expect("old log holds a card").log
}

// ---- carry(): the pure merge ----

#[test]
fn cards_land_right_after_their_nudge_in_old_order() {
    let old = [user("go"), user(&nudge("1")), card("a"), card("b"), reply("ok")];
    let rebuilt = [user("go"), user(&nudge("1")), reply("ok")];
    assert_eq!(carried(&old, &rebuilt), lines(&[user("go"), user(&nudge("1")), card("a"), card("b"), reply("ok")]));
}

#[test]
fn a_repeated_nudge_text_is_matched_by_occurrence() {
    let old = [user(&nudge("1")), card("a"), reply("x"), user(&nudge("1")), card("b"), reply("y")];
    let rebuilt = [user(&nudge("1")), reply("x"), user(&nudge("1")), reply("y")];
    assert_eq!(
        carried(&old, &rebuilt),
        lines(&[user(&nudge("1")), card("a"), reply("x"), user(&nudge("1")), card("b"), reply("y")])
    );
}

#[test]
fn a_card_whose_nudge_is_gone_follows_the_previous_surviving_nudge() {
    let old = [user(&nudge("1")), card("a"), user(&nudge("gone")), card("b"), user(&nudge("3")), card("c")];
    let rebuilt = [user(&nudge("1")), reply("x"), user(&nudge("3"))];
    assert_eq!(
        carried(&old, &rebuilt),
        lines(&[user(&nudge("1")), card("a"), card("b"), reply("x"), user(&nudge("3")), card("c")])
    );
}

#[test]
fn a_card_with_no_surviving_nudge_goes_before_the_first_nudge() {
    let old = [user("go"), card("early"), user(&nudge("gone")), card("orphan"), user(&nudge("2")), card("b")];
    let rebuilt = [user("go"), reply("x"), user(&nudge("2"))];
    let c = carry(&lines(&old), &lines(&rebuilt)).unwrap();
    assert_eq!(c.log, lines(&[user("go"), reply("x"), card("early"), card("orphan"), user(&nudge("2")), card("b")]));
    assert_eq!((c.cards, c.unanchored), (3, 2));
}

#[test]
fn cards_go_at_the_end_when_the_rebuilt_log_has_no_nudge() {
    let old = [user(&nudge("1")), card("a")];
    let rebuilt = format!("{}\n{}", user("go"), reply("x")); // no trailing newline
    let c = carry(&lines(&old), &rebuilt).unwrap();
    assert_eq!(c.log, lines(&[user("go"), reply("x"), card("a")]));
}

#[test]
fn a_nudge_false_card_is_anchored_like_any_card() {
    let old = [user(&nudge("1")), reply("x"), idle_card("w")];
    let rebuilt = [user(&nudge("1")), reply("x")];
    assert_eq!(carried(&old, &rebuilt), lines(&[user(&nudge("1")), idle_card("w"), reply("x")]));
}

#[test]
fn carrying_its_own_output_changes_nothing() {
    let old = [
        card("early"),
        user(&nudge("1")),
        card("a"),
        user(&nudge("gone")),
        card("b"),
        user(&nudge("2")),
        idle_card("c"),
    ];
    let rebuilt = format!("{}\n{}\n{}\n{}", user("go"), user(&nudge("1")), reply("x"), user(&nudge("2")));
    let once = carry(&lines(&old), &rebuilt).unwrap().log;
    let twice = carry(&once, &rebuilt).unwrap().log;
    assert_eq!(once, twice);
    assert_eq!(once.matches(RECORD_TYPE).count(), 4);
}

#[test]
fn only_card_records_are_carried() {
    let mention = reply(&format!("the log keeps {RECORD_TYPE} lines"));
    let old = [
        user(&nudge("1")),
        card("a"),
        r#"{"type":"result","total_cost_usd":1}"#.to_string(),
        r#"{"type":"_puppeteer_turn_cut","reason":"quota"}"#.to_string(),
        r#"{"type":"_puppeteer_step_at","at":1}"#.to_string(),
        "[stderr] something broke".to_string(),
        mention,
    ];
    let rebuilt = [user(&nudge("1"))];
    assert_eq!(carried(&old, &rebuilt), lines(&[user(&nudge("1")), card("a")]));
}

#[test]
fn nudge_text_matches_across_string_and_block_content() {
    let blocks = json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "text", "text": format!("  {}  ", nudge("1"))},
        {"type": "tool_result", "content": "x"},
        {"type": "text", "text": "   "},
        {"type": "text", "text": "more"},
    ]}})
    .to_string();
    let old = [user(&format!("{}\nmore\n", nudge("1"))), card("a")];
    assert_eq!(carried(&old, std::slice::from_ref(&blocks)), lines(&[blocks, card("a")]));
}

#[test]
fn no_card_means_no_carry() {
    let old = [user(&nudge("1")), reply(&format!("about {RECORD_TYPE}"))];
    assert!(carry(&lines(&old), &lines(&[user(&nudge("1"))])).is_none());
}

#[test]
fn counts_report_carried_and_unanchored_cards() {
    let old = [card("head"), user(&nudge("1")), card("a"), card("b")];
    let c = carry(&lines(&old), &lines(&[user(&nudge("1"))])).unwrap();
    assert_eq!((c.cards, c.unanchored), (3, 1));
}

// ---- through the mirror core, as every rebuild trigger reaches it ----

struct Fixture {
    root: PathBuf,
    cwd: String,
    transcript: PathBuf,
    log: PathBuf,
    db: sqlx::SqlitePool,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.log);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A finished conductor run `r1` of session `s1`, mirrored up to `synced` bytes.
async fn fixture(synced: Option<i64>) -> Fixture {
    let root = std::env::temp_dir().join(format!("puppeteer-log-carry-{}", uuid::Uuid::new_v4()));
    let cwd = root.join("proj").to_str().unwrap().to_string();
    fs::create_dir_all(&cwd).unwrap();
    let at = |v: serde_json::Value| {
        let mut v = v;
        v["cwd"] = json!(cwd);
        v.to_string()
    };
    let block_nudge = json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": nudge("2")}]}});
    let turns = [
        serde_json::from_str(&user("start the work")).unwrap(),
        serde_json::from_str(&reply("spawning")).unwrap(),
        serde_json::from_str(&user(&nudge("1"))).unwrap(),
        serde_json::from_str(&reply("noted one")).unwrap(),
        block_nudge,
        serde_json::from_str(&reply("noted two")).unwrap(),
        serde_json::from_str(&user(&nudge("3"))).unwrap(),
        serde_json::from_str(&reply("noted three")).unwrap(),
    ];
    let transcript = root.join("s1.jsonl");
    fs::write(&transcript, turns.into_iter().map(|v| at(v) + "\n").collect::<String>()).unwrap();

    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(&cwd)
        .execute(&db)
        .await
        .unwrap();
    let run = format!("r-{}", uuid::Uuid::new_v4());
    sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_synced_size, created_at) VALUES (?, 'p1', 'session', 'done', 'claude', 's1', ?, 'c')")
        .bind(&run)
        .bind(synced)
        .execute(&db)
        .await
        .unwrap();
    let runs_dir = crate::data_root::get().runs_dir(&cwd);
    fs::create_dir_all(&runs_dir).unwrap();
    let log = runs_dir.join(format!("{run}.log"));
    Fixture { root, cwd, transcript, log, db }
}

/// The drain's log: cards E (before any nudge), A, B (`nudge:false`), D (its
/// nudge is not in the transcript) and C, among records a rebuild drops.
fn old_log(with_cards: bool) -> String {
    let card_lines = [card("E"), card("A"), idle_card("B"), card("D"), card("C")];
    let c = |i: usize| if with_cards { vec![card_lines[i].clone()] } else { Vec::new() };
    let mut ls = vec![user("start the work")];
    ls.extend(c(0));
    ls.extend([reply("spawning"), r#"{"type":"result","total_cost_usd":0.1}"#.into(), user(&nudge("1"))]);
    ls.extend(c(1));
    ls.extend([reply("noted one"), user(&nudge("2")), reply("noted two")]);
    ls.extend(c(2));
    ls.extend([r#"{"type":"_puppeteer_turn_cut","reason":"quota"}"#.into(), user(&nudge("only in the old log"))]);
    ls.extend(c(3));
    ls.extend([user(&nudge("3"))]);
    ls.extend(c(4));
    ls.extend([reply(&format!("I read {RECORD_TYPE} lines")), "[stderr] noise".into(), reply("noted three")]);
    lines(&ls)
}

async fn sync(f: &Fixture, force: bool) -> SyncOutcome {
    upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "s1", "claude", &f.transcript, parse_transcript, false, force)
        .await
        .unwrap()
}

fn plain(f: &Fixture) -> String {
    parse_transcript(&f.transcript, &f.cwd).unwrap().log
}

/// The plain rebuild with every card where it was: E before nudge 1 (no
/// nudge before it), A after nudge 1, B then D after nudge 2 (D's nudge is
/// gone), C after nudge 3.
fn expected(f: &Fixture) -> String {
    let mut out = String::new();
    for line in plain(f).split_inclusive('\n') {
        let after = |n: &str| line.contains(&format!("{}\"", nudge(n)));
        if after("1") {
            out += &(card("E") + "\n");
        }
        out += line;
        let cards = match () {
            _ if after("1") => vec![card("A")],
            _ if after("2") => vec![idle_card("B"), card("D")],
            _ if after("3") => vec![card("C")],
            _ => Vec::new(),
        };
        out += &lines(&cards);
    }
    out
}

fn written(f: &Fixture) -> String {
    fs::read_to_string(&f.log).unwrap()
}

#[tokio::test]
async fn a_sync_rebuild_keeps_every_card_where_it_was() {
    // Mirrored once at 1 byte: the transcript "grew", so the watcher rebuilds.
    let f = fixture(Some(1)).await;
    fs::write(&f.log, old_log(true)).unwrap();
    assert!(matches!(sync(&f, false).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), expected(&f));
}

#[tokio::test]
async fn a_resync_keeps_the_cards_of_a_log_the_sync_skips() {
    let f = fixture(None).await;
    let full = fs::metadata(&f.transcript).unwrap().len() as i64;
    sqlx::query("UPDATE runs SET transcript_synced_size = ?").bind(full).execute(&f.db).await.unwrap();
    fs::write(&f.log, old_log(true)).unwrap();
    assert!(matches!(sync(&f, false).await, SyncOutcome::Skipped));
    assert_eq!(written(&f), old_log(true), "the skipped sync leaves the log alone");
    // Re-sync: the same call `run_resync` makes, forced.
    assert!(matches!(sync(&f, true).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), expected(&f));
}

#[tokio::test]
async fn a_second_rebuild_writes_the_same_bytes() {
    let f = fixture(Some(1)).await;
    fs::write(&f.log, old_log(true)).unwrap();
    sync(&f, false).await;
    let once = written(&f);
    assert!(matches!(sync(&f, true).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), once);
    assert_eq!(once.matches(&format!("{{\"type\":\"{RECORD_TYPE}\"")).count(), 5);
}

#[tokio::test]
async fn a_log_without_cards_is_rebuilt_as_today() {
    let f = fixture(Some(1)).await;
    fs::write(&f.log, old_log(false)).unwrap();
    assert!(matches!(sync(&f, false).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), plain(&f));
}

#[tokio::test]
async fn an_unreadable_old_log_is_rebuilt_as_today() {
    let f = fixture(Some(1)).await;
    let mut bytes = old_log(true).into_bytes();
    bytes.extend([0xff, 0xfe, b'\n']);
    fs::write(&f.log, bytes).unwrap();
    assert!(matches!(sync(&f, false).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), plain(&f));
}

#[tokio::test]
async fn a_missing_old_log_is_rebuilt_as_today() {
    // Never mirrored and no log yet: the mtime guard rebuilds it.
    let f = fixture(None).await;
    assert!(matches!(sync(&f, false).await, SyncOutcome::Updated(_)));
    assert_eq!(written(&f), plain(&f));
}

// ---- the rebuild replaces the log whole ----

/// Temp files `write_atomic` left beside `path`.
fn temp_files(path: &std::path::Path) -> Vec<String> {
    let prefix = format!("{}.tmp-", path.file_name().unwrap().to_string_lossy());
    fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&prefix))
        .collect()
}

#[tokio::test]
async fn an_atomic_write_replaces_the_file_and_leaves_no_temp_file() {
    let dir = std::env::temp_dir().join(format!("puppeteer-atomic-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let log = dir.join("r.log");
    fs::write(&log, "an old and much longer log\n").unwrap();
    write_atomic(&log, "new\n").await.unwrap();
    assert_eq!(fs::read_to_string(&log).unwrap(), "new\n");
    assert!(temp_files(&log).is_empty());

    // The rename fails (a folder holds the name): the error comes back, no temp file stays.
    let taken = dir.join("taken.log");
    fs::create_dir_all(taken.join("inner")).unwrap();
    assert!(write_atomic(&taken, "x\n").await.is_err());
    assert!(temp_files(&taken).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_temp_log_reaches_the_disk_before_the_rename() {
    // A power loss cannot be staged in a test: check the source order instead.
    let src = include_str!("log_carry.rs").replace("\r\n", "\n");
    let start = src.find("pub(crate) async fn write_atomic(").unwrap();
    let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
    // `flush` first: it is what returns a failed background write of tokio's `write_all`.
    let flushed = body.find("flush().await?").expect("the temp file is flushed");
    let synced = body.find("sync_all().await?").expect("the temp file is synced");
    let renamed = body.find("tokio::fs::rename(").unwrap();
    assert!(flushed < synced && synced < renamed, "flush, then sync_all, then the rename");
}

/// A rebuild reading the log while another one writes it must find it whole:
/// the log is replaced, never cut in place, so a reader already in it keeps
/// the old log's every byte. On Windows too: `std` opens files with delete
/// sharing, and its rename falls back to POSIX semantics when the plain one
/// is refused.
#[tokio::test]
async fn a_reader_of_the_old_log_never_sees_it_cut_by_a_rebuild() {
    use std::io::Read;
    let f = fixture(Some(1)).await;
    fs::write(&f.log, old_log(true)).unwrap();
    let mut reader = fs::File::open(&f.log).unwrap();
    assert!(matches!(sync(&f, false).await, SyncOutcome::Updated(_)));
    let mut seen = String::new();
    reader.read_to_string(&mut seen).unwrap();
    assert_eq!(seen, old_log(true));
    assert_eq!(written(&f), expected(&f));
    assert!(temp_files(&f.log).is_empty());
}

/// A Codex session is mirrored by the same writer: a rebuild while the app
/// reads the log leaves the reader the old log whole and puts the new one in
/// place, with no temp file left.
#[tokio::test]
async fn a_codex_rollout_log_is_replaced_whole_while_it_is_read() {
    use crate::commands::codex_sessions::parse_codex_rollout;
    use std::io::{Read, Write};
    let f = fixture(None).await;
    let event = |kind: &str, text: &str| json!({"type": "event_msg", "payload": {"type": kind, "message": text}}).to_string() + "\n";
    let rollout = f.root.join("rollout-thread-1.jsonl");
    let meta = json!({"type": "session_meta", "payload": {"cwd": f.cwd, "id": "thread-1", "model": "gpt-x"}});
    fs::write(&rollout, format!("{meta}\n{}{}", event("user_message", "build it"), event("agent_message", "done"))).unwrap();
    let sync = || upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "thread-1", "codex", &rollout, parse_codex_rollout, false, false);
    let rebuilt = || parse_codex_rollout(&rollout, &f.cwd).unwrap().log;

    let SyncOutcome::Imported(id) = sync().await.unwrap() else { panic!("imported") };
    let log = crate::data_root::get().runs_dir(&f.cwd).join(format!("{id}.log"));
    let first = fs::read_to_string(&log).unwrap();
    assert_eq!(first, rebuilt());

    // The session goes on at a terminal while the app has the log open.
    let mut reader = fs::File::open(&log).unwrap();
    let mut more = fs::OpenOptions::new().append(true).open(&rollout).unwrap();
    more.write_all(format!("{}{}", event("user_message", "and test it"), event("agent_message", "tested")).as_bytes()).unwrap();
    assert!(matches!(sync().await.unwrap(), SyncOutcome::Updated(_)));
    let mut seen = String::new();
    reader.read_to_string(&mut seen).unwrap();
    drop(reader);
    assert_eq!(seen, first);
    let now = fs::read_to_string(&log).unwrap();
    assert_eq!(now, rebuilt());
    assert!(now.contains("tested"));
    assert!(temp_files(&log).is_empty());
    let _ = fs::remove_file(&log);
}

// ---- a refused rename is tried again (Windows) ----

#[test]
fn a_refused_rename_is_retried_only_on_windows() {
    let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let sharing = || std::io::Error::from_raw_os_error(32);
    let locked = || std::io::Error::from_raw_os_error(33);
    let not_found = || std::io::Error::from(std::io::ErrorKind::NotFound);
    assert!(rename_may_clear("windows", &denied()));
    assert!(rename_may_clear("windows", &sharing()));
    assert!(rename_may_clear("windows", &locked()));
    assert!(!rename_may_clear("windows", &not_found()));
    for os in ["macos", "linux"] {
        for e in [denied(), sharing(), locked(), not_found()] {
            assert!(!rename_may_clear(os, &e), "{os}: {e}");
        }
    }
}

/// A rename failing `fails` times with `kind`, then going through; how many calls it took.
async fn rename_calls(fails: u32, kind: std::io::ErrorKind) -> (std::io::Result<()>, u32) {
    let calls = std::cell::Cell::new(0);
    let rename = || {
        calls.set(calls.get() + 1);
        std::future::ready(if calls.get() <= fails { Err(kind.into()) } else { Ok(()) })
    };
    let may_clear = |e: &std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    let result = rename_retrying(rename, may_clear, std::time::Duration::ZERO).await;
    (result, calls.get())
}

#[tokio::test]
async fn a_rename_retries_until_it_goes_through_or_the_tries_run_out() {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    let (result, calls) = rename_calls(0, PermissionDenied).await;
    assert!(result.is_ok());
    assert_eq!(calls, 1);
    let (result, calls) = rename_calls(2, PermissionDenied).await;
    assert!(result.is_ok());
    assert_eq!(calls, 3);
    // Refused on every try: the first call and RENAME_RETRIES more, then the error.
    let (result, calls) = rename_calls(u32::MAX, PermissionDenied).await;
    assert_eq!(result.unwrap_err().kind(), PermissionDenied);
    assert_eq!(calls, 1 + RENAME_RETRIES);
    // An error that waiting does not clear comes back at once.
    let (result, calls) = rename_calls(u32::MAX, NotFound).await;
    assert_eq!(result.unwrap_err().kind(), NotFound);
    assert_eq!(calls, 1);
}

/// Another program holds the log open without delete sharing (an editor,
/// antivirus, the indexer): every try is refused, the old log stays whole and
/// no temp file is left. The error is one the retry waits on, so the rename
/// was tried again before giving up.
#[cfg(windows)]
#[tokio::test]
async fn a_log_held_open_without_delete_sharing_keeps_the_old_log() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!("puppeteer-atomic-held-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let log = dir.join("r.log");
    fs::write(&log, "old\n").unwrap();
    let holder = fs::OpenOptions::new().read(true).share_mode(0).open(&log).unwrap();
    let err = write_atomic(&log, "new\n").await.unwrap_err();
    assert!(rename_may_clear("windows", &err), "{err}");
    drop(holder);
    assert_eq!(fs::read_to_string(&log).unwrap(), "old\n");
    assert!(temp_files(&log).is_empty());
    let _ = fs::remove_dir_all(&dir);
}
