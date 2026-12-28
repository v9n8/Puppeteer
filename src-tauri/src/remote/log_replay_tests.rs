use super::*;
use crate::data_root::test_support::TempTree;
use crate::remote::bus::{RemoteBus, RemoteRunEvent};
use crate::remote::forwarder::{forward_loop, replay_history, run_log_path};
use crate::remote::outbound::{OutboundRx, OUTBOUND_HIGH_WATER};
use crate::remote::protocol::{Envelope, FrameType, StreamPayload};
use crate::runs::RunRegistry;
use remote_e2e::SessionV2;
use std::time::Duration;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn the_coalescer_fires_once_per_gap_and_always_the_last_change() {
    let t = Instant::now();
    let mut co = Coalescer::default();
    assert_eq!(co.deadline(), None);
    co.note("r".into(), t);
    assert_eq!(co.deadline(), Some(t + SETTLE));
    assert!(co.take(t + ms(299)).is_empty(), "not before the settle");
    assert_eq!(co.take(t + SETTLE), ["r"]);
    co.fired(t + SETTLE);
    assert_eq!(co.deadline(), None, "nothing left");

    // Changes of two runs inside the gap: one fire with both, at the gap's end.
    let fired = t + SETTLE;
    for i in 1..=5 {
        co.note(if i % 2 == 0 { "s" } else { "r" }.into(), fired + ms(300 * i));
    }
    assert_eq!(co.deadline(), Some(fired + MIN_GAP));
    assert!(co.take(fired + MIN_GAP - ms(1)).is_empty());
    assert_eq!(co.take(fired + MIN_GAP), ["r", "s"]);
    co.fired(fired + MIN_GAP);

    // A change right after a fire waits for the gap; one long after only settles.
    let fired = fired + MIN_GAP;
    co.note("r".into(), fired + ms(1));
    assert_eq!(co.deadline(), Some(fired + MIN_GAP));
    assert_eq!(co.take(fired + MIN_GAP), ["r"]);
    co.fired(fired + MIN_GAP);
    let later = fired + MIN_GAP * 5;
    co.note("r".into(), later);
    assert_eq!(co.deadline(), Some(later + SETTLE));

    // Whenever a change comes, it fires at most MIN_GAP after it.
    let mut co = Coalescer::default();
    let mut now = t;
    for step in 0..40 {
        now += ms(97 * (step % 7));
        co.note("r".into(), now);
        let at = co.deadline().unwrap();
        assert!(at <= now + MIN_GAP, "step {step}");
        if step % 3 == 0 {
            assert_eq!(co.take(at), ["r"]);
            co.fired(at);
            now = at;
        }
    }
}

#[test]
fn the_gap_counts_from_the_end_of_a_slow_fire_and_a_change_keeps_its_own_time() {
    let t = Instant::now();
    let mut co = Coalescer::default();
    co.note("r".into(), t);
    assert_eq!(co.take(t + SETTLE), ["r"]);
    // A slow fire (waits on another replay, big log) ends 1.5 s later; a change
    // announced meanwhile reaches the worker after it.
    let end = t + SETTLE + ms(1500);
    co.fired(end);
    co.note("r".into(), t + SETTLE + ms(100));
    assert_eq!(co.deadline(), Some(end + MIN_GAP), "a full gap after the last frame");

    // A change counts from its announce, even if it arrives late.
    let mut co = Coalescer::default();
    co.note("s".into(), t + ms(200));
    co.note("s".into(), t);
    assert_eq!(co.deadline(), Some(t + SETTLE));
}

#[test]
fn a_deferred_fire_keeps_its_runs_for_the_next_gap() {
    let t = Instant::now();
    let mut co = Coalescer::default();
    co.note("r".into(), t);
    let runs = co.take(t + SETTLE);
    co.defer(runs, t + SETTLE);
    assert_eq!(co.deadline(), Some(t + SETTLE + MIN_GAP));
    assert!(co.take(t + SETTLE + MIN_GAP - ms(1)).is_empty());
    assert_eq!(co.take(t + SETTLE + MIN_GAP), ["r"]);
}

fn changed(run_id: &str) -> RemoteRunEvent {
    RemoteRunEvent::LogChanged { run_id: run_id.to_string() }
}

/// A forward loop on an in-memory DB, its project in a temp dir.
struct Fx {
    db: Db,
    project: TempTree,
    bus: RemoteBus,
    rx: OutboundRx,
    ctrl: SessionV2,
    /// The test's own sender (fills the queue); dropped to let the channel close.
    fill: Option<OutboundTx>,
    task: JoinHandle<()>,
    registry: RunRegistry,
}

/// `runs`: (id, engine, side_of_run_id). `open`: the Controller's open runs.
async fn fixture(multi_run: bool, open: &[&str], runs: &[(&str, &str, Option<&str>)]) -> Fx {
    let project = TempTree::new("log-replay");
    std::fs::create_dir_all(project.path()).unwrap();
    // One connection holds the whole DB: no liveness ping that an aborted task
    // could cancel and so drop it (as in `slack_threads` tests' `memory_db`).
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'fixture', ?, 'c')")
        .bind(project.path().to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    for (i, (id, engine, side_of)) in runs.iter().enumerate() {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id) \
             VALUES (?, 'p1', 'session', 'done', ?, ?, ?)",
        )
        .bind(id)
        .bind(engine)
        .bind(i.to_string())
        .bind(side_of)
        .execute(&db)
        .await
        .unwrap();
    }
    let (session, ctrl) = RoomSession::test_pair();
    let bus = RemoteBus::new();
    let (tx, rx) = crate::remote::outbound::channel();
    let registry = crate::runs::new_registry();
    let scope = ForwardScope {
        subscriptions: Arc::new(tokio::sync::Mutex::new(open.iter().map(|s| s.to_string()).collect())),
        initial_run_id: "r_linked".to_string(),
        multi_run,
        batch_output: false,
        registry: registry.clone(),
    };
    let task = tokio::spawn(forward_loop(
        bus.clone(),
        session,
        "rm_1".to_string(),
        tx.clone(),
        Arc::new(SeqCounter::default()),
        db.clone(),
        scope,
    ));
    let fx = Fx { db, project, bus, rx, ctrl, fill: Some(tx), task, registry };
    // Subscribed (worker started) before anything is published.
    timeout(WAIT, async {
        while fx.bus.receivers() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the loop subscribes");
    fx
}

impl Fx {
    fn write_log(&self, run_id: &str, lines: &[String]) {
        let path = run_log_path(&self.project.path().to_string_lossy(), run_id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    }

    fn open(&self, env: Envelope) -> StreamPayload {
        serde_json::from_slice(&self.ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap()
    }

    async fn next(&mut self) -> StreamPayload {
        let env = timeout(WAIT, self.rx.recv()).await.expect("a frame in time").expect("channel open");
        self.open(env)
    }

    /// One whole replay of `run_id`: its lines, up to the `done` batch.
    async fn history(&mut self, run_id: &str) -> Vec<String> {
        let mut got = Vec::new();
        loop {
            match self.next().await {
                StreamPayload::History { run_id: r, lines, done } => {
                    assert_eq!(r, run_id);
                    got.extend(lines);
                    if done {
                        return got;
                    }
                }
                other => panic!("expected history of {run_id}, got {other:?}"),
            }
        }
    }

    /// [`Self::history`], once the loop's other frames (a `Done`'s done,
    /// usage, list) are skipped.
    async fn history_after_others(&mut self, run_id: &str) -> Vec<String> {
        loop {
            if let StreamPayload::History { run_id: r, mut lines, done } = self.next().await {
                assert_eq!(r, run_id);
                if !done {
                    lines.extend(self.history(run_id).await);
                }
                return lines;
            }
        }
    }

    /// No history arrives within `window` (other frames may).
    async fn no_history_for(&mut self, window: Duration) {
        while let Ok(env) = timeout(window, self.rx.recv()).await {
            let payload = self.open(env.expect("channel open"));
            assert!(!matches!(payload, StreamPayload::History { .. }), "unexpected {payload:?}");
        }
    }

    /// Registers `run_id` as live, its buffer holding `unwritten` (a line not
    /// flushed to the file yet). Returns the buffer.
    #[cfg(unix)]
    async fn register_live(&self, run_id: &str, unwritten: &str) -> Arc<tokio::sync::Mutex<crate::runs::LogBuf>> {
        use crate::runs::{LogBuf, RunHandles, TurnGate};
        let mut buf = LogBuf::new();
        buf.push_str(&format!("{unwritten}\n"));
        let log_buf = Arc::new(tokio::sync::Mutex::new(buf));
        let child = tokio::process::Command::new("sleep").arg("30").kill_on_drop(true).spawn().unwrap();
        self.registry.lock().await.insert(
            run_id.into(),
            RunHandles {
                proc: None, pgid: None, child, stdin: None, broker_run: None, ssh_access: None,
                session_id: Arc::new(tokio::sync::Mutex::new(None)),
                log_buf: log_buf.clone(),
                claude_account_id: None, codex_account_id: None, turn_gate: TurnGate::default(), generation: 0,
            },
        );
        log_buf
    }

    async fn run_list(&mut self) -> Vec<String> {
        match self.next().await {
            StreamPayload::RunList { runs } => runs.into_iter().map(|r| r.id).collect(),
            other => panic!("expected run_list, got {other:?}"),
        }
    }
}

fn claude_log(turns: usize) -> Vec<String> {
    let mut log = vec![r#"{"type":"system","subtype":"init","model":"claude-fixture","session_id":"s1"}"#.to_string()];
    for i in 0..turns {
        log.push(format!(r#"{{"type":"user","message":{{"role":"user","content":"prompt {i}"}}}}"#));
        log.push(format!(
            r#"{{"type":"assistant","message":{{"id":"m{i}","role":"assistant","content":[{{"type":"text","text":"answer {i}"}}]}}}}"#
        ));
        log.push(r#"{"type":"result","subtype":"success","usage":{"input_tokens":10,"output_tokens":5}}"#.to_string());
    }
    log
}

fn codex_log() -> Vec<String> {
    vec![
        r#"{"type":"system","subtype":"init","session_id":"th1","model":"gpt-fixture"}"#.to_string(),
        r#"{"type":"user","message":{"role":"user","content":"go"}}"#.to_string(),
        r#"{"type":"assistant","message":{"id":"codex-a","role":"assistant","content":[{"type":"text","text":"first"}]}}"#
            .to_string(),
    ]
}

async fn replays_an_open_run(engine: &str, log: Vec<String>) {
    let mut fx = fixture(true, &["r1"], &[("r1", engine, None), ("r2", "claude", None)]).await;
    fx.write_log("r1", &log);
    fx.bus.publish(changed("r1"));
    assert_eq!(fx.history("r1").await, log);
    let mut listed = fx.run_list().await;
    listed.sort();
    assert_eq!(listed, ["r1", "r2"], "the run browser gets every run");
    fx.task.abort();
}

#[tokio::test]
async fn a_changed_log_of_an_open_claude_run_is_replayed_then_the_list() {
    replays_an_open_run("claude", claude_log(2)).await;
}

#[tokio::test]
async fn a_changed_log_of_an_open_codex_run_is_replayed_then_the_list() {
    replays_an_open_run("codex", codex_log()).await;
}

#[tokio::test]
async fn a_run_not_open_or_a_side_chat_sends_only_the_list() {
    let runs = [("r_closed", "claude", None), ("r_main", "claude", None), ("r_side", "claude", Some("r_main"))];
    let mut fx = fixture(true, &["r_side"], &runs).await;
    for (id, ..) in runs {
        fx.write_log(id, &claude_log(1));
    }
    fx.bus.publish(changed("r_closed"));
    fx.bus.publish(changed("r_side"));
    let mut listed = fx.run_list().await;
    listed.sort();
    assert_eq!(listed, ["r_closed", "r_main"], "no history came first");
    fx.task.abort();
}

#[tokio::test]
async fn a_legacy_controller_replays_only_its_linked_run_and_lists_only_it() {
    let mut fx = fixture(false, &["r_linked", "other"], &[("r_linked", "claude", None), ("other", "claude", None)]).await;
    fx.write_log("r_linked", &claude_log(1));
    fx.write_log("other", &claude_log(1));
    fx.bus.publish(changed("other"));
    // That fire alone must send nothing, not even a list.
    tokio::time::sleep(SETTLE * 2).await;
    fx.bus.publish(changed("r_linked"));
    assert_eq!(fx.history("r_linked").await, claude_log(1));
    assert_eq!(fx.run_list().await, ["r_linked"]);
    fx.task.abort();
}

/// A run mid-turn streams live; its replay waits for the turn's `Done`. Its
/// status is not read again meanwhile, so a row stuck at `running` is not
/// polled for the life of the room.
#[tokio::test]
async fn a_run_mid_turn_is_replayed_once_its_turn_ends() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    fx.bus.publish(changed("r1"));
    assert!(timeout(SETTLE + MIN_GAP + ms(300), fx.rx.recv()).await.is_err(), "nothing while mid-turn");
    // The status settles with no `Done` seen: no poll finds it.
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    assert!(timeout(MIN_GAP + ms(500), fx.rx.recv()).await.is_err(), "no poll of a parked run");
    fx.bus.publish(RemoteRunEvent::Done { run_id: "r1".into(), status: "done".into(), worker: false, end_reason: None });
    assert_eq!(fx.history_after_others("r1").await, claude_log(1));
    assert_eq!(fx.run_list().await, ["r1"]);
    assert!(timeout(MIN_GAP, fx.rx.recv()).await.is_err(), "replayed once");
    fx.task.abort();
}

/// The `Done` came while the row still read `running` (its first final write
/// failed): set aside again, then woken by the log change the background
/// write announces when it lands (`runs::final_write`).
#[tokio::test]
async fn a_run_whose_final_write_lands_late_is_replayed_then() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    fx.bus.publish(changed("r1"));
    fx.no_history_for(SETTLE + ms(300)).await;
    fx.bus.publish(RemoteRunEvent::Done { run_id: "r1".into(), status: "done".into(), worker: false, end_reason: None });
    fx.no_history_for(MIN_GAP + ms(500)).await;
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    fx.bus.publish(changed("r1"));
    assert_eq!(fx.history_after_others("r1").await, claude_log(1));
    assert_eq!(fx.run_list().await, ["r1"]);
    fx.task.abort();
}

#[test]
fn a_run_mid_turn_is_set_aside_until_its_end() {
    let t = Instant::now();
    let mut co = Coalescer::default();
    co.note("r".into(), t);
    assert_eq!(co.take(t + SETTLE), ["r"]);
    co.park("r".into());
    let fired = t + SETTLE;
    co.fired(fired);
    assert_eq!(co.deadline(), None, "no fire, so no status read, while it runs");
    co.ended("other", fired + ms(100));
    assert_eq!(co.deadline(), None, "another run's end is no news");
    let t1 = fired + ms(500);
    co.ended("r", t1);
    assert_eq!(co.deadline(), Some((t1 + SETTLE).max(fired + MIN_GAP)));
    let due = co.deadline().unwrap();
    assert_eq!(co.take(due), ["r"]);
    co.fired(due);
    co.ended("r", due + ms(10));
    assert_eq!(co.deadline(), None, "one end, one replay");

    // A new change of a parked run makes it due again and un-parks it.
    co.park("r".into());
    co.note("r".into(), due + ms(20));
    assert!(co.deadline().is_some());
    assert_eq!(co.take(due + MIN_GAP), ["r"]);
    co.fired(due + MIN_GAP);
    co.ended("r", due + MIN_GAP + ms(1));
    assert_eq!(co.deadline(), None, "no longer parked");
}

/// A turn that starts while the fire waits for another replay: its status is
/// read under the turn, so no history goes out ahead of its live frames.
#[tokio::test]
async fn a_turn_that_starts_while_the_fire_waits_gets_no_replay() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    let turn = replay_turn().await;
    fx.bus.publish(changed("r1"));
    tokio::time::sleep(SETTLE * 2).await;
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    drop(turn);
    // The turn is FIFO: once this test holds it again, the queued fire is through.
    drop(replay_turn().await);
    assert!(timeout(ms(300), fx.rx.recv()).await.is_err(), "no history, no list");
    fx.task.abort();
}

/// A turn that starts while the fire reads the log (after its status read,
/// before its first batch) streams live frames ahead of that batch, which the
/// Controller drops: the run is set aside instead, and replayed whole once at
/// its `Done`.
#[cfg(unix)]
#[tokio::test]
async fn a_turn_that_starts_during_the_read_is_replayed_once_at_its_end() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    let file = claude_log(1);
    fx.write_log("r1", &file);
    let unwritten = r#"{"type":"assistant","message":{"id":"m9","role":"assistant","content":[{"type":"text","text":"late"}]}}"#;
    let log_buf = fx.register_live("r1", unwritten).await;
    // The read takes the buffer first (`replay_live::replay_lines`), so holding
    // it stops the fire there. The fire's clone of the buffer (`live_log`, after
    // its status read) shows it got that far: no sleep, since the turn is
    // shared with other tests and may hold the fire up for any time.
    let held = log_buf.lock().await;
    fx.bus.publish(changed("r1"));
    let read_started = async {
        while Arc::strong_count(&log_buf) < 3 {
            tokio::time::sleep(ms(5)).await;
        }
    };
    timeout(WAIT, read_started).await.expect("the fire reaches the read");
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    drop(held);
    fx.no_history_for(MIN_GAP).await;
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    fx.bus.publish(RemoteRunEvent::Done { run_id: "r1".into(), status: "done".into(), worker: false, end_reason: None });
    let mut expected = file.clone();
    expected.push(unwritten.to_string());
    assert_eq!(fx.history_after_others("r1").await, expected);
    assert_eq!(fx.run_list().await, ["r1"]);
    fx.no_history_for(MIN_GAP + ms(300)).await;
    fx.task.abort();
}

/// A bus lag can drop a parked run's `Done`: the lag makes the parked run due
/// again, so it is replayed once, and not again.
#[tokio::test]
async fn a_lag_wakes_a_parked_run_for_one_replay() {
    let mut fx = fixture(true, &["r1", "r2"], &[("r1", "claude", None), ("r2", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    fx.write_log("r2", &claude_log(2));
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    // One fire takes both in order: `r2`'s replay shows `r1` is parked by then.
    fx.bus.publish(changed("r1"));
    fx.bus.publish(changed("r2"));
    assert_eq!(fx.history("r2").await, claude_log(2));
    fx.run_list().await;
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    // Its `Done` is lost: more events than the bus ring holds (1024), with no
    // await between them for the loop to read, make it lag.
    for i in 0..1100 {
        fx.bus.publish(RemoteRunEvent::Output { run_id: "r_other".into(), line: format!("line {i}"), is_stderr: false });
    }
    assert_eq!(fx.history_after_others("r1").await, claude_log(1));
    let mut listed = fx.run_list().await;
    listed.sort();
    assert_eq!(listed, ["r1", "r2"], "the run browser gets every run");
    fx.no_history_for(MIN_GAP + ms(300)).await;
    fx.task.abort();
}

#[test]
fn a_lag_makes_every_parked_run_due_once() {
    let t = Instant::now();
    let mut co = Coalescer::default();
    co.note("a".into(), t);
    co.note("b".into(), t);
    assert_eq!(co.take(t + SETTLE), ["a", "b"]);
    co.park("a".into());
    co.park("b".into());
    let fired = t + SETTLE;
    co.fired(fired);
    assert_eq!(co.deadline(), None);
    co.wake_parked(fired + ms(100));
    assert_eq!(co.deadline(), Some(fired + MIN_GAP), "due, a gap after the last fire");
    assert_eq!(co.take(fired + MIN_GAP), ["a", "b"]);
    co.fired(fired + MIN_GAP);
    co.ended("a", fired + MIN_GAP + ms(1));
    assert_eq!(co.deadline(), None, "no longer parked");
    co.wake_parked(fired + MIN_GAP + ms(2));
    assert_eq!(co.deadline(), None, "nothing parked, nothing due");
}

/// A room's link for detached replays (`spawn_replay`): each one's `then`
/// waits `tail` (an await, like the real tails' DB reads), then sends a notice
/// `after:<tag>:<lines sent>`. The room and its queue are the test's.
struct Detached {
    dir: TempTree,
    session: RoomSession,
    ctrl: SessionV2,
    out: OutboundTx,
    rx: OutboundRx,
    seq: Arc<SeqCounter>,
}

impl Detached {
    fn new() -> Self {
        let dir = TempTree::new("log-replay-detached");
        std::fs::create_dir_all(dir.path()).unwrap();
        let (session, ctrl) = RoomSession::test_pair();
        let (out, rx) = crate::remote::outbound::channel();
        Detached { dir, session, ctrl, out, rx, seq: Arc::default() }
    }

    fn log(&self, run_id: &str, lines: &[String]) -> std::path::PathBuf {
        let path = self.dir.path().join(format!("{run_id}.log"));
        std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        path
    }

    fn to(&self) -> ReplayTo {
        ReplayTo { session: self.session.clone(), room_id: "rm_1".into(), out: self.out.clone(), seq: self.seq.clone() }
    }

    fn spawn(&self, room: &Arc<()>, queue: &ReplayQueue<()>, run_id: &str, path: Option<std::path::PathBuf>, tag: &str, tail: Duration) {
        let (session, out, seq, tag) = (self.session.clone(), self.out.clone(), self.seq.clone(), tag.to_string());
        spawn_replay(room, queue, self.to(), run_id.into(), path, ReplayKind::OpenRun, move |_room, sent| async move {
            tokio::time::sleep(tail).await;
            let notice = StreamPayload::Notice { run_id: None, text: format!("after:{tag}:{sent}") };
            out.send(crate::remote::forwarder::seal_stream(&session, "rm_1", &notice, seq.next()).unwrap()).unwrap();
        })
    }

    async fn next(&mut self) -> StreamPayload {
        let env = timeout(WAIT, self.rx.recv()).await.expect("a frame in time").expect("channel open");
        serde_json::from_slice(&self.ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap()
    }

    /// One whole replay: its lines up to the `done` batch.
    async fn history(&mut self, run_id: &str) -> Vec<String> {
        let mut lines = Vec::new();
        loop {
            match self.next().await {
                StreamPayload::History { run_id: r, lines: l, done } => {
                    assert_eq!(r, run_id);
                    lines.extend(l);
                    if done {
                        return lines;
                    }
                }
                other => panic!("expected history of {run_id}, got {other:?}"),
            }
        }
    }

    async fn notice(&mut self) -> String {
        match self.next().await {
            StreamPayload::Notice { text, .. } => text,
            other => panic!("expected the tail, got {other:?}"),
        }
    }
}

/// The plain test room: every run open, none live (the file only).
impl ReplayRoom for () {
    async fn subscribes(&self, _run_id: &str) -> bool {
        true
    }

    async fn live_log(&self, _run_id: &str) -> LiveLog {
        None
    }
}

/// Waits for a replay worker to end on its own (nothing aborts it).
async fn ended(worker: tokio::task::AbortHandle) {
    let ended = async {
        while !worker.is_finished() {
            tokio::task::yield_now().await
        }
    };
    timeout(WAIT, ended).await.expect("the replay worker ends");
}

/// What `request_history` / `open_run` hand off: the caller is free at once,
/// and what follows the replay still comes after its `done` batch.
#[tokio::test]
async fn a_detached_replay_frees_the_caller_and_sends_its_tail_after_done() {
    let mut d = Detached::new();
    let log = claude_log(3);
    let path = d.log("r1", &log);
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn(&room, &queue, "r1", Some(path), "r1", Duration::ZERO);
    assert!(timeout(ms(300), d.rx.recv()).await.is_err(), "nothing while another replay holds the turn");
    assert!(!queue.worker().is_finished());
    drop(turn);
    assert_eq!(d.history("r1").await, log);
    assert_eq!(d.notice().await, format!("after:r1:{}", log.len()));
}

/// A kicked or dropped room: its relay connection still takes frames, so the
/// replay that waited for the turn sends nothing and runs no tail.
#[tokio::test]
async fn a_detached_replay_of_a_gone_room_sends_nothing() {
    let mut d = Detached::new();
    let path = d.log("r1", &claude_log(3));
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn(&room, &queue, "r1", Some(path), "r1", Duration::ZERO);
    drop(room);
    drop(turn);
    ended(queue.worker()).await;
    assert!(d.rx.try_recv().is_err(), "no history, no tail");
}

/// Two opens back to back, the first with a big log, the second with none:
/// the second's tail (its `plan_usage` has no run id) still comes last.
#[tokio::test]
async fn detached_replays_keep_their_order_with_their_tails() {
    let mut d = Detached::new();
    let log = claude_log(500);
    let path = d.log("a", &log);
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    let turn = replay_turn().await;
    // A's tail awaits: were the turn dropped before it, B's tail would overtake.
    d.spawn(&room, &queue, "a", Some(path), "a", ms(200));
    d.spawn(&room, &queue, "b", None, "b", Duration::ZERO);
    assert!(timeout(ms(300), d.rx.recv()).await.is_err(), "the run without a log waits its turn too");
    drop(turn);
    assert_eq!(d.history("a").await, log);
    assert_eq!(d.notice().await, format!("after:a:{}", log.len()));
    assert_eq!(d.notice().await, "after:b:0");
}

/// Three opens sent back to back from the room's command loop (a task): their
/// histories and tails keep that order, on a runtime where tasks spawned in a
/// row may start in any order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replays_of_a_room_keep_their_request_order() {
    let (a_log, c_log) = (claude_log(40), claude_log(3));
    for _ in 0..50 {
        let d = Detached::new();
        let (a, c) = (d.log("a", &a_log), d.log("c", &c_log));
        let (room, queue) = (Arc::new(()), ReplayQueue::default());
        let (mut d, _room, _queue) = tokio::spawn(async move {
            d.spawn(&room, &queue, "a", Some(a), "a", Duration::ZERO);
            d.spawn(&room, &queue, "b", None, "b", Duration::ZERO);
            d.spawn(&room, &queue, "c", Some(c), "c", Duration::ZERO);
            (d, room, queue)
        })
        .await
        .unwrap();
        assert_eq!(d.history("a").await, a_log);
        assert_eq!(d.notice().await, format!("after:a:{}", a_log.len()));
        assert_eq!(d.notice().await, "after:b:0");
        assert_eq!(d.history("c").await, c_log);
        assert_eq!(d.notice().await, format!("after:c:{}", c_log.len()));
    }
}

/// A closed room ends its replay worker: replays still queued send nothing and
/// free the turn, and an idle worker ends with the queue (the room's sender).
#[tokio::test]
async fn a_closed_room_ends_its_replay_worker() {
    let mut d = Detached::new();
    let path = d.log("r1", &claude_log(3));
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    let turn = replay_turn().await;
    for tag in ["1", "2", "3"] {
        d.spawn(&room, &queue, "r1", Some(path.clone()), tag, Duration::ZERO);
    }
    let worker = queue.worker();
    drop((room, queue));
    drop(turn);
    ended(worker).await;
    assert!(d.rx.try_recv().is_err(), "no history, no tail");
    drop(timeout(WAIT, replay_turn()).await.expect("the turn is free"));

    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    d.spawn(&room, &queue, "r1", None, "idle", Duration::ZERO);
    assert_eq!(d.notice().await, "after:idle:0");
    let worker = queue.worker();
    drop(queue);
    ended(worker).await;
    drop(room);
}

/// A tail that panics loses its own replay only: the room's next one, queued
/// behind it, is still served by the same worker.
#[tokio::test]
async fn a_panicking_tail_does_not_stop_the_rooms_later_replays() {
    let mut d = Detached::new();
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    spawn_replay(&room, &queue, d.to(), "r0".into(), None, ReplayKind::History, |_room, sent| async move {
        if sent == 0 {
            panic!("a failing tail (expected in this test)");
        }
    });
    d.spawn(&room, &queue, "r1", None, "r1", Duration::ZERO);
    assert_eq!(d.notice().await, "after:r1:0");
    assert!(!queue.worker().is_finished());
}

/// The handlers need a live room (`HandlerCtx` holds an `AppHandle`), so the
/// source is checked: both hand the replay off, and keep their frame order.
#[test]
fn history_and_open_run_replay_off_the_command_loop() {
    let src = include_str!("handler.rs").replace("\r\n", "\n");
    let body = |start: &str| -> String {
        let b = &src[src.find(start).expect(start)..];
        b[..b.find("\n}\n").unwrap()].to_string()
    };
    let at = |b: &str, s: &str| b.find(s).unwrap_or_else(|| panic!("{s}"));
    let history = body("async fn handle_request_history(");
    let open = body("async fn handle_open_run(");
    for b in [&history, &open] {
        assert!(b.contains("spawn_replay(") && !b.contains("replay_history("));
        assert!(b.contains("spawn_replay(ctx, &ctx.replays,"), "the room's own queue");
        assert!(!b.contains("}).await"), "the replay is not awaited");
    }
    assert!(at(&history, "spawn_replay(") < at(&history, r#"accept(&ctx, action, Some(&run_id), Some(&format!("replayed={sent}")))"#));
    let order = ["accept(ctx, action", "mark_read(", "spawn_replay(", "send_run_meta_for(", "send_plan_usage(", "send_project_file_list("];
    for pair in order.windows(2) {
        assert!(at(&open, pair[0]) < at(&open, pair[1]), "{} before {}", pair[0], pair[1]);
    }
}

#[tokio::test]
async fn changes_in_a_burst_share_one_replay_and_the_last_one_still_arrives() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    let t0 = tokio::time::Instant::now();
    for _ in 0..5 {
        fx.bus.publish(changed("r1"));
    }
    assert_eq!(fx.history("r1").await, claude_log(1));
    assert_eq!(fx.run_list().await, ["r1"]);
    let first = tokio::time::Instant::now();
    assert!(
        timeout(t0 + ms(1500) - first, fx.rx.recv()).await.is_err(),
        "one replay for the burst"
    );

    fx.write_log("r1", &claude_log(2));
    let t1 = tokio::time::Instant::now();
    fx.bus.publish(changed("r1"));
    assert_eq!(fx.history("r1").await, claude_log(2), "the trailing replay holds the new turn");
    let second = tokio::time::Instant::now();
    assert!(second - t0 >= SETTLE + MIN_GAP, "no second replay inside the gap: {:?}", second - t0);
    assert!(second - t1 <= Duration::from_secs(3), "delivered within 3 s: {:?}", second - t1);
    assert_eq!(fx.run_list().await, ["r1"]);
    fx.task.abort();
}

#[tokio::test]
async fn a_replay_does_not_stall_live_events_of_other_runs() {
    let fx = fixture(true, &["r1", "s1"], &[("r1", "claude", None), ("s1", "claude", None)]).await;
    let log = claude_log(500);
    fx.write_log("r1", &log);
    let Fx { bus, mut rx, ctrl, task, .. } = fx;
    let replayed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let replayed = replayed.clone();
        tokio::spawn(async move {
            let (mut lines, mut live, mut gaps) = (0usize, 0usize, 0usize);
            loop {
                let env = timeout(WAIT, rx.recv()).await.expect("a frame in time").expect("channel open");
                let payload: StreamPayload = serde_json::from_slice(&ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap();
                match payload {
                    StreamPayload::History { lines: l, done, .. } => {
                        lines += l.len();
                        if done {
                            replayed.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    StreamPayload::Stream { run_id, event } if run_id == "s1" => {
                        live += 1;
                        if event["type"] == "end" {
                            return (lines, live, gaps);
                        }
                    }
                    StreamPayload::Notice { text, .. } if text.starts_with("stream_gap") => gaps += 1,
                    _ => {}
                }
            }
        })
    };
    let live = |n: usize| RemoteRunEvent::Event { run_id: "s1".into(), event: serde_json::json!({ "type": "text", "n": n }) };
    bus.publish(changed("r1"));
    // Live events through the whole replay, then past the bus' ring size.
    let mut sent = 0;
    let mut after = 0;
    let started = tokio::time::Instant::now();
    while after < 1_100 {
        assert!(started.elapsed() < WAIT, "the replay never came");
        for _ in 0..10 {
            bus.publish(live(sent));
            sent += 1;
            if replayed.load(std::sync::atomic::Ordering::SeqCst) {
                after += 1;
            }
        }
        tokio::task::yield_now().await;
    }
    bus.publish(RemoteRunEvent::Event { run_id: "s1".into(), event: serde_json::json!({ "type": "end" }) });
    let (lines, live_got, gaps) = timeout(WAIT, reader).await.expect("reader done").unwrap();
    task.abort();
    assert_eq!(lines, log.len(), "the replay is whole");
    assert_eq!(gaps, 0, "no stream_gap");
    assert_eq!(live_got, sent + 1, "every live event of the other run arrived");
}

#[tokio::test]
async fn nothing_is_replayed_without_a_forward_loop() {
    // No forwarder: no receiver, the publish is dropped.
    RemoteBus::new().publish(changed("r1"));

    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    drop(fx.fill.take());
    fx.task.abort();
    let _ = (&mut fx.task).await;
    fx.bus.publish(changed("r1"));
    // Every sender is gone with the loop and its worker: the channel closes.
    assert!(matches!(timeout(WAIT, fx.rx.recv()).await, Ok(None)));

    // The worker dies with its owner.
    let (session, _) = RoomSession::test_pair();
    let (out, _rx) = crate::remote::outbound::channel();
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let registry = crate::runs::new_registry();
    let scope = ForwardScope { subscriptions: Arc::default(), initial_run_id: "r1".into(), multi_run: true, batch_output: false, registry };
    let replays = Replays::start(session, "rm_1".into(), out, Arc::default(), db, scope);
    let worker = replays.abort_handle();
    drop(replays);
    let ended = async { while !worker.is_finished() { tokio::task::yield_now().await } };
    timeout(WAIT, ended).await.expect("the worker ends with its Replays");
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_still_in_the_registry_replays_its_unwritten_lines_once() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    let file = claude_log(1);
    fx.write_log("r1", &file);
    let unwritten = r#"{"type":"assistant","message":{"id":"m9","role":"assistant","content":[{"type":"text","text":"late"}]}}"#;
    fx.register_live("r1", unwritten).await;
    fx.bus.publish(changed("r1"));
    let mut expected = file.clone();
    expected.push(unwritten.to_string());
    assert_eq!(fx.history("r1").await, expected);
    fx.task.abort();
}

#[tokio::test]
async fn a_congested_link_gets_the_replay_after_it_drains() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    let fill = fx.fill.clone().unwrap();
    for i in 0..OUTBOUND_HIGH_WATER as u64 {
        fill.send(Envelope::data(FrameType::Stream, "rm_1", "x".to_string(), i)).unwrap();
    }
    let t0 = tokio::time::Instant::now();
    fx.bus.publish(changed("r1"));
    tokio::time::sleep(SETTLE * 2).await;
    assert_eq!(fill.depth(), OUTBOUND_HIGH_WATER, "nothing queued behind a congested link");
    for _ in 0..OUTBOUND_HIGH_WATER {
        fx.rx.recv().await.unwrap();
    }
    assert_eq!(fx.history("r1").await, claude_log(1));
    assert!(tokio::time::Instant::now() - t0 >= SETTLE + MIN_GAP, "retried one gap later");
    assert_eq!(fx.run_list().await, ["r1"]);
    fx.task.abort();
}

/// Two replays of one run at once (an `open_run` and an unsolicited one): each
/// one's batches stay together and end with their own `done`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_replays_of_a_run_do_not_interleave() {
    let dir = TempTree::new("log-replay-turns");
    std::fs::create_dir_all(dir.path()).unwrap();
    let path = dir.path().join("r1.log");
    let log = claude_log(500);
    std::fs::write(&path, log.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let (session, ctrl) = RoomSession::test_pair();
    let (out, mut rx) = crate::remote::outbound::channel();
    let seq = Arc::new(SeqCounter::default());
    // Another replay holds the turn while both start.
    let turn = replay_turn().await;
    let replay = || {
        let (session, path, out, seq) = (session.clone(), path.clone(), out.clone(), seq.clone());
        tokio::spawn(async move { replay_history(&session, "rm_1", "r1", &path, None, &out, &seq).await })
    };
    let (a, b) = (replay(), replay());
    assert!(timeout(ms(500), rx.recv()).await.is_err(), "no batch while another replay holds the turn");
    drop(turn);
    assert_eq!((a.await.unwrap(), b.await.unwrap()), (log.len(), log.len()));
    drop(out);
    let mut dones = Vec::new();
    let mut i = 0;
    while let Some(env) = rx.recv().await {
        let payload: StreamPayload = serde_json::from_slice(&ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap();
        if let StreamPayload::History { done: true, .. } = payload {
            dones.push(i);
        }
        i += 1;
    }
    assert_eq!(dones, [i / 2 - 1, i - 1], "one replay, then the other");
}

#[path = "log_replay_stale_tests.rs"]
mod stale;
