//! Side chats (TU-09) against a DB and a project folder: the main session is
//! never touched, the copy ends at the last finished turn, many open side chats
//! per main session (one per panel tab), and a side chat stays out of every run list.

use super::*;
use crate::runs::fork::pending;
use serde_json::json;
use std::path::PathBuf;

fn prompt(text: &str, turn: i64) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "turn": turn })
}

fn init(session: &str) -> Value {
    json!({ "type": "system", "subtype": "init", "session_id": session })
}

fn assistant(uuid: &str, session: &str) -> Value {
    json!({ "type": "assistant", "uuid": uuid, "session_id": session, "parent_tool_use_id": null,
            "message": { "content": [{ "type": "text", "text": "ok" }] } })
}

fn result() -> Value {
    json!({ "type": "result", "session_id": "s1" })
}

fn log(records: &[Value]) -> String {
    let mut out = String::from("[stderr] warming up\n");
    for r in records {
        out.push_str(&r.to_string());
        out.push('\n');
    }
    out
}

/// Byte offset of the line that starts with `record`.
fn offset_of(text: &str, record: &Value) -> u64 {
    text.find(&record.to_string()).unwrap() as u64
}

/// Two finished Claude turns.
fn finished() -> String {
    log(&[
        prompt("one", 1),
        init("s1"),
        assistant("a1", "s1"),
        result(),
        prompt("two", 2),
        init("s1"),
        assistant("a2", "s1"),
        result(),
    ])
}

struct Fixture {
    db: Db,
    registry: RunRegistry,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn log(&self, run_id: &str) -> PathBuf {
        crate::data_root::get().run_log(&self.dir, run_id)
    }

    fn read(&self, run_id: &str) -> String {
        std::fs::read_to_string(self.log(run_id)).unwrap()
    }
}

/// A finished Claude session `src` titled "Refactor" whose log is `text`.
async fn fixture(text: &str) -> Fixture {
    fixture_named(text, "src").await
}

/// The same session as `id`: the Rewind guard is per run id and global to the
/// test process, so a test that cuts must not share its id with the others.
async fn fixture_named(text: &str, id: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("puppeteer-side-chat-{}", uuid::Uuid::new_v4()));
    let log = crate::data_root::get().run_log(&dir, id);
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
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title, created_at, finished_at)
         VALUES (?, 'p1', 'session', 'done', 'claude', 's1', '/t/s1.jsonl', 'Refactor', 'c', 'f')",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    Fixture { db, registry: RunRegistry::default(), dir }
}

async fn set(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

type MainRow = (String, Option<String>, Option<String>, Option<String>, Option<String>);

async fn main_row(db: &Db) -> MainRow {
    sqlx::query_as("SELECT status, title, unread_at, archived_at, limit_resume_at FROM runs WHERE id = 'src'")
        .fetch_one(db)
        .await
        .unwrap()
}

async fn side_cols(db: &Db, id: &str) -> (Option<String>, Option<i64>, Option<String>, Option<String>) {
    sqlx::query_as("SELECT side_of_run_id, side_from, title, archived_at FROM runs WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn title_cols(db: &Db, id: &str) -> (Option<String>, i64) {
    sqlx::query_as("SELECT title, title_auto FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn count_runs(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn an_idle_main_session_is_copied_and_left_alone() {
    let text = finished();
    let f = fixture(&text).await;
    let before = main_row(&f.db).await;

    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(
        (side.main_run_id.as_str(), side.title.as_deref(), side.from, side.status.as_str()),
        ("src", None, text.len() as u64, "done")
    );
    assert!(side.conversation);
    assert_eq!(side_cols(&f.db, &side.id).await, (Some("src".into()), Some(text.len() as i64), None, None));
    let copied = f.read(&side.id);
    assert!(copied.starts_with(&text));
    let lines: Vec<String> = copied.lines().map(str::to_string).collect();
    assert_eq!(pending(&lines).and_then(|s| s.resume_at).as_deref(), Some("a2"));

    // The main session: same row, same log, no new line.
    assert_eq!(main_row(&f.db).await, before);
    assert_eq!(f.read("src"), text);
}

#[tokio::test]
async fn a_running_main_session_is_copied_up_to_its_last_finished_turn() {
    let partial = "{\"type\":\"assistant\",\"uuid\":\"a4\"";
    let text = format!("{}{}\n{}\n{partial}", finished(), prompt("three", 3), assistant("a3", "s1"));
    let f = fixture(&text).await;
    set(&f.db, "UPDATE runs SET status = 'running' WHERE id = 'src'").await;

    let side = create(&f.db, &f.registry, "src").await.unwrap();
    let three = offset_of(&text, &prompt("three", 3));
    assert_eq!(side.from, three, "the side chat's own turns start where the running one did");
    let copied = f.read(&side.id);
    assert!(copied.starts_with(&text[..three as usize]));
    assert!(!copied.contains("\"three\"") && !copied.contains("a4"), "the running turn stays out");
    let lines: Vec<String> = copied.lines().map(str::to_string).collect();
    assert_eq!(pending(&lines).and_then(|s| s.resume_at).as_deref(), Some("a2"));

    // The running turn goes on: status and log untouched.
    assert_eq!(main_row(&f.db).await.0, "running");
    assert_eq!(f.read("src"), text);
}

#[tokio::test]
async fn a_turn_begun_after_the_status_read_stays_out() {
    // The status still reads "done" (the default), but the pinned log already holds turn 3.
    let text = format!("{}{}\n{}\n", finished(), prompt("three", 3), assistant("a3", "s1"));
    let f = fixture(&text).await;

    let side = create(&f.db, &f.registry, "src").await.unwrap();
    let three = offset_of(&text, &prompt("three", 3));
    assert_eq!(side.from, three);
    let copied = f.read(&side.id);
    assert!(copied.starts_with(&text[..three as usize]));
    assert!(!copied.contains("\"three\"") && !copied.contains("\"a3\""), "the begun turn stays out");
    let lines: Vec<String> = copied.lines().map(str::to_string).collect();
    assert_eq!(pending(&lines).and_then(|s| s.resume_at).as_deref(), Some("a2"));
    assert_eq!(f.read("src"), text);
}

#[tokio::test]
async fn an_unfinished_first_turn_of_an_idle_session_is_copied_whole() {
    // Stopped before its first `result`: no finished turn to end at, so nothing to wait for.
    let text = log(&[prompt("one", 1), init("s1"), assistant("a1", "s1")]);
    let f = fixture(&text).await;

    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(side.from, text.len() as u64);
    assert!(f.read(&side.id).starts_with(&text));
}

#[tokio::test]
async fn a_claim_on_the_main_session_does_not_block_the_open() {
    let f = fixture(&finished()).await;
    let resuming = crate::runs::claim::take(&f.registry, "src").await.unwrap();
    assert!(create(&f.db, &f.registry, "src").await.is_ok());
    assert!(!resuming.cancelled());
    // A plain fork still needs the run to itself.
    assert_eq!(crate::runs::fork::fork(&f.db, &f.registry, "src", None).await.unwrap_err(), "run_active");
}

#[tokio::test]
async fn the_main_session_keeps_its_scheduled_send() {
    let f = fixture(&finished()).await;
    crate::runs::limit_resume::arm(&f.db, "src", chrono::Utc::now(), Some("default")).await.unwrap();
    let armed = main_row(&f.db).await.4;
    assert!(armed.is_some());

    let first = create(&f.db, &f.registry, "src").await.unwrap();
    close(&f.db, &f.registry, &first.id).await.unwrap();
    let second = create(&f.db, &f.registry, "src").await.unwrap();
    keep(&f.db, &second.id).await.unwrap();
    assert_eq!(main_row(&f.db).await.4, armed, "open, close and keep leave it");

    // A fork (the user goes on there) still drops it.
    crate::runs::fork::fork(&f.db, &f.registry, "src", None).await.unwrap();
    assert_eq!(main_row(&f.db).await.4, None);
}

#[tokio::test]
async fn many_open_side_chats_listed_oldest_first() {
    let f = fixture(&finished()).await;
    assert!(list(&f.db, "src").await.unwrap().is_empty());
    let a = create(&f.db, &f.registry, "src").await.unwrap();
    let b = create(&f.db, &f.registry, "src").await.unwrap();
    assert_ne!(a.id, b.id, "each call forks a new one");
    let ids = |l: Vec<SideChat>| l.into_iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids(list(&f.db, "src").await.unwrap()), vec![a.id.clone(), b.id.clone()]);
    assert_eq!(list(&f.db, "src").await.unwrap()[0], a);
    assert_eq!(count_runs(&f.db).await, 3);
    // No unique index any more: a third open one of the same main is fine, listed last.
    set(
        &f.db,
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id)
         VALUES ('dup', 'p1', 'session', 'done', 'claude', '9999-12-31T00:00:00Z', 'src')",
    )
    .await;
    assert_eq!(ids(list(&f.db, "src").await.unwrap()), vec![a.id.clone(), b.id.clone(), "dup".to_string()]);
    // No side chat of a side chat.
    assert_eq!(create(&f.db, &f.registry, &a.id).await.unwrap_err(), "side_of_side");
}

/// Accounts `A` and `B` of both engines: a run's account columns point at them.
async fn accounts(db: &Db) {
    set(db, "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('A', 'a', '/a', 'c'), ('B', 'b', '/b', 'c')")
        .await;
    set(db, "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('A', 'a', '/xa', 'c'), ('B', 'b', '/xb', 'c')")
        .await;
}

async fn main_account(db: &Db, column: &str) -> Option<String> {
    sqlx::query_scalar(&format!("SELECT {column} FROM runs WHERE id = 'src'")).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_side_chat_lists_its_own_claude_account() {
    let f = fixture(&finished()).await;
    accounts(&f.db).await;
    set(&f.db, "UPDATE runs SET claude_account_id = 'A' WHERE id = 'src'").await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    // Forked from the main session's account; `new` and `list` agree.
    assert_eq!((side.claude_account_id.as_deref(), side.codex_account_id.as_deref()), (Some("A"), None));
    assert_eq!(list(&f.db, "src").await.unwrap()[0], side);
    let shape = serde_json::to_value(&side).unwrap();
    assert_eq!((&shape["claude_account_id"], shape.get("codex_account_id")), (&json!("A"), Some(&Value::Null)));

    // Switched in the side chat's picker: listed as switched, the main session keeps its own.
    set(&f.db, &format!("UPDATE runs SET claude_account_id = 'B' WHERE id = '{}'", side.id)).await;
    assert_eq!(list(&f.db, "src").await.unwrap()[0].claude_account_id.as_deref(), Some("B"));
    assert_eq!(main_account(&f.db, "claude_account_id").await.as_deref(), Some("A"));
    // None (the default) stays None: the main session's account is not put in its place.
    set(&f.db, &format!("UPDATE runs SET claude_account_id = NULL WHERE id = '{}'", side.id)).await;
    assert_eq!(list(&f.db, "src").await.unwrap()[0].claude_account_id, None);
    assert_eq!(main_account(&f.db, "claude_account_id").await.as_deref(), Some("A"));
}

#[tokio::test]
async fn a_side_chat_lists_its_own_codex_account() {
    let f = fixture(&finished()).await;
    accounts(&f.db).await;
    std::fs::write(f.log("src"), log(&[prompt("one", 1), init("th"), json!({ "type": "result" })])).unwrap();
    set(&f.db, "UPDATE runs SET engine = 'codex', session_id = 'th', codex_account_id = 'A' WHERE id = 'src'").await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(side.engine, "codex");
    assert_eq!((side.claude_account_id.as_deref(), side.codex_account_id.as_deref()), (None, Some("A")));
    let listed = |l: Vec<SideChat>| (l[0].claude_account_id.clone(), l[0].codex_account_id.clone());
    assert_eq!(listed(list(&f.db, "src").await.unwrap()), (None, Some("A".to_string())));

    set(&f.db, &format!("UPDATE runs SET codex_account_id = 'B' WHERE id = '{}'", side.id)).await;
    assert_eq!(listed(list(&f.db, "src").await.unwrap()), (None, Some("B".to_string())));
    assert_eq!(main_account(&f.db, "codex_account_id").await.as_deref(), Some("A"));
    set(&f.db, &format!("UPDATE runs SET codex_account_id = NULL WHERE id = '{}'", side.id)).await;
    assert_eq!(listed(list(&f.db, "src").await.unwrap()), (None, None));
    assert_eq!(main_account(&f.db, "codex_account_id").await.as_deref(), Some("A"));
}

#[tokio::test]
async fn a_side_chat_runs_on_its_main_sessions_engine_only() {
    use crate::commands::runs::session_selection::{check_engine, load};
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(side.engine, "claude");
    assert!(check_engine(&load(&f.db, &side.id).await.unwrap(), Some("codex")).unwrap_err().starts_with("session_engine_locked"));

    let f = fixture(&finished()).await;
    std::fs::write(f.log("src"), log(&[prompt("one", 1), init("th"), json!({ "type": "result" })])).unwrap();
    set(&f.db, "UPDATE runs SET engine = 'codex', session_id = 'th' WHERE id = 'src'").await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(side.engine, "codex");
    assert!(check_engine(&load(&f.db, &side.id).await.unwrap(), Some("claude")).unwrap_err().starts_with("session_engine_locked"));
}

#[tokio::test]
async fn nothing_finished_to_copy_yet_waits() {
    let f = fixture(&finished()).await;
    // Codex refuses thread/fork while the thread runs a turn.
    set(&f.db, "UPDATE runs SET engine = 'codex', status = 'running' WHERE id = 'src'").await;
    assert_eq!(create(&f.db, &f.registry, "src").await.unwrap_err(), "source_busy");
    // Claude running its first turn: nothing finished yet.
    std::fs::write(f.log("src"), log(&[prompt("one", 1), init("s1"), assistant("a1", "s1")])).unwrap();
    set(&f.db, "UPDATE runs SET engine = 'claude' WHERE id = 'src'").await;
    assert_eq!(create(&f.db, &f.registry, "src").await.unwrap_err(), "source_busy");
    assert_eq!(count_runs(&f.db).await, 1, "refusals leave nothing behind");
}

#[tokio::test]
async fn a_rewind_cutting_the_log_holds_the_open_back() {
    let f = fixture_named(&finished(), "src-cut").await;
    let cutting = crate::runs::log_reads::try_cut("src-cut").unwrap();
    assert_eq!(create(&f.db, &f.registry, "src-cut").await.unwrap_err(), "source_busy");
    drop(cutting);
    assert!(create(&f.db, &f.registry, "src-cut").await.is_ok());
    // The guard is released once the copy is made: a Rewind gets its cut.
    assert!(crate::runs::log_reads::try_cut("src-cut").is_some());
}

#[tokio::test]
async fn closing_archives_only_that_side_chat() {
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    let other = create(&f.db, &f.registry, "src").await.unwrap();
    close(&f.db, &f.registry, &side.id).await.unwrap();
    let (side_of, _, _, archived) = side_cols(&f.db, &side.id).await;
    assert_eq!(side_of.as_deref(), Some("src"), "still hidden");
    assert!(archived.is_some());
    assert_eq!(side_cols(&f.db, &other.id).await.3, None, "the other tab stays open");
    assert_eq!(list(&f.db, "src").await.unwrap(), vec![other.clone()]);

    let next = create(&f.db, &f.registry, "src").await.unwrap();
    assert_ne!(next.id, side.id);
    set(&f.db, &format!("UPDATE runs SET status = 'running' WHERE id = '{}'", next.id)).await;
    assert_eq!(close(&f.db, &f.registry, &next.id).await.unwrap_err(), "run_active");
    assert_eq!(close(&f.db, &f.registry, "src").await.unwrap_err(), "not_side_chat");
    assert_eq!(keep(&f.db, "src").await.unwrap_err(), "not_side_chat");
}

#[tokio::test]
async fn a_new_side_chat_is_unnamed_and_never_titled_automatically() {
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    assert_eq!(title_cols(&f.db, &side.id).await, (None, 0));
    // What a finished Claude turn (ai-title) or a transcript sync would write.
    assert!(!crate::runs::auto_title::replace(&f.db, &side.id, "AI title").await);
    assert_eq!(title_cols(&f.db, &side.id).await, (None, 0));
}

#[tokio::test]
async fn kept_a_named_side_chat_keeps_its_name() {
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    // What rename_run writes.
    set(&f.db, &format!("UPDATE runs SET title = 'Login bug', title_auto = 0 WHERE id = '{}'", side.id)).await;
    keep(&f.db, &side.id).await.unwrap();
    assert_eq!(side_cols(&f.db, &side.id).await, (None, None, Some("Login bug".into()), None));
}

#[tokio::test]
async fn kept_it_is_a_session_in_history() {
    let f = fixture(&finished()).await;
    set(&f.db, "UPDATE runs SET title = 'Refactor login' WHERE id = 'src'").await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    keep(&f.db, &side.id).await.unwrap();
    assert_eq!(side_cols(&f.db, &side.id).await, (None, None, Some("Refactor login (side chat)".into()), None));
    let listed = crate::commands::github::list_runs_inner(&f.db, "p1").await.unwrap();
    assert!(listed.iter().any(|r| r.id == side.id));
    assert!(list(&f.db, "src").await.unwrap().is_empty(), "no open side chat any more");
}

#[tokio::test]
async fn a_side_chat_is_in_no_run_list() {
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    let only_main = vec!["src".to_string()];

    let history: Vec<String> =
        crate::commands::github::list_runs_inner(&f.db, "p1").await.unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(history, only_main);
    let board: Vec<String> =
        crate::commands::flag_board::board_runs(&f.db, None).await.unwrap().into_iter().map(|b| b.run.id).collect();
    assert_eq!(board, only_main);

    set(&f.db, &format!("UPDATE runs SET unread_at = 'u' WHERE id IN ('src', '{}')", side.id)).await;
    let unread: Vec<String> =
        crate::runs::unread::list_unread(&f.db).await.unwrap().into_iter().map(|u| u.run_id).collect();
    assert_eq!(unread, only_main);
    set(&f.db, &format!("UPDATE runs SET unread_at = NULL WHERE id = '{}'", side.id)).await;
    assert!(crate::runs::unread::stamp_finished(&f.db, &side.id).await.is_none(), "a finished side turn is never unread");

    // The phone: its run list and the run it lands on, even with the side chat the latest active.
    set(&f.db, &format!("UPDATE runs SET last_activity_at = '2999-01-01' WHERE id = '{}'", side.id)).await;
    let phone: Vec<String> = crate::remote::forwarder::build_run_list(&f.db, None).await.into_iter().map(|r| r.id).collect();
    assert_eq!(phone, only_main);
    assert_eq!(crate::remote::agent::latest_run_id(&f.db).await.as_deref(), Some("src"));
}

#[tokio::test]
async fn activity_never_unarchives_a_closed_side_chat() {
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    close(&f.db, &f.registry, &side.id).await.unwrap();
    let closed = side_cols(&f.db, &side.id).await;
    let reopened = create(&f.db, &f.registry, "src").await.unwrap();

    assert!(crate::commands::run_archive::unarchive_tree(&f.db, &side.id).await.unwrap().is_empty());
    assert!(!crate::commands::run_archive::unarchive_on_activity(&f.db, &side.id).await);
    assert_eq!(side_cols(&f.db, &side.id).await, closed);
    assert_eq!(list(&f.db, "src").await.unwrap().into_iter().map(|s| s.id).collect::<Vec<_>>(), vec![reopened.id]);
}

#[test]
fn the_last_finished_turn_and_the_complete_lines() {
    // Claude: turn 2 finished, turn 3 running, a line still being written.
    let partial = "{\"type\":\"assistant\"";
    let text = format!("{}{}\n{partial}", finished(), prompt("three", 3));
    let (through, end) = completed_through(text.as_bytes()).unwrap();
    assert_eq!(through, Some(offset_of(&text, &prompt("two", 2))));
    assert_eq!(end, (text.len() - partial.len()) as u64);

    // Codex logs a bare result; a steer inside a turn starts no turn.
    let steer = json!({ "type": "user", "message": { "role": "user", "content": "use tabs" }, "steer": true });
    let codex = log(&[prompt("one", 1), init("th"), json!({ "type": "result" }), prompt("two", 2), steer, json!({ "type": "result" })]);
    assert_eq!(completed_through(codex.as_bytes()).unwrap(), (Some(offset_of(&codex, &prompt("two", 2))), codex.len() as u64));

    // A subagent's result ends no turn: nothing finished yet.
    let sub = log(&[prompt("one", 1), json!({ "type": "result", "parent_tool_use_id": "t" })]);
    assert_eq!(completed_through(sub.as_bytes()).unwrap().0, None);
    assert_eq!(completed_through(&b""[..]).unwrap(), (None, 0));
}

#[test]
fn a_turn_after_the_last_finished_one_is_open() {
    let open_of = |text: &str| log_turns(text.as_bytes()).unwrap().open;
    assert!(!open_of(&finished()));
    assert!(!open_of(""));

    // Claude: turn 3 begun, no result yet.
    let text = format!("{}{}\n{}\n", finished(), prompt("three", 3), assistant("a3", "s1"));
    let t = log_turns(text.as_bytes()).unwrap();
    assert_eq!((t.done, t.end, t.open), (Some(offset_of(&text, &prompt("two", 2))), text.len() as u64, true));

    // Codex: a prompt after the last result; a first turn with none finished.
    assert!(open_of(&log(&[prompt("one", 1), json!({ "type": "result" }), prompt("two", 2)])));
    let first = log(&[prompt("one", 1), init("s1")]);
    let t = log_turns(first.as_bytes()).unwrap();
    assert_eq!((t.done, t.open), (None, true));
}

#[tokio::test]
async fn the_tab_title_is_the_first_prompt_of_its_own_turns() {
    use std::io::Write;
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    // The main session's prompts ("one", "two") sit before `from`: not its own.
    assert_eq!(side.prompt, None);
    let mut log = std::fs::OpenOptions::new().append(true).open(f.log(&side.id)).unwrap();
    for r in [prompt("why so slow?", 3), result(), prompt("and now?", 4)] {
        writeln!(log, "{r}").unwrap();
    }
    assert_eq!(list(&f.db, "src").await.unwrap()[0].prompt.as_deref(), Some("why so slow?"));
}

#[test]
fn first_prompt_skips_steers_notes_and_reads_blocks() {
    let steer = json!({ "type": "user", "message": { "role": "user", "content": "use tabs" }, "steer": true });
    let note = json!({ "type": "user", "message": { "role": "user", "content": "a note" }, "note": "x" });
    let blocks = json!({ "type": "user", "message": { "role": "user", "content": [
        { "type": "text", "text": "a" }, { "type": "image" }, { "type": "text", "text": "b" }
    ] } });
    assert_eq!(first_prompt(log(&[steer, note, blocks, prompt("later", 2)]).as_bytes()).unwrap().as_deref(), Some("a\nb"));
    let image = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "image" }] } });
    assert_eq!(first_prompt(log(&[image]).as_bytes()).unwrap().as_deref(), Some(""));
    assert_eq!(first_prompt(log(&[init("s1"), result()]).as_bytes()).unwrap(), None);
    assert_eq!(first_prompt(&b""[..]).unwrap(), None);
    let long = "x".repeat(70_000);
    assert_eq!(first_prompt(log(&[prompt(&long, 1)]).as_bytes()).unwrap().map(|p| p.chars().count()), Some(64_000));
    // One maximum-size quote (20 000 chars, each line with its `> `) and its note: kept whole.
    let quoted = format!("{}\n\nmy note", "> a\n".repeat(10_000).trim_end());
    assert_eq!(first_prompt(log(&[prompt(&quoted, 1)]).as_bytes()).unwrap().as_deref(), Some(quoted.as_str()));
}

#[tokio::test]
async fn existing_names_the_side_chats_that_can_show_again() {
    let f = fixture(&finished()).await;
    let open = create(&f.db, &f.registry, "src").await.unwrap();
    let closed = create(&f.db, &f.registry, "src").await.unwrap();
    let kept = create(&f.db, &f.registry, "src").await.unwrap();
    close(&f.db, &f.registry, &closed.id).await.unwrap();
    keep(&f.db, &kept.id).await.unwrap();
    // Trashed with its session: a restore shows it again, so its draft stays.
    set(&f.db, "UPDATE runs SET deleted_at = 'd'").await;
    // Purged ("gone"), closed, kept as a session, or not a side chat ("src"): their drafts go.
    let ids = ["gone".to_string(), closed.id.clone(), open.id.clone(), kept.id.clone(), "src".to_string()];
    assert_eq!(existing(&f.db, &ids).await.unwrap(), vec![open.id.clone()]);
    assert!(existing(&f.db, &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn by_ids_names_open_side_chats_with_their_main_session() {
    let f = fixture(&finished()).await;
    let open = create(&f.db, &f.registry, "src").await.unwrap();
    let closed = create(&f.db, &f.registry, "src").await.unwrap();
    let kept = create(&f.db, &f.registry, "src").await.unwrap();
    let trashed = create(&f.db, &f.registry, "src").await.unwrap();
    close(&f.db, &f.registry, &closed.id).await.unwrap();
    keep(&f.db, &kept.id).await.unwrap();
    set(&f.db, &format!("UPDATE runs SET deleted_at = 'd' WHERE id = '{}'", trashed.id)).await;
    // Unknown ("gone"), closed, kept as a session, trashed, or not a side chat ("src"): absent.
    let ids = [
        "gone".to_string(),
        closed.id.clone(),
        open.id.clone(),
        kept.id.clone(),
        trashed.id.clone(),
        "src".to_string(),
    ];
    let found = by_ids(&f.db, &ids).await.unwrap();
    assert_eq!(found, vec![open.clone()]);
    assert_eq!((found[0].main_run_id.as_str(), found[0].project_id.as_str()), ("src", "p1"));
    assert!(by_ids(&f.db, &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn refs_name_open_and_closed_side_chats_not_trashed_or_kept() {
    use std::io::Write;
    let f = fixture(&finished()).await;
    let open = create(&f.db, &f.registry, "src").await.unwrap();
    let closed = create(&f.db, &f.registry, "src").await.unwrap();
    let kept = create(&f.db, &f.registry, "src").await.unwrap();
    let trashed = create(&f.db, &f.registry, "src").await.unwrap();
    let mut log = std::fs::OpenOptions::new().append(true).open(f.log(&closed.id)).unwrap();
    writeln!(log, "{}", prompt("why so slow?", 3)).unwrap();
    close(&f.db, &f.registry, &closed.id).await.unwrap();
    keep(&f.db, &kept.id).await.unwrap();
    set(&f.db, &format!("UPDATE runs SET deleted_at = 'd' WHERE id = '{}'", trashed.id)).await;
    set(&f.db, &format!("UPDATE runs SET title = 'Slow query' WHERE id = '{}'", closed.id)).await;
    let named = refs(&f.db, "src").await.unwrap();
    let why = Some("why so slow?".into());
    assert_eq!(
        named,
        vec![
            SideChatRef { id: open.id.clone(), from: open.from, prompt: None, title: None, archived: false },
            SideChatRef { id: closed.id.clone(), from: closed.from, prompt: why, title: Some("Slow query".into()), archived: true },
        ]
    );
    assert!(refs(&f.db, "gone").await.unwrap().is_empty());
}

#[tokio::test]
async fn keep_clears_the_side_flag_on_its_open_prompts() {
    use crate::runs::permission::{pending_for, take_pending, track_pending, PermissionRequestEvent};
    let f = fixture(&finished()).await;
    let side = create(&f.db, &f.registry, "src").await.unwrap();
    let other = create(&f.db, &f.registry, "src").await.unwrap();
    let not_side = "se19-not-side";
    for run_id in [side.id.as_str(), other.id.as_str(), not_side] {
        track_pending(
            PermissionRequestEvent {
                run_id: run_id.to_string(),
                request_id: "q1".to_string(),
                side_of_run_id: Some("src".to_string()),
                ..Default::default()
            },
            None,
        );
    }
    keep(&f.db, &side.id).await.unwrap();
    let flag = |run_id: &str| pending_for(run_id)[0].event.side_of_run_id.clone();
    assert_eq!(flag(&side.id), None, "the kept session's prompt is its own");
    assert_eq!(flag(&other.id).as_deref(), Some("src"), "the other tab's stays the main session's");
    // A failed keep changes no flag.
    assert_eq!(keep(&f.db, not_side).await.unwrap_err(), "not_side_chat");
    assert_eq!(flag(not_side).as_deref(), Some("src"));
    for run_id in [side.id.as_str(), other.id.as_str(), not_side] {
        assert!(take_pending(run_id, "q1").is_some());
    }
}
