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

fn ids(list: &[&str]) -> SessionTarget {
    SessionTarget::Ids { ids: list.iter().map(|s| s.to_string()).collect() }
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

/// "Every match" is the filter's matches when the action runs, kept ones held.
#[tokio::test]
async fn a_filter_is_resolved_when_the_action_runs() {
    let machine = Machine::new().await;
    let claude = SessionListFilter { storage: StorageFilter { engine: Some("claude".into()), ..Default::default() }, ..Default::default() };
    // Added after the list was read.
    insert(&machine, &[("late", ""), ("pin", "")]).await;
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id = 'pin'", &[]).await;
    let outcome = go(&machine, SessionTarget::Filter { filter: claude }).await;
    assert_eq!(counts(&outcome), (2, 1, 0));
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
    let by_ids: SessionTarget = serde_json::from_str(r#"{"mode":"ids","ids":["a"]}"#).unwrap();
    assert!(matches!(by_ids, SessionTarget::Ids { ids } if ids == ["a"]));
    let json = r#"{"mode":"filter","filter":{"engine":"codex","project_id":"p1","from":null,"to":null,"run_type":"session","search":"x"}}"#;
    let SessionTarget::Filter { filter } = serde_json::from_str(json).unwrap() else { panic!("a filter") };
    assert_eq!((filter.storage.engine.as_deref(), filter.storage.project_id.as_deref()), (Some("codex"), Some("p1")));
    assert_eq!((filter.run_type.as_deref(), filter.search.as_deref()), (Some("session"), Some("x")));
}

#[test]
fn a_remote_controller_cannot_list_or_trash_sessions() {
    use crate::remote::guard::{is_local_only_command, refuses_invoke};
    for name in ["list_storage_sessions", "trash_storage_sessions"] {
        assert!(is_local_only_command(name), "{name}");
        assert!(refuses_invoke(crate::remote::ipc::BRIDGE_LABEL, name), "{name}");
        assert!(!refuses_invoke("main", name), "{name}");
    }
}
