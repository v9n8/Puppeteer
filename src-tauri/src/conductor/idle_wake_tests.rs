//! Tests of `idle_wake`. Every test has its own conductor and worker ids: the
//! deadlines, reads, cards and turn keys are statics shared by every test.

use super::*;
use crate::conductor::nudge_delivery::{exited, Lost};
use crate::conductor::nudge_reports::{all_read, mark_read};
use crate::conductor::wake::{prepare, Nudge, Prepared};
use crate::conductor::worker_results::{collect, NUDGE_OPENING, RECORD_TYPE};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::TurnGate;

const HOUR: Duration = Duration::from_secs(3600);
const NOW: Duration = Duration::ZERO;

/// A conductor `conductor`, row `running`; its mark falls back to its
/// `last_activity_at`, 2026-01-02.
async fn db(conductor: &str) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')")
        .execute(&db)
        .await
        .unwrap();
    add_conductor(&db, conductor).await;
    db
}

async fn add_conductor(db: &Db, conductor: &str) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, engine, status, created_at, last_activity_at)
         VALUES (?, 'p', 'session', 'claude', 'running', '2026-01-01', '2026-01-02T00:00:00Z')",
    )
    .bind(conductor)
    .execute(db)
    .await
    .unwrap();
}

/// A worker row of `conductor` (`role = 'worker'`, as `session_spawn` makes it).
async fn worker_row(db: &Db, conductor: &str, id: &str, status: &str, finished_at: Option<&str>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, engine, status, created_at, role, conductor_run_id, finished_at)
         VALUES (?, 'p', 'session', 'claude', ?, '2026-01-01', 'worker', ?, ?)",
    )
    .bind(id)
    .bind(status)
    .bind(conductor)
    .bind(finished_at)
    .execute(db)
    .await
    .unwrap();
}

fn tracked(conductor: &str) -> ConductorState {
    let cst = ConductorState::new();
    cst.register_session(conductor, "p", 3);
    cst.set_port(1);
    cst
}

/// A worker of `conductor` whose turn began at `began` and ended at `ended`,
/// its sidecar still up.
async fn idle_worker(db: &Db, registry: &RunRegistry, conductor: &str, id: &str, began: &str, ended: &str) -> Echo {
    worker_row(db, conductor, id, "running", None).await;
    crate::conductor::turn_key::turn_began_at(id, began.parse().unwrap());
    insert_live(registry, id, TurnGate { turn_ended_at: Some(ended.into()), ..Default::default() }).await
}

async fn set_busy(registry: &RunRegistry, id: &str) {
    registry.lock().await.get_mut(id).unwrap().turn_gate.busy = true;
}

/// Its next turn began at `began` and ended, idle again, at `ended`.
async fn idle_again(registry: &RunRegistry, id: &str, began: &str, ended: &str) {
    crate::conductor::turn_key::turn_began_at(id, began.parse().unwrap());
    let mut reg = registry.lock().await;
    let gate = &mut reg.get_mut(id).unwrap().turn_gate;
    gate.busy = false;
    gate.turn_ended_at = Some(ended.into());
}

async fn exits(db: &Db, registry: &RunRegistry, id: &str, status: &str, at: &str) {
    registry.lock().await.remove(id);
    sqlx::query("UPDATE runs SET status = ?, finished_at = ? WHERE id = ?").bind(status).bind(at).bind(id).execute(db).await.unwrap();
}

/// The card records naming `worker` in the live conductor's buffer.
async fn cards(registry: &RunRegistry, conductor: &str, worker: &str) -> Vec<serde_json::Value> {
    let log = registry.lock().await.get(conductor).unwrap().log_buf.clone();
    let log = log.lock().await.pending().to_owned();
    log.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == RECORD_TYPE)
        .flat_map(|v| {
            let nudge = v.get("nudge").cloned();
            v["workers"].as_array().cloned().unwrap_or_default().into_iter().map(move |w| (w, nudge.clone()))
        })
        .filter(|(w, _)| w["id"] == worker)
        .map(|(mut w, nudge)| {
            w["nudge"] = nudge.unwrap_or(serde_json::Value::Null);
            w
        })
        .collect()
}

fn held(conductor: &str) -> IdleEnd {
    IdleEnd::Held { conductor: conductor.into(), cards_in_file: false }
}

/// The conductor took the nudge `prepare` built: written, its turn begun.
async fn nudge_read(db: &Db, registry: &RunRegistry, conductor: &str, nudge: &Nudge) {
    let send = async {
        crate::conductor::nudge_delivery::prompt_written(conductor, NUDGE_OPENING);
        Ok::<(), String>(())
    };
    worker_results::deliver(registry, conductor, &nudge.results, send).await.unwrap();
    worker_results::confirm(db, conductor).await;
}

async fn send(db: &Db, registry: &RunRegistry, cst: &ConductorState, conductor: &str) -> Nudge {
    match prepare(db, registry, cst, conductor).await {
        Prepared::Send(n) => n,
        other => panic!("no nudge: {other:?}"),
    }
}

fn named(nudge: &Nudge) -> Vec<(&str, &str)> {
    named_results(&nudge.results)
}

/// AC-001/002/014: an idle end draws one `nudge:false` card and wakes no one,
/// even when every other worker of the conductor is done.
#[cfg(unix)]
#[tokio::test]
async fn an_idle_end_draws_one_card_and_wakes_no_one() {
    let db = db("c-iw01").await;
    worker_row(&db, "c-iw01", "iw01done", "done", Some("2026-01-01T12:00:00Z")).await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw01", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw01", "iw01idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw01");

    assert_eq!(idle_end(&db, &registry, &cst, "iw01idle", HOUR).await, held("c-iw01"));
    assert!(!cst.is_waking("c-iw01"), "the wake slot is not taken");
    assert!(!cst.turn_ended("c-iw01"), "no wake deferred");
    assert_eq!(exited("c-iw01"), Lost::No, "no nudge written");
    let got = cards(&registry, "c-iw01", "iw01idle").await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["nudge"], false);
    assert_eq!(got[0]["status"], "idle");
}

/// AC-003: the card does not report the turn: the next wake still names it.
#[cfg(unix)]
#[tokio::test]
async fn an_idle_turn_stays_unreported_after_its_card() {
    let db = db("c-iw02").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw02", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw02", "iw02idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw02");
    assert_eq!(idle_end(&db, &registry, &cst, "iw02idle", HOUR).await, held("c-iw02"));

    let left = collect(&db, "c-iw02", &idle::idle_turns(&registry).await).await;
    assert_eq!(named_results(&left), [("iw02idle", "idle")]);
    assert!(!all_read(&left), "no read noted for it");
}

/// AC-004 (D7): the card's status is the nudge's: `idle` for an unread turn,
/// `unfinished` for one a read found so (CO-13), which arms no deadline.
#[cfg(unix)]
#[tokio::test]
async fn an_idle_card_has_the_status_its_nudge_gives() {
    let db = db("c-iw03").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw03", Default::default()).await;
    let _a = idle_worker(&db, &registry, "c-iw03", "iw03unrd", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let _b = idle_worker(&db, &registry, "c-iw03", "iw03open", "2026-01-03T10:00:00Z", "2026-01-03T10:06:00Z").await;
    let cst = tracked("c-iw03");
    crate::conductor::nudge_reports::note_read("iw03open", "2026-01-03T10:06:00Z", true);

    for id in ["iw03unrd", "iw03open"] {
        assert_eq!(idle_end(&db, &registry, &cst, id, NOW).await, held("c-iw03"));
    }
    let mut results = collect(&db, "c-iw03", &idle::idle_turns(&registry).await).await;
    worker_results::nudge(&db, "c-iw03", &mut results).await;
    for r in &results {
        assert_eq!(cards(&registry, "c-iw03", &r.id).await[0]["status"], r.status.as_str(), "{}", r.id);
    }
    assert_eq!(named_results(&results), [("iw03unrd", "idle"), ("iw03open", "unfinished")]);
    assert_eq!(due(&db, &registry, &cst, "iw03open").await, None, "a read turn arms nothing");
    assert_eq!(due(&db, &registry, &cst, "iw03unrd").await.as_deref(), Some("c-iw03"));
}

fn named_results(results: &[WorkerResult]) -> Vec<(&str, &str)> {
    results.iter().map(|r| (r.id.as_str(), r.status.as_str())).collect()
}

/// AC-002: a conductor whose sidecar is gone gets the card in its log file.
#[cfg(unix)]
#[tokio::test]
async fn an_idle_card_of_a_conductor_not_live_goes_to_its_file() {
    let dir = std::env::temp_dir().join(format!("puppeteer-idle-card-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join(".puppeteer/runs")).unwrap();
    let conductor_log = dir.join(".puppeteer/runs/c-iw04.log");
    std::fs::write(&conductor_log, "{\"type\":\"result\"}\n").unwrap();
    let db = db("c-iw04").await;
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p'").bind(dir.to_string_lossy().to_string()).execute(&db).await.unwrap();
    let registry = crate::runs::new_registry();
    let _w = idle_worker(&db, &registry, "c-iw04", "iw04idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw04");

    let got = idle_end(&db, &registry, &cst, "iw04idle", HOUR).await;
    assert_eq!(got, IdleEnd::Held { conductor: "c-iw04".into(), cards_in_file: true });
    let log = std::fs::read_to_string(&conductor_log).unwrap();
    let records: Vec<serde_json::Value> =
        log.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|v| v["type"] == RECORD_TYPE).collect();
    assert_eq!(records.len(), 1, "{log}");
    assert_eq!(records[0]["nudge"], false);
    assert_eq!(records[0]["workers"][0]["id"], "iw04idle");
    assert!(!log.contains(NUDGE_OPENING));
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC-016: the same idle end read twice draws one card.
#[cfg(unix)]
#[tokio::test]
async fn the_same_idle_end_twice_draws_one_card() {
    let db = db("c-iw05").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw05", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw05", "iw05idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw05");
    for _ in 0..2 {
        assert_eq!(idle_end(&db, &registry, &cst, "iw05idle", HOUR).await, held("c-iw05"));
    }
    assert_eq!(cards(&registry, "c-iw05", "iw05idle").await.len(), 1);
}

/// AC-005/015/016: another worker's exit wakes the conductor; that one nudge
/// names the idle worker too, and its card is not drawn again. The timer
/// then stands down.
#[cfg(unix)]
#[tokio::test]
async fn another_wake_carries_the_idle_report_without_a_second_card() {
    let db = db("c-iw06").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw06", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw06", "iw06idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw06");
    assert_eq!(idle_end(&db, &registry, &cst, "iw06idle", NOW).await, held("c-iw06"));
    worker_row(&db, "c-iw06", "iw06exit", "done", Some("2026-01-03T11:00:00Z")).await;

    let nudge = send(&db, &registry, &cst, "c-iw06").await;
    assert_eq!(named(&nudge), [("iw06idle", "idle"), ("iw06exit", "done")]);
    assert!(nudge.text.starts_with(NUDGE_OPENING) && nudge.text.contains("- worker iw06idle (idle)"), "{}", nudge.text);
    nudge_read(&db, &registry, "c-iw06", &nudge).await;
    assert_eq!(cards(&registry, "c-iw06", "iw06idle").await.len(), 1);
    assert_eq!(cards(&registry, "c-iw06", "iw06exit").await.len(), 1);
    assert_eq!(due(&db, &registry, &cst, "iw06idle").await, None, "reported");
}

/// AC-006/021 (B1): the idle worker exits clean with no turn since: the exit
/// wakes the conductor as before, the nudge says `done`, no second card.
#[cfg(unix)]
#[tokio::test]
async fn the_idle_workers_clean_exit_carries_its_latest_report_once() {
    let db = db("c-iw07").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw07", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw07", "iw07idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw07");
    assert_eq!(idle_end(&db, &registry, &cst, "iw07idle", HOUR).await, held("c-iw07"));
    let at = crate::conductor::turn_key::exit_stamp("iw07idle", "done");
    exits(&db, &registry, "iw07idle", "done", &at).await;

    let nudge = send(&db, &registry, &cst, "c-iw07").await;
    assert_eq!(named(&nudge), [("iw07idle", "done")]);
    nudge_read(&db, &registry, "c-iw07", &nudge).await;
    assert_eq!(cards(&registry, "c-iw07", "iw07idle").await.len(), 1, "the same turn");
    assert_eq!(due(&db, &registry, &cst, "iw07idle").await, None);
}

/// AC-006/021 (CO-39): a failed exit after the idle card is a turn of its
/// own: the nudge names it and it gets its own card.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_exit_after_an_idle_card_draws_its_own_card() {
    let db = db("c-iw08").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw08", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw08", "iw08idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw08");
    assert_eq!(idle_end(&db, &registry, &cst, "iw08idle", HOUR).await, held("c-iw08"));
    let at = crate::conductor::turn_key::exit_stamp("iw08idle", "failed");
    exits(&db, &registry, "iw08idle", "failed", &at).await;

    let nudge = send(&db, &registry, &cst, "c-iw08").await;
    assert_eq!(named(&nudge), [("iw08idle", "failed")]);
    nudge_read(&db, &registry, "c-iw08", &nudge).await;
    let got = cards(&registry, "c-iw08", "iw08idle").await;
    assert_eq!(got.iter().map(|c| c["status"].as_str().unwrap()).collect::<Vec<_>>(), ["idle", "failed"]);
}

/// AC-007/010 (D4): a second idle end before the deadline draws its own card
/// and keeps the first deadline; it does not wake.
#[cfg(unix)]
#[tokio::test]
async fn a_second_idle_end_keeps_the_first_deadline() {
    let db = db("c-iw09").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw09", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw09", "iw09idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw09");
    assert_eq!(idle_end(&db, &registry, &cst, "iw09idle", HOUR).await, held("c-iw09"));
    set_busy(&registry, "iw09idle").await;
    idle_again(&registry, "iw09idle", "2026-01-03T10:10:00Z", "2026-01-03T10:15:00Z").await;

    assert_eq!(idle_end(&db, &registry, &cst, "iw09idle", NOW).await, held("c-iw09"), "not a wake");
    assert_eq!(cards(&registry, "c-iw09", "iw09idle").await.len(), 2, "one per turn");
    assert_eq!(pending("iw09idle").map(|p| p.first_end).as_deref(), Some("2026-01-03T10:05:00Z"));
    assert_eq!(due(&db, &registry, &cst, "iw09idle").await, None, "the first deadline, an hour off");
}

/// AC-008/016 (D3): the timer goes off through the wake channel; the
/// conductor is woken once, with the usual nudge and no second card.
#[cfg(unix)]
#[tokio::test]
async fn the_timer_wakes_once_while_still_idle_and_unreported() {
    let db = db("c-iw10").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw10", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw10", "iw10idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw10");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    cst.set_wake_sender(tx);

    assert_eq!(idle_end(&db, &registry, &cst, "iw10idle", Duration::from_millis(20)).await, held("c-iw10"));
    let event = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("the timer went off");
    assert!(matches!(event, Some(WakeEvent::IdleDue(ref id)) if id == "iw10idle"));
    assert_eq!(due(&db, &registry, &cst, "iw10idle").await.as_deref(), Some("c-iw10"));
    assert_eq!(due(&db, &registry, &cst, "iw10idle").await, None, "once");
    let nudge = send(&db, &registry, &cst, "c-iw10").await;
    assert!(nudge.text.starts_with(NUDGE_OPENING) && nudge.text.contains("- worker iw10idle (idle)"), "{}", nudge.text);
    nudge_read(&db, &registry, "c-iw10", &nudge).await;
    assert_eq!(cards(&registry, "c-iw10", "iw10idle").await.len(), 1);
}

/// AC-009: the delay is a constant, ten minutes; nothing goes off before it.
#[cfg(unix)]
#[tokio::test]
async fn the_safety_delay_is_ten_minutes() {
    assert_eq!(IDLE_WAKE_DELAY, Duration::from_secs(600));
    let db = db("c-iw11").await;
    let registry = crate::runs::new_registry();
    let _w = idle_worker(&db, &registry, "c-iw11", "iw11idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw11");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    cst.set_wake_sender(tx);
    idle_end(&db, &registry, &cst, "iw11idle", HOUR).await;
    tokio::task::yield_now().await;
    assert!(rx.try_recv().is_err());
    assert_eq!(due(&db, &registry, &cst, "iw11idle").await, None);
}

/// AC-011/015: a nudge naming the idle turn started (a deferred wake): the
/// timer stands down.
#[cfg(unix)]
#[tokio::test]
async fn the_timer_stands_down_once_a_nudge_named_the_turn() {
    let db = db("c-iw12").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw12", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw12", "iw12idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw12");
    idle_end(&db, &registry, &cst, "iw12idle", NOW).await;
    let nudge = send(&db, &registry, &cst, "c-iw12").await;
    assert_eq!(named(&nudge), [("iw12idle", "idle")]);
    nudge_read(&db, &registry, "c-iw12", &nudge).await;
    assert_eq!(due(&db, &registry, &cst, "iw12idle").await, None);
}

/// AC-011/023: read with `session_read` / `session_wait`, or passed by a
/// CO-10 skip's mark: the timer stands down.
#[cfg(unix)]
#[tokio::test]
async fn the_timer_stands_down_once_the_conductor_read_the_turn() {
    let db = db("c-iw13").await;
    let registry = crate::runs::new_registry();
    let _a = idle_worker(&db, &registry, "c-iw13", "iw13read", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw13");
    idle_end(&db, &registry, &cst, "iw13read", NOW).await;
    mark_read("iw13read", "2026-01-03T10:05:00Z");
    assert_eq!(due(&db, &registry, &cst, "iw13read").await, None);

    // The skip moves the mark; with the read forgotten, the mark alone stands it down.
    add_conductor(&db, "c-iw13s").await;
    let _b = idle_worker(&db, &registry, "c-iw13s", "iw13skip", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw13s");
    idle_end(&db, &registry, &cst, "iw13skip", NOW).await;
    mark_read("iw13skip", "2026-01-03T10:05:00Z");
    assert!(matches!(prepare(&db, &registry, &cst, "c-iw13s").await, Prepared::Skipped(_)));
    crate::conductor::nudge_reports::forget_read("iw13skip");
    assert_eq!(due(&db, &registry, &cst, "iw13skip").await, None);
}

/// AC-011: the worker exited or was deleted, or its conductor was: the timer
/// stands down and keeps nothing.
#[cfg(unix)]
#[tokio::test]
async fn the_timer_stands_down_when_the_worker_or_conductor_is_gone() {
    let db = db("c-iw14").await;
    let registry = crate::runs::new_registry();
    let _a = idle_worker(&db, &registry, "c-iw14", "iw14exit", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let _b = idle_worker(&db, &registry, "c-iw14", "iw14dele", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw14");
    for id in ["iw14exit", "iw14dele"] {
        idle_end(&db, &registry, &cst, id, NOW).await;
    }
    exits(&db, &registry, "iw14exit", "done", "2026-01-03T10:20:00Z").await;
    assert_eq!(due(&db, &registry, &cst, "iw14exit").await, None);
    assert!(pending("iw14exit").is_none(), "its exit reports it");
    sqlx::query("UPDATE runs SET deleted_at = '2026-01-03T10:30:00Z' WHERE id = 'iw14dele'").execute(&db).await.unwrap();
    cst.unregister_session("iw14dele");
    assert!(pending("iw14dele").is_none());
    assert_eq!(due(&db, &registry, &cst, "iw14dele").await, None);

    add_conductor(&db, "c-iw14c").await;
    let _c = idle_worker(&db, &registry, "c-iw14c", "iw14cond", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw14c");
    idle_end(&db, &registry, &cst, "iw14cond", NOW).await;
    cst.unregister_session("c-iw14c");
    assert!(pending("iw14cond").is_none());
    assert_eq!(due(&db, &registry, &cst, "iw14cond").await, None);
}

/// AC-012 (D4): the deadline passes while the worker is busy: no wake then,
/// but its next idle end wakes the conductor at once.
#[cfg(unix)]
#[tokio::test]
async fn a_deadline_passed_while_busy_wakes_at_the_next_idle_end() {
    let db = db("c-iw15").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw15", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw15", "iw15idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw15");
    idle_end(&db, &registry, &cst, "iw15idle", NOW).await;
    set_busy(&registry, "iw15idle").await;
    assert_eq!(due(&db, &registry, &cst, "iw15idle").await, None);
    assert!(pending("iw15idle").is_some(), "the deadline is kept");
    idle_again(&registry, "iw15idle", "2026-01-03T10:10:00Z", "2026-01-03T10:15:00Z").await;

    let got = idle_end(&db, &registry, &cst, "iw15idle", HOUR).await;
    assert_eq!(got, IdleEnd::Wake { conductor: "c-iw15".into(), cards_in_file: false });
    assert_eq!(cards(&registry, "c-iw15", "iw15idle").await.len(), 2);
    assert!(pending("iw15idle").is_none());
}

/// AC-013/020: a timer wake while the conductor is mid-turn is deferred like
/// any wake and goes out, once, at that turn's end.
#[cfg(unix)]
#[tokio::test]
async fn a_timer_wake_during_a_conductor_turn_waits_for_its_end() {
    let db = db("c-iw16").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw16", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw16", "iw16idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw16");
    idle_end(&db, &registry, &cst, "iw16idle", NOW).await;
    cst.turn_started("c-iw16");
    assert_eq!(due(&db, &registry, &cst, "iw16idle").await.as_deref(), Some("c-iw16"));
    assert!(matches!(prepare(&db, &registry, &cst, "c-iw16").await, Prepared::Nothing), "deferred");
    assert!(cst.turn_ended("c-iw16"), "flushed at the turn's end");
    let nudge = send(&db, &registry, &cst, "c-iw16").await;
    assert_eq!(named(&nudge), [("iw16idle", "idle")]);
    assert_eq!(due(&db, &registry, &cst, "iw16idle").await, None, "one nudge, not two");
}

/// AC-011 (D5)/015: once a nudge reported the idle turn, the worker's next
/// idle end arms a fresh deadline from that end.
#[cfg(unix)]
#[tokio::test]
async fn an_idle_end_after_its_report_arms_a_fresh_deadline() {
    let db = db("c-iw17").await;
    let registry = crate::runs::new_registry();
    let _c = insert_live(&registry, "c-iw17", Default::default()).await;
    let _w = idle_worker(&db, &registry, "c-iw17", "iw17idle", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
    let cst = tracked("c-iw17");
    idle_end(&db, &registry, &cst, "iw17idle", HOUR).await;
    let nudge = send(&db, &registry, &cst, "c-iw17").await;
    nudge_read(&db, &registry, "c-iw17", &nudge).await;
    cst.turn_ended("c-iw17");
    set_busy(&registry, "iw17idle").await;
    idle_again(&registry, "iw17idle", "2026-01-03T10:10:00Z", "2026-01-03T10:15:00Z").await;

    assert_eq!(idle_end(&db, &registry, &cst, "iw17idle", NOW).await, held("c-iw17"));
    assert_eq!(pending("iw17idle").map(|p| p.first_end).as_deref(), Some("2026-01-03T10:15:00Z"));
    assert_eq!(cards(&registry, "c-iw17", "iw17idle").await.len(), 2);
    assert_eq!(due(&db, &registry, &cst, "iw17idle").await.as_deref(), Some("c-iw17"));
}
