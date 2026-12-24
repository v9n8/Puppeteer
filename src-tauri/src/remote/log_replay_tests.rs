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
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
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

/// A run mid-turn streams live; its replay waits for the turn to end.
#[tokio::test]
async fn a_run_mid_turn_is_replayed_once_its_turn_ends() {
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    fx.write_log("r1", &claude_log(1));
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    fx.bus.publish(changed("r1"));
    // Two fires while it runs: no history, no list for a fire that only put it back.
    assert!(timeout(SETTLE + MIN_GAP + ms(300), fx.rx.recv()).await.is_err(), "nothing while mid-turn");
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&fx.db).await.unwrap();
    assert_eq!(fx.history("r1").await, claude_log(1));
    assert_eq!(fx.run_list().await, ["r1"]);
    fx.task.abort();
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
    use crate::runs::{LogBuf, RunHandles, TurnGate};
    let mut fx = fixture(true, &["r1"], &[("r1", "claude", None)]).await;
    let file = claude_log(1);
    fx.write_log("r1", &file);
    let unwritten = r#"{"type":"assistant","message":{"id":"m9","role":"assistant","content":[{"type":"text","text":"late"}]}}"#;
    let mut buf = LogBuf::new();
    buf.push_str(&format!("{unwritten}\n"));
    let child = tokio::process::Command::new("sleep").arg("30").kill_on_drop(true).spawn().unwrap();
    fx.registry.lock().await.insert(
        "r1".into(),
        RunHandles {
            proc: None, pgid: None, child, stdin: None, broker_run: None, ssh_access: None,
            session_id: Arc::new(tokio::sync::Mutex::new(None)),
            log_buf: Arc::new(tokio::sync::Mutex::new(buf)),
            claude_account_id: None, codex_account_id: None, turn_gate: TurnGate::default(), generation: 0,
        },
    );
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
