use super::super::session_list::{list, SessionSort, SortKey};
use super::super::filter::StorageFilter;
use super::super::tests::{ago, sql, Machine};
use super::*;
use crate::runs::stdin_writer::SidecarInput;
use crate::runs::{LogBuf, RunHandles, TurnGate};
use std::sync::Arc;

/// Done Claude sessions of `p1`: `(id, conductor)`.
async fn insert(machine: &Machine, rows: &[(&str, &str)]) {
    let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at, conductor_run_id) \
                  VALUES (?, 'p1', 'session', 'c', 'done', 'claude', ?, NULLIF(?, ''))";
    for (id, conductor) in rows {
        sql(&machine.ctx.db, insert, &[id.to_string(), ago(1), conductor.to_string()]).await;
    }
}

/// Picked ids, with the list read under no filter.
fn ids(list: &[&str]) -> SessionTarget {
    SessionTarget::Ids { ids: list.iter().map(|s| s.to_string()).collect(), filter: SessionListFilter::default() }
}

fn claude_only() -> SessionListFilter {
    SessionListFilter { storage: StorageFilter { engine: Some("claude".into()), ..Default::default() }, ..Default::default() }
}

async fn go(machine: &Machine, target: SessionTarget) -> SessionTrashOutcome {
    trash(&Mutex::new(()), &machine.ctx, &target).await.unwrap()
}

async fn trashed(machine: &Machine) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM runs WHERE deleted_at IS NOT NULL ORDER BY id").fetch_all(&machine.ctx.db).await.unwrap()
}

fn counts(outcome: &SessionTrashOutcome) -> (u64, u64, u64) {
    (outcome.moved, outcome.kept, outcome.failed)
}

#[tokio::test]
async fn picked_sessions_move_to_the_trash_and_keep_their_files() {
    let machine = Machine::new().await;
    let outcome = go(&machine, ids(&["r1"])).await;
    assert_eq!((counts(&outcome), outcome.moved_ids.as_slice()), ((1, 0, 0), ["r1".to_string()].as_slice()));
    assert_eq!(trashed(&machine).await, ["r1", "r3"]);
    // Only the row is stamped: the Trash purges the files later.
    assert!(machine.base.join("proj/.puppeteer/runs/r1.log").is_file());
    machine.close().await;
}

/// A conductor takes its workers along; a picked worker it took adds nothing.
#[tokio::test]
async fn a_conductor_moves_with_its_workers_once() {
    let machine = Machine::new().await;
    insert(&machine, &[("c", ""), ("cw1", "c"), ("cw2", "c")]).await;
    let outcome = go(&machine, ids(&["c", "cw1"])).await;
    assert_eq!(counts(&outcome), (3, 0, 0));
    let mut moved = outcome.moved_ids.clone();
    moved.sort_unstable();
    assert_eq!(moved, ["c", "cw1", "cw2"]);
    machine.close().await;
}

/// The list said it could go; pinned since, it stays.
#[tokio::test]
async fn a_session_kept_after_the_list_was_read_stays() {
    let machine = Machine::new().await;
    insert(&machine, &[("c", ""), ("cw", "c")]).await;
    let sort = SessionSort { key: SortKey::Activity, desc: true };
    let listed = list(&machine.ctx, &Default::default(), sort, 1, 50).await.unwrap();
    assert!(listed.rows.iter().all(|r| r.kept_reason.is_none()));
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id IN ('r1', 'cw')", &[]).await;
    let outcome = go(&machine, ids(&["r1", "r2", "c"])).await;
    assert_eq!(counts(&outcome), (1, 2, 0), "r2 moves; r1 is pinned, c's worker is");
    assert_eq!(trashed(&machine).await, ["r2", "r3"]);
    machine.close().await;
}

/// "Every match" is the filter's matches when the action runs. A match kept
/// then was never selectable, so it is not picked and not counted as kept.
#[tokio::test]
async fn a_filter_is_resolved_when_the_action_runs() {
    let machine = Machine::new().await;
    // Added after the list was read.
    insert(&machine, &[("late", ""), ("pin", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id = 'pin'", &[]).await;
    let outcome = go(&machine, SessionTarget::Filter { filter: claude_only() }).await;
    assert_eq!(counts(&outcome), (2, 0, 0), "the pinned match is not one the user could pick");
    assert_eq!(trashed(&machine).await, ["late", "r1", "r3"], "r2 is a Codex session");
    machine.close().await;
}

/// A session live in this app cannot move; the others still do.
#[tokio::test]
async fn an_active_session_fails_and_the_others_still_move() {
    let machine = Machine::new().await;
    let (mut child, _echo) = crate::runs::stand_in::spawn_echo().await;
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let handles = RunHandles {
        proc: None,
        pgid: None,
        child,
        stdin: input,
        session_id: Arc::new(Mutex::new(None)),
        log_buf: Arc::new(Mutex::new(LogBuf::new())),
        broker_run: None,
        ssh_access: None,
        claude_account_id: None,
        codex_account_id: None,
        turn_gate: TurnGate::default(),
        generation: 0,
    };
    machine.ctx.registry.lock().await.insert("r1".to_string(), handles);
    let outcome = go(&machine, ids(&["r1", "r2"])).await;
    assert_eq!((counts(&outcome), outcome.moved_ids.as_slice()), ((1, 0, 1), ["r2".to_string()].as_slice()));
    // Closing its input ends the stand-in.
    machine.ctx.registry.lock().await.clear();
    machine.close().await;
}

/// The confirm counts the selectable matches; the result adds up to the same.
#[tokio::test]
async fn every_match_moves_as_many_as_the_list_offered() {
    let machine = Machine::new().await;
    insert(&machine, &[("pin", ""), ("arch", ""), ("free", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id = 'pin'", &[]).await;
    sql(&machine.ctx.db, "UPDATE runs SET archived_at = 'c' WHERE id = 'arch'", &[]).await;
    let sort = SessionSort { key: SortKey::Activity, desc: true };
    let listed = list(&machine.ctx, &claude_only(), sort, 1, 50).await.unwrap();
    let outcome = go(&machine, SessionTarget::Filter { filter: claude_only() }).await;
    assert_eq!(listed.selectable_total, 2, "r1 and free");
    assert_eq!(counts(&outcome), (2, 0, 0));
    assert_eq!(outcome.moved + outcome.kept + outcome.failed, listed.selectable_total);
    machine.close().await;
}

/// A conductor whose worker the filter does not show stays, in both modes,
/// as the Storage tab keeps such a tree; the list shows it as kept (`tree`).
#[tokio::test]
async fn a_conductor_with_a_worker_outside_the_filter_stays() {
    let machine = Machine::new().await;
    insert(&machine, &[("c", ""), ("cw", "c"), ("cx", "c")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET engine = 'codex' WHERE id = 'cx'", &[]).await;
    let sort = SessionSort { key: SortKey::Activity, desc: true };
    let listed = list(&machine.ctx, &claude_only(), sort, 1, 50).await.unwrap();
    let reason = |id: &str| listed.rows.iter().find(|r| r.id == id).unwrap().kept_reason.clone();
    assert_eq!((reason("c").as_deref(), reason("cw")), (Some("tree"), None));
    assert_eq!(listed.selectable_total, 2, "r1 and cw");

    let by_ids = SessionTarget::Ids { ids: vec!["c".into()], filter: claude_only() };
    assert_eq!(counts(&go(&machine, by_ids).await), (0, 1, 0), "picked by id, its Codex worker still holds it");
    let outcome = go(&machine, SessionTarget::Filter { filter: claude_only() }).await;
    assert_eq!(counts(&outcome), (2, 0, 0));
    assert_eq!(trashed(&machine).await, ["cw", "r1", "r3"], "c and its Codex worker stay");

    // With every engine shown, the whole tree goes.
    let outcome = go(&machine, ids(&["c"])).await;
    assert_eq!(counts(&outcome), (2, 0, 0));
    assert_eq!(trashed(&machine).await, ["c", "cw", "cx", "r1", "r3"]);
    machine.close().await;
}

/// A side chat moved alone would hide from the Trash: the list leaves it out,
/// a picked one moves nothing, and it goes with its session.
#[tokio::test]
async fn a_side_chat_is_not_listed_and_moves_only_with_its_session() {
    let machine = Machine::new().await;
    insert(&machine, &[("side", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET side_of_run_id = 'r1' WHERE id = 'side'", &[]).await;
    let sort = SessionSort { key: SortKey::Activity, desc: true };
    let listed = list(&machine.ctx, &Default::default(), sort, 1, 50).await.unwrap();
    assert!(listed.rows.iter().all(|r| r.id != "side"));
    assert_eq!(counts(&go(&machine, ids(&["side"])).await), (0, 0, 1));
    assert_eq!(trashed(&machine).await, ["r3"]);
    assert_eq!(counts(&go(&machine, ids(&["r1"])).await), (2, 0, 0));
    assert_eq!(trashed(&machine).await, ["r1", "r3", "side"]);
    machine.close().await;
}

/// `trash_run_tree` refuses a session while its side chat runs: kept, not failed.
#[tokio::test]
async fn a_running_side_chat_keeps_its_session() {
    let machine = Machine::new().await;
    insert(&machine, &[("side", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET side_of_run_id = 'r1', status = 'running' WHERE id = 'side'", &[]).await;
    assert_eq!(counts(&go(&machine, ids(&["r1"])).await), (0, 1, 0));
    assert_eq!(trashed(&machine).await, ["r3"]);
    machine.close().await;
}

/// An id sent twice is one pick, whatever happens to it.
#[tokio::test]
async fn an_id_sent_twice_counts_once() {
    let machine = Machine::new().await;
    insert(&machine, &[("pin", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id = 'pin'", &[]).await;
    let outcome = go(&machine, ids(&["r1", "r1", "pin", "pin", "nope", "nope"])).await;
    assert_eq!(counts(&outcome), (1, 1, 1));
    machine.close().await;
}

#[tokio::test]
async fn a_session_no_longer_in_history_fails() {
    let machine = Machine::new().await;
    insert(&machine, &[("p2-run", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET project_id = 'p2' WHERE id = 'p2-run'", &[]).await;
    sql(&machine.ctx.db, "UPDATE projects SET deleted_at = ? WHERE id = 'p2'", &[ago(1)]).await;
    let outcome = go(&machine, ids(&["nope", "r3", "p2-run", "r2"])).await;
    assert_eq!(counts(&outcome), (1, 0, 3));
    assert_eq!(trashed(&machine).await, ["r2", "r3"]);
    machine.close().await;
}

#[tokio::test]
async fn nothing_picked_or_a_cleanup_running_is_refused() {
    let machine = Machine::new().await;
    let lock = Mutex::new(());
    assert_eq!(trash(&lock, &machine.ctx, &ids(&[])).await.err().as_deref(), Some(NO_SESSIONS));
    let _held = lock.try_lock().unwrap();
    assert_eq!(trash(&lock, &machine.ctx, &ids(&["r1"])).await.err().as_deref(), Some(BUSY));
    let bad = SessionTarget::Filter { filter: SessionListFilter { storage: StorageFilter { engine: Some("gemini".into()), ..Default::default() }, ..Default::default() } };
    assert!(trash(&Mutex::new(()), &machine.ctx, &bad).await.is_err());
    assert_eq!(trashed(&machine).await, ["r3"]);
    machine.close().await;
}

#[test]
fn the_frontend_target_shapes_parse() {
    let by_ids: SessionTarget = serde_json::from_str(r#"{"mode":"ids","ids":["a"],"filter":{"engine":"claude"}}"#).unwrap();
    assert!(matches!(&by_ids, SessionTarget::Ids { ids, filter } if ids == &["a"] && filter.storage.engine.as_deref() == Some("claude")));
    // Ids alone are refused: the server needs the filter to keep unseen workers.
    assert!(serde_json::from_str::<SessionTarget>(r#"{"mode":"ids","ids":["a"]}"#).is_err());
    let json = r#"{"mode":"filter","filter":{"engine":"codex","project_id":"p1","from":null,"to":null,"run_type":"session","search":"x"}}"#;
    let SessionTarget::Filter { filter } = serde_json::from_str(json).unwrap() else { panic!("a filter") };
    assert_eq!((filter.storage.engine.as_deref(), filter.storage.project_id.as_deref()), (Some("codex"), Some("p1")));
    assert_eq!((filter.run_type.as_deref(), filter.search.as_deref()), (Some("session"), Some("x")));
}

#[test]
fn the_phone_cannot_list_or_trash_sessions() {
    for name in ["list_storage_sessions", "trash_storage_sessions"] {
        assert!(!crate::remote::command::ALLOW_LIST.contains(&name), "{name}");
    }
}
