use super::*;
use crate::remote::bus::{RemoteBus, RemoteRunEvent};
use crate::remote::forwarder::{forward_loop, ForwardScope};
use crate::remote::outbound::{self, OutboundRx};
use crate::remote::protocol::{Envelope, StreamPayload};
use remote_e2e::SessionV2;
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(5);
const RUNS: Due = Due { runs: true, projects: false, models: false };
const LISTS: Due = Due { runs: true, projects: true, models: false };
const MODELS: Due = Due { runs: false, projects: false, models: true };

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A lookup that counts its calls and answers `answer`.
fn counting(
    calls: &AtomicUsize,
    answer: Result<Option<String>, sqlx::Error>,
) -> impl std::future::Future<Output = Result<Option<String>, sqlx::Error>> + '_ {
    calls.fetch_add(1, SeqCst);
    std::future::ready(answer)
}

#[tokio::test]
async fn a_run_is_looked_up_once_until_the_lists_change() {
    let calls = AtomicUsize::new(0);
    let mut cache = SideCache::default();
    for _ in 0..1000 {
        assert!(!cache.is_side_with("r1", || counting(&calls, Ok(None))).await);
    }
    assert_eq!(calls.load(SeqCst), 1);
    assert!(cache.is_side_with("side", || counting(&calls, Ok(Some("r1".into())))).await);
    assert!(cache.is_side_with("side", || counting(&calls, Ok(None))).await, "the cached answer");
    assert_eq!(calls.load(SeqCst), 2, "another run is asked once");
    cache.clear();
    assert!(!cache.is_side_with("r1", || counting(&calls, Ok(None))).await);
    assert_eq!(calls.load(SeqCst), 3, "asked again after clear");
}

#[tokio::test]
async fn a_failed_lookup_blocks_the_signal_and_is_asked_again() {
    let calls = AtomicUsize::new(0);
    let mut cache = SideCache::default();
    assert!(cache.is_side_with("r1", || counting(&calls, Err(sqlx::Error::RowNotFound))).await);
    assert!(cache.is_side_with("r1", || counting(&calls, Err(sqlx::Error::RowNotFound))).await);
    assert_eq!(calls.load(SeqCst), 2, "an error is not cached");
    // Nor is a `true` left behind: the next good answer counts.
    assert!(!cache.is_side_with("r1", || counting(&calls, Ok(None))).await);
    assert_eq!(calls.load(SeqCst), 3);
}

/// One connection holds the whole DB; no liveness ping that an aborted task
/// could cancel (as in `log_replay_tests`). Runs `main`, `side` (side of `main`)
/// and `other` in project `p1`.
async fn memory_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES
         ('main', 'p1', 'session', 'done', 'claude', 'c'), ('other', 'p1', 'session', 'done', 'claude', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id)
         VALUES ('side', 'p1', 'session', 'running', 'claude', 'c', 'main')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

#[tokio::test]
async fn a_kept_side_chat_reads_as_a_session_after_clear() {
    let db = memory_db().await;
    let mut cache = SideCache::default();
    assert!(cache.is_side(&db, "side").await);
    assert!(!cache.is_side(&db, "main").await);
    crate::runs::side_chat::keep(&db, "side").await.unwrap();
    assert!(cache.is_side(&db, "side").await, "cached until the lists change");
    cache.clear();
    assert!(!cache.is_side(&db, "side").await);
}

/// A `send` that records each round's `Due` and reports the room open.
fn recorder(rounds: &Arc<Mutex<Vec<Due>>>) -> impl FnMut(Due) -> std::future::Ready<bool> {
    let rounds = rounds.clone();
    move |due| {
        rounds.lock().unwrap().push(due);
        std::future::ready(true)
    }
}

#[tokio::test(start_paused = true)]
async fn marks_in_one_window_send_one_round() {
    let dirty = Arc::new(Dirty::default());
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let task = tokio::spawn(refresh_loop(dirty.clone(), LIST_REFRESH_WINDOW, recorder(&rounds)));
    for _ in 0..5 {
        dirty.mark(RUNS);
    }
    sleep(LIST_REFRESH_WINDOW + ms(1)).await;
    assert_eq!(*rounds.lock().unwrap(), [RUNS]);

    dirty.mark(RUNS);
    sleep(LIST_REFRESH_WINDOW + ms(1)).await;
    assert_eq!(*rounds.lock().unwrap(), [RUNS, RUNS], "a mark after the window is its own round");

    // Mixed marks in one window: one round with each list once.
    dirty.mark(MODELS);
    dirty.mark(RUNS);
    dirty.mark(LISTS);
    sleep(LIST_REFRESH_WINDOW + ms(1)).await;
    let all = Due { runs: true, projects: true, models: true };
    assert_eq!(*rounds.lock().unwrap(), [RUNS, RUNS, all]);

    // A wake whose marks a round already took sends nothing.
    sleep(LIST_REFRESH_WINDOW * 5).await;
    assert_eq!(rounds.lock().unwrap().len(), 3, "no empty round");
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_mark_during_a_round_is_sent_in_the_next() {
    let dirty = Arc::new(Dirty::default());
    let rounds = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new(Notify::new());
    let send = {
        let (rounds, gate) = (rounds.clone(), gate.clone());
        move |due| {
            rounds.lock().unwrap().push(due);
            let gate = gate.clone();
            async move {
                gate.notified().await;
                true
            }
        }
    };
    let task = tokio::spawn(refresh_loop(dirty.clone(), LIST_REFRESH_WINDOW, send));
    dirty.mark(RUNS);
    sleep(LIST_REFRESH_WINDOW + ms(1)).await;
    assert_eq!(*rounds.lock().unwrap(), [RUNS], "the round is sending");
    dirty.mark(MODELS);
    sleep(LIST_REFRESH_WINDOW * 3).await;
    assert_eq!(*rounds.lock().unwrap(), [RUNS], "no second round while the first sends");
    gate.notify_one();
    sleep(LIST_REFRESH_WINDOW + ms(1)).await;
    assert_eq!(*rounds.lock().unwrap(), [RUNS, MODELS], "the mark was not lost");
    task.abort();
}

/// A refresher on `db` whose frames go to the returned receiver.
fn refresher(db: &Db, only_run_id: Option<&str>) -> (ListRefresher, OutboundRx, SessionV2) {
    let (session, ctrl) = RoomSession::test_pair();
    let (tx, rx) = outbound::channel();
    let lists = ListRefresher::start(
        session,
        "rm_1".into(),
        tx,
        Arc::new(SeqCounter::default()),
        db.clone(),
        only_run_id,
    );
    (lists, rx, ctrl)
}

fn open(ctrl: &SessionV2, env: Envelope) -> StreamPayload {
    serde_json::from_slice(&ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap()
}

fn run_ids(payload: StreamPayload) -> Vec<String> {
    match payload {
        StreamPayload::RunList { runs } => runs.into_iter().map(|r| r.id).collect(),
        other => panic!("expected run_list, got {other:?}"),
    }
}

#[tokio::test]
async fn a_closed_room_ends_the_refresher() {
    // A `send` that finds the room gone ends the loop.
    let dirty = Arc::new(Dirty::default());
    let task = tokio::spawn(refresh_loop(dirty.clone(), ms(1), |_| std::future::ready(false)));
    dirty.mark(RUNS);
    timeout(WAIT, task).await.expect("ends after one round").unwrap();

    // The production `send` sees a closed outbound channel.
    let db = memory_db().await;
    let (lists, rx, _ctrl) = refresher(&db, None);
    drop(rx);
    let handle = lists.abort_handle();
    lists.run_ended();
    timeout(WAIT, async {
        while !handle.is_finished() {
            sleep(ms(10)).await;
        }
    })
    .await
    .expect("the task ends once the room is gone");

    // Dropped mid-window (the forward loop ended): no frame, task gone.
    let (lists, mut rx, _ctrl) = refresher(&db, None);
    let handle = lists.abort_handle();
    lists.run_ended();
    // Let the task take the mark and start its window.
    tokio::task::yield_now().await;
    drop(lists);
    sleep(LIST_REFRESH_WINDOW * 3).await;
    assert!(handle.is_finished());
    assert!(rx.try_recv().is_err(), "no frame after the drop");
}

#[tokio::test]
async fn a_legacy_controller_gets_only_its_run_from_the_refresher() {
    let db = memory_db().await;
    let (lists, mut rx, ctrl) = refresher(&db, Some("main"));
    lists.run_ended();
    let env = timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(run_ids(open(&ctrl, env)), ["main"]);
}

fn multi_run_scope() -> ForwardScope {
    ForwardScope {
        subscriptions: Arc::new(tokio::sync::Mutex::new(Default::default())),
        initial_run_id: "main".to_string(),
        multi_run: true,
        batch_output: false,
        registry: crate::runs::new_registry(),
    }
}

/// A multi-run forward loop on `db`, subscribed before this returns.
async fn running_loop(db: &Db) -> (RemoteBus, OutboundRx, SessionV2, JoinHandle<()>) {
    let (session, ctrl) = RoomSession::test_pair();
    let bus = RemoteBus::new();
    let (tx, rx) = outbound::channel();
    let task = tokio::spawn(forward_loop(
        bus.clone(),
        session,
        "rm_1".into(),
        tx,
        Arc::new(SeqCounter::default()),
        db.clone(),
        multi_run_scope(),
    ));
    timeout(WAIT, async {
        while bus.receivers() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the loop subscribes");
    (bus, rx, ctrl, task)
}

fn done(run_id: &str) -> RemoteRunEvent {
    RemoteRunEvent::Done { run_id: run_id.into(), status: "done".into(), worker: false, end_reason: None }
}

#[tokio::test]
async fn five_dones_in_a_burst_send_one_run_list() {
    let db = memory_db().await;
    let (bus, mut rx, ctrl, task) = running_loop(&db).await;
    for _ in 0..5 {
        bus.publish(done("main"));
    }
    let mut kinds = Vec::new();
    while let Ok(env) = timeout(ms(500), rx.recv()).await {
        kinds.push(match open(&ctrl, env.unwrap()) {
            StreamPayload::Done { run_id, .. } => format!("done:{run_id}"),
            StreamPayload::RunList { .. } => "run_list".to_string(),
            other => panic!("unexpected {other:?}"),
        });
    }
    let mut expected = vec!["done:main".to_string(); 5];
    expected.push("run_list".to_string());
    assert_eq!(kinds, expected, "the run list follows the Dones, once");
    task.abort();
}

/// The run of the next `Done` frame, skipping the refresher's lists and a
/// lag's `stream_gap` notice.
async fn next_done(rx: &mut OutboundRx, ctrl: &SessionV2) -> String {
    loop {
        let env = timeout(WAIT, rx.recv()).await.expect("a frame in time").unwrap();
        match open(ctrl, env) {
            StreamPayload::Done { run_id, .. } => return run_id,
            StreamPayload::RunList { .. } | StreamPayload::ProjectList { .. } | StreamPayload::Notice { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_loop_reads_a_kept_side_chat_again_after_lists_changed() {
    let db = memory_db().await;
    let (bus, mut rx, ctrl, task) = running_loop(&db).await;
    // `other`'s Done is the fence: `side`'s, published first, was dropped.
    bus.publish(done("side"));
    bus.publish(done("other"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "other");
    crate::runs::side_chat::keep(&db, "side").await.unwrap();
    bus.publish(done("side"));
    bus.publish(done("other"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "other", "still cached as a side chat");
    // `side_chat_keep` announces the change with ListsChanged.
    bus.publish(RemoteRunEvent::ListsChanged);
    bus.publish(done("side"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "side");
    task.abort();
}

#[tokio::test]
async fn a_lag_reads_a_kept_side_chat_again() {
    let db = memory_db().await;
    let (bus, mut rx, ctrl, task) = running_loop(&db).await;
    bus.publish(done("side"));
    bus.publish(done("other"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "other", "`side` is cached as a side chat");
    crate::runs::side_chat::keep(&db, "side").await.unwrap();
    // Its ListsChanged is lost: more events than the bus ring holds (1024),
    // with no await between them for the loop to read, make it lag.
    bus.publish(RemoteRunEvent::ListsChanged);
    for i in 0..1100 {
        bus.publish(RemoteRunEvent::Output { run_id: "r_closed".into(), line: format!("line {i}"), is_stderr: false });
    }
    bus.publish(done("side"));
    bus.publish(done("other"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "side");
    task.abort();
}

/// The point of the task: a busy DB holds up the lists, not the loop.
#[tokio::test]
async fn a_held_db_delays_the_run_list_not_the_dones() {
    let db = memory_db().await;
    let (bus, mut rx, ctrl, task) = running_loop(&db).await;
    // `main`'s side-chat answer is cached, and its run list is out.
    bus.publish(done("main"));
    assert_eq!(next_done(&mut rx, &ctrl).await, "main");
    let env = timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(run_ids(open(&ctrl, env)).len(), 2);

    let conn = db.acquire().await.unwrap();
    for _ in 0..3 {
        bus.publish(done("main"));
    }
    for _ in 0..3 {
        let env = timeout(ms(500), rx.recv()).await.expect("a Done while the DB is held").unwrap();
        assert!(matches!(open(&ctrl, env), StreamPayload::Done { .. }));
    }
    assert!(timeout(LIST_REFRESH_WINDOW * 3, rx.recv()).await.is_err(), "no run list while the DB is held");
    drop(conn);
    let env = timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(run_ids(open(&ctrl, env)).len(), 2, "the run list once the DB is free");
    assert!(timeout(LIST_REFRESH_WINDOW * 3, rx.recv()).await.is_err(), "one run list");
    task.abort();
}

#[tokio::test]
async fn changed_model_options_reach_the_controller() {
    let db = memory_db().await;
    let (bus, mut rx, ctrl, task) = running_loop(&db).await;
    bus.publish(RemoteRunEvent::ModelOptionsChanged);
    let env = timeout(WAIT, rx.recv()).await.expect("a frame in time").unwrap();
    assert!(matches!(open(&ctrl, env), StreamPayload::EngineModelOptions { .. }));
    task.abort();
}
