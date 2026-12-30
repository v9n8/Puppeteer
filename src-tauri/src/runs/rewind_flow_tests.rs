//! `preview` / `rewind` against a DB, a run log and a workspace: a rewind cuts
//! the conversation and never touches a workspace file, whatever status the
//! turn's ledger row has.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{pending, preview, rewind, RewindOutcome};
use crate::data_root::test_support::TempTree;
use crate::db::Db;
use crate::runs::RunRegistry;

struct Fixture {
    db: Db,
    registry: RunRegistry,
    dir: TempTree,
}

impl Fixture {
    fn ws(&self) -> &Path {
        self.dir.path()
    }

    fn log(&self) -> PathBuf {
        crate::data_root::get().run_log(self.ws().to_str().unwrap(), "r1")
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap()
    }

    /// Every workspace file but the run log, with its bytes, sorted.
    fn tree(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.push((path.strip_prefix(root).unwrap().to_path_buf(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(self.ws(), self.ws(), &mut out);
        out.retain(|(p, _)| !self.log().ends_with(p));
        out.sort();
        out
    }

    async fn turn_row(&self, run: &str, turn: i64, status: &str) {
        sqlx::query("INSERT INTO run_turns (run_id, turn, created_at, status) VALUES (?, ?, 'c', ?)")
            .bind(run)
            .bind(turn)
            .bind(status)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn turn_rows(&self) -> Vec<(String, i64, String)> {
        sqlx::query_as("SELECT run_id, turn, status FROM run_turns ORDER BY run_id, turn")
            .fetch_all(&self.db)
            .await
            .unwrap()
    }
}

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

fn log_of(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

/// Two turns of one engine session `s1`.
fn two_turns() -> String {
    log_of(&[prompt("one", 1), init("s1"), assistant("a1", "s1"), prompt("two", 2), init("s1"), assistant("a2", "s1")])
}

/// A stopped run `r1` of `engine` on session `session`, its project folder
/// being the workspace (`a.txt`, `gone.txt`) and holding its log.
async fn fixture(engine: &str, session: &str, log_text: &str) -> Fixture {
    let dir = TempTree::new("rewind");
    let ws = dir.path();
    std::fs::create_dir_all(ws).unwrap();
    std::fs::write(ws.join("a.txt"), "v1").unwrap();
    std::fs::write(ws.join("gone.txt"), "bye").unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    crate::commands::settings::set_setting(&db, "feature.sessions.rewind", "true").await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', ?, 'c')")
        .bind(ws.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, created_at)
         VALUES ('r1', 'p1', 'session', 'done', ?, ?, 'c')",
    )
    .bind(engine)
    .bind(session)
    .execute(&db)
    .await
    .unwrap();
    let f = Fixture { db, registry: RunRegistry::default(), dir };
    std::fs::create_dir_all(f.log().parent().unwrap()).unwrap();
    std::fs::write(f.log(), log_text).unwrap();
    f
}

/// The agent's work after the snapshot: a file changed, one created, one deleted.
fn work_after_the_snapshot(ws: &Path) {
    std::fs::write(ws.join("a.txt"), "v2").unwrap();
    std::fs::write(ws.join("new.txt"), "fresh").unwrap();
    std::fs::remove_file(ws.join("gone.txt")).unwrap();
}

/// The log kept up to the turn-2 prompt, then the pending engine cut.
fn assert_cut_at_turn_2(f: &Fixture) -> super::EngineCut {
    let text = f.log_text();
    let kept = log_of(&[prompt("one", 1), init("s1"), assistant("a1", "s1")]);
    assert!(text.starts_with(&kept), "{text}");
    let rest: Vec<String> = text[kept.len()..].lines().map(str::to_string).collect();
    assert_eq!(rest.len(), 1, "one marker after the cut: {text}");
    assert!(rest[0].contains("\"_puppeteer_rewind\""), "{text}");
    pending(&rest).expect("the marker is pending")
}

async fn rewind_engine(engine: &str) -> super::EngineCut {
    let f = fixture(engine, "s1", &two_turns()).await;
    f.turn_row("r1", 1, "ok").await;
    f.turn_row("r1", 2, "ok").await;
    work_after_the_snapshot(f.ws());
    let (before, rows) = (f.tree(), f.turn_rows().await);
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert!(p.conversation);
    let outcome = rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.unwrap();
    assert!(matches!(outcome, RewindOutcome { conversation: true }));
    assert_eq!(f.tree(), before, "no workspace file written, created or deleted");
    assert_eq!(std::fs::read(f.ws().join("a.txt")).unwrap(), b"v2");
    assert_eq!(f.turn_rows().await, rows);
    assert_cut_at_turn_2(&f)
}

#[tokio::test]
async fn a_claude_rewind_cuts_the_log_and_leaves_every_file_alone() {
    let cut = rewind_engine("claude").await;
    assert_eq!(cut.resume_at.as_deref(), Some("a1"));
    assert!(!cut.fresh);
}

#[tokio::test]
async fn a_codex_rewind_cuts_the_log_and_leaves_every_file_alone() {
    let cut = rewind_engine("codex").await;
    assert_eq!((cut.resume_at, cut.drop_turns, cut.fresh), (None, 1, false));
}

#[tokio::test]
async fn a_turn_whose_snapshot_is_pruned_skipped_or_missing_still_rewinds() {
    for row in [Some("pruned"), Some("skipped"), None] {
        let f = fixture("claude", "s1", &two_turns()).await;
        if let Some(status) = row {
            f.turn_row("r1", 2, status).await;
        }
        let before = f.tree();
        let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap_or_else(|e| panic!("{row:?}: {e}"));
        assert!(p.conversation, "{row:?}");
        rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.unwrap_or_else(|e| panic!("{row:?}: {e}"));
        assert_eq!(f.tree(), before);
        assert_cut_at_turn_2(&f);
    }
}

#[tokio::test]
async fn a_rewind_the_conversation_cannot_follow_is_refused_and_changes_nothing() {
    // Turn 1 is followed by another engine session (`s1`, then `s2`).
    let changed = log_of(&[prompt("one", 1), init("s1"), assistant("a1", "s1"), prompt("two", 2), init("s2"), assistant("b1", "s2")]);
    let cases = [("shell", "s1", two_turns(), 2, "engine"), ("claude", "s2", changed, 1, "session_changed"), ("claude", "s1", two_turns(), 9, "not_in_log")];
    for (engine, session, text, turn, reason) in cases {
        let f = fixture(engine, session, &text).await;
        f.turn_row("r1", turn, "ok").await;
        work_after_the_snapshot(f.ws());
        let before = f.tree();
        let p = preview(&f.db, &f.registry, "r1", turn).await.unwrap();
        assert_eq!((p.conversation, p.conversation_reason), (false, Some(reason)));
        let e = rewind(&f.db, &f.registry, "r1", turn, &p.fingerprint).await.err().unwrap_or_default();
        assert!(e.starts_with("cannot_rewind"), "{reason}: {e}");
        assert_eq!(f.log_text(), text, "{reason}: log unchanged");
        assert_eq!(f.tree(), before, "{reason}: no file touched");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn another_session_running_in_the_folder_does_not_block() {
    let mut f = fixture("claude", "s1", &two_turns()).await;
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('b', 'p1', 'session', 'running', 'c')")
        .execute(&f.db)
        .await
        .unwrap();
    f.turn_row("r1", 2, "ok").await;
    f.turn_row("b", 1, "ok").await;
    f.registry = running("b").await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.unwrap();
    assert_cut_at_turn_2(&f);
}

#[tokio::test]
async fn the_rewound_run_itself_active_is_refused() {
    let f = fixture("claude", "s1", &two_turns()).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    let _resuming = crate::runs::claim::take(&f.registry, "r1").await.unwrap();
    assert_eq!(rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().as_deref(), Some("run_active"));
    assert_eq!(f.log_text(), two_turns());
}

#[tokio::test]
async fn a_prompt_appended_after_the_preview_is_refused() {
    let f = fixture("claude", "s1", &two_turns()).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    let appended = format!("{}{}\n", two_turns(), prompt("three", 3));
    std::fs::write(f.log(), &appended).unwrap();
    assert_eq!(rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().as_deref(), Some("log_changed"));
    assert_eq!(f.log_text(), appended);
}

#[tokio::test]
async fn the_preview_is_the_conversation_only_and_its_fingerprint_is_stable() {
    let f = fixture("claude", "s1", &two_turns()).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!(preview(&f.db, &f.registry, "r1", 2).await.unwrap().fingerprint, p.fingerprint);
    std::fs::write(f.ws().join("a.txt"), "edited").unwrap();
    assert_eq!(preview(&f.db, &f.registry, "r1", 2).await.unwrap().fingerprint, p.fingerprint);
    let v = serde_json::to_value(&p).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["conversation", "conversation_reason", "fingerprint", "fresh", "turn"]);
}

/// Run `r1` after a live turn whose running total cost `cost`: one ledger row and its baseline.
async fn usage_recorded(f: &Fixture, cost: f64) {
    use crate::runs::model_usage as mu;
    let meta = mu::RowMeta { run_id: "r1", project_id: "p1", project_name: "a", engine: "claude", created_at: "c", deleted_run: false };
    let base = mu::Baseline { usage: opus(cost), carries_over: true };
    let turn = mu::LiveTurn::Usage(opus(cost));
    mu::commit_live_turn(&f.db, &meta, Some(&turn), &json!({}), None, &base).await.unwrap();
}

fn opus(cost: f64) -> crate::runs::model_usage::ModelUsage {
    [("opus".to_string(), crate::runs::model_usage::Usage { cost, ..Default::default() })].into()
}

async fn next_turn_cost(f: &Fixture, total: f64) -> f64 {
    use crate::runs::model_usage as mu;
    let turn = mu::live_turn_usage(&f.db, "r1", &opus(total), Some("2.1.288"), 0).await;
    let Some(mu::LiveTurn::Usage(pm)) = turn else { panic!("differenced, not the legacy path: {turn:?}") };
    pm["opus"].cost
}

/// The CLI goes on from the session's last running totals after a cut in the
/// same session (seen in real logs), so the baseline stays as it was.
#[tokio::test]
async fn a_claude_rewind_in_the_session_keeps_the_usage_baseline() {
    let f = fixture("claude", "s1", &two_turns()).await;
    usage_recorded(&f, 6.0).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.unwrap();
    assert!((next_turn_cost(&f, 6.5).await - 0.5).abs() < 1e-9);
}

/// A cut before the first kept prompt starts a new session: its totals start
/// at zero, so its first turn is all new even when it costs more than the old total.
#[tokio::test]
async fn a_claude_rewind_to_a_new_session_starts_a_fresh_usage_total() {
    let f = fixture("claude", "s1", &two_turns()).await;
    usage_recorded(&f, 6.0).await;
    let p = preview(&f.db, &f.registry, "r1", 1).await.unwrap();
    rewind(&f.db, &f.registry, "r1", 1, &p.fingerprint).await.unwrap();
    assert!((next_turn_cost(&f, 7.0).await - 7.0).abs() < 1e-9);
}

/// A registry where `run_id` runs, its "sidecar" being `cat`.
#[cfg(unix)]
async fn running(run_id: &str) -> RunRegistry {
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{RunHandles, TurnGate};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let mut child = tokio::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let registry = crate::runs::new_registry();
    registry.lock().await.insert(
        run_id.to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: input,
            session_id: Arc::new(Mutex::new(None)),
            log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: None,
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );
    registry
}
