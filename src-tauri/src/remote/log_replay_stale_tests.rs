//! Detached replays the phone no longer wants: an open closed or opened again
//! while it waited for the turn is dropped at its turn, and a kept one reads
//! the run's buffer then, not when it was queued.

use super::*;
use crate::runs::LogBuf;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tracing::Level;

type Buf = Arc<tokio::sync::Mutex<LogBuf>>;

/// A room whose open runs and live buffers the test sets; the worker reads
/// them at the job's turn.
#[derive(Default)]
struct Room {
    open: Mutex<HashSet<String>>,
    logs: Mutex<HashMap<String, Buf>>,
}

impl Room {
    fn with_open(runs: &[&str]) -> Arc<Room> {
        let room = Room::default();
        room.open.lock().unwrap().extend(runs.iter().map(|r| r.to_string()));
        Arc::new(room)
    }

    fn set_log(&self, run_id: &str, lines: &[&str]) {
        let mut buf = LogBuf::new();
        for line in lines {
            buf.push_str(&format!("{line}\n"));
        }
        self.logs.lock().unwrap().insert(run_id.into(), Arc::new(tokio::sync::Mutex::new(buf)));
    }
}

impl ReplayRoom for Room {
    async fn subscribes(&self, run_id: &str) -> bool {
        self.open.lock().unwrap().contains(run_id)
    }

    async fn live_log(&self, run_id: &str) -> LiveLog {
        self.logs.lock().unwrap().get(run_id).cloned()
    }
}

impl Detached {
    /// [`Detached::spawn`] for any room and kind, with no wait in the tail.
    fn spawn_as<C: ReplayRoom>(&self, kind: ReplayKind, room: &Arc<C>, queue: &ReplayQueue<C>, run_id: &str, path: Option<PathBuf>, tag: &str) {
        let (session, out, seq, tag) = (self.session.clone(), self.out.clone(), self.seq.clone(), tag.to_string());
        spawn_replay(room, queue, self.to(), run_id.into(), path, kind, move |_room, sent| async move {
            let notice = StreamPayload::Notice { run_id: None, text: format!("after:{tag}:{sent}") };
            out.send(crate::remote::forwarder::seal_stream(&session, "rm_1", &notice, seq.next()).unwrap()).unwrap();
        })
    }

    async fn nothing_more(&mut self) {
        assert!(timeout(ms(300), self.rx.recv()).await.is_err(), "no frame after the last tail");
    }
}

fn skipped(lines: &str) -> Vec<String> {
    lines.lines().filter(|l| l.contains("remote_log_replay_skipped")).map(str::to_owned).collect()
}

/// The phone switched A → B → A: B was closed and the first A is superseded,
/// so only the last A is replayed, with its tail. The skips are logged at
/// debug, with the run and the reason only.
#[tokio::test]
async fn a_closed_open_and_an_open_opened_again_send_nothing() {
    let (lines, _guard) = crate::log_capture::at(Level::DEBUG).with_second_dispatcher().start();
    let mut d = Detached::new();
    let (a_log, b_log) = (claude_log(2), claude_log(3));
    let (a, b) = (d.log("a", &a_log), d.log("b", &b_log));
    let (room, queue) = (Room::with_open(&["a"]), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a.clone()), "a1");
    // The worker takes a1 and waits on the turn: b and a2 come while it waits.
    tokio::task::yield_now().await;
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "b", Some(b.clone()), "b");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a.clone()), "a2");
    drop(turn);
    assert_eq!(d.history("a").await, a_log);
    assert_eq!(d.notice().await, format!("after:a2:{}", a_log.len()));
    d.nothing_more().await;

    let skips = skipped(&lines.text());
    assert_eq!(skips.len(), 2, "{skips:?}");
    assert!(skips[0].contains("run_id=a") && skips[0].contains("superseded"), "{skips:?}");
    assert!(skips[1].contains("run_id=b") && skips[1].contains("closed"), "{skips:?}");
    for line in &skips {
        assert!(line.contains("DEBUG"), "at debug: {line}");
        let path = b.to_string_lossy();
        assert!(!line.contains("prompt ") && !line.contains("answer ") && !line.contains(path.as_ref()), "no log content: {line}");
    }
}

/// Both opens of a run, then the run closed: the first is superseded, the last
/// closed, and an open with no log yet sends no tail either.
#[tokio::test]
async fn an_open_run_closed_again_sends_nothing() {
    let (lines, _guard) = crate::log_capture::at(Level::DEBUG).with_second_dispatcher().start();
    let mut d = Detached::new();
    let a = d.log("a", &claude_log(2));
    let (room, queue) = (Room::with_open(&[]), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a.clone()), "a1");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a), "a2");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "c", None, "c");
    d.spawn_as(ReplayKind::History, &room, &queue, "z", None, "end");
    drop(turn);
    assert_eq!(d.notice().await, "after:end:0", "the first frame is the marker's tail");
    let skips = skipped(&lines.text());
    let reasons: Vec<_> = skips.iter().map(|l| (l.contains("run_id=a"), l.contains("superseded"))).collect();
    assert_eq!(reasons, [(true, true), (true, false), (false, false)], "{skips:?}");
    assert!(skips[2].contains("run_id=c") && skips[2].contains("closed"), "{skips:?}");
}

/// A history request answers the reconnect gate or a `stream_gap` backfill: it
/// is served even for a run the phone has not open, and never deduped.
#[tokio::test]
async fn a_history_request_is_served_when_its_run_is_not_open() {
    let mut d = Detached::new();
    let log = claude_log(2);
    let x = d.log("x", &log);
    let (room, queue) = (Room::with_open(&[]), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn_as(ReplayKind::History, &room, &queue, "x", Some(x.clone()), "x1");
    d.spawn_as(ReplayKind::History, &room, &queue, "x", Some(x), "x2");
    drop(turn);
    for tag in ["x1", "x2"] {
        assert_eq!(d.history("x").await, log);
        assert_eq!(d.notice().await, format!("after:{tag}:{}", log.len()));
    }
}

/// Only an open drops an earlier open: a history request and an open of one
/// run, in either order, are both served.
#[tokio::test]
async fn a_history_request_and_an_open_of_one_run_keep_each_other() {
    let mut d = Detached::new();
    let log = claude_log(1);
    let a = d.log("a", &log);
    let (room, queue) = (Room::with_open(&["a"]), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn_as(ReplayKind::History, &room, &queue, "a", Some(a.clone()), "h1");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a.clone()), "o");
    d.spawn_as(ReplayKind::History, &room, &queue, "a", Some(a), "h2");
    drop(turn);
    for tag in ["h1", "o", "h2"] {
        assert_eq!(d.history("a").await, log);
        assert_eq!(d.notice().await, format!("after:{tag}:{}", log.len()));
    }
    d.nothing_more().await;
}

/// The run resumed (a new generation, a new buffer) while its replay waited:
/// the replay holds the new buffer's unwritten lines, not the old one's.
async fn reads_the_buffer_at_its_turn(kind: ReplayKind) {
    let mut d = Detached::new();
    let file = claude_log(2);
    let r = d.log("r", &file);
    let room = Room::with_open(&["r"]);
    let queue = ReplayQueue::default();
    let old = r#"{"type":"assistant","message":{"id":"m8","role":"assistant","content":[{"type":"text","text":"old buffer"}]}}"#;
    let new = [
        r#"{"type":"user","message":{"role":"user","content":"resumed"}}"#,
        r#"{"type":"assistant","message":{"id":"m9","role":"assistant","content":[{"type":"text","text":"new buffer"}]}}"#,
    ];
    room.set_log("r", &[old]);
    let turn = replay_turn().await;
    d.spawn_as(kind, &room, &queue, "r", Some(r), "r");
    // The worker takes the job and waits on the turn: the run resumes while it waits.
    tokio::task::yield_now().await;
    room.set_log("r", &new);
    drop(turn);
    let mut expected = file.clone();
    expected.extend(new.iter().map(|l| l.to_string()));
    assert_eq!(d.history("r").await, expected, "{kind:?}");
    assert_eq!(d.notice().await, format!("after:r:{}", expected.len()));
}

#[tokio::test]
async fn a_waiting_replay_reads_the_buffer_the_run_has_at_its_turn() {
    reads_the_buffer_at_its_turn(ReplayKind::OpenRun).await;
    reads_the_buffer_at_its_turn(ReplayKind::History).await;
}

/// The jobs kept still run in queue order, each with its tail; the last open
/// of a run (its `plan_usage` has no run id) lands last.
#[tokio::test]
async fn surviving_replays_keep_their_order_and_the_last_open_lands_last() {
    let mut d = Detached::new();
    let (a_log, b_log) = (claude_log(2), claude_log(1));
    let (a, b) = (d.log("a", &a_log), d.log("b", &b_log));
    let (room, queue) = (Room::with_open(&["a", "b"]), ReplayQueue::default());
    let turn = replay_turn().await;
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a.clone()), "a1");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "b", Some(b), "b");
    d.spawn_as(ReplayKind::History, &room, &queue, "a", Some(a.clone()), "h");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "a", Some(a), "a2");
    drop(turn);
    assert_eq!(d.history("b").await, b_log);
    assert_eq!(d.notice().await, format!("after:b:{}", b_log.len()));
    for tag in ["h", "a2"] {
        assert_eq!(d.history("a").await, a_log);
        assert_eq!(d.notice().await, format!("after:{tag}:{}", a_log.len()));
    }
    d.nothing_more().await;
}

/// A tail that panics after its job took the queue behind it off the channel:
/// those jobs are still served, in order, by the same worker.
#[tokio::test]
async fn a_panicking_tail_keeps_the_replays_queued_behind_it() {
    let mut d = Detached::new();
    let (room, queue) = (Arc::new(()), ReplayQueue::default());
    let turn = replay_turn().await;
    spawn_replay(&room, &queue, d.to(), "r0".into(), None, ReplayKind::History, |_room, sent| async move {
        if sent == 0 {
            panic!("a failing tail (expected in this test)");
        }
    });
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "r1", None, "r1");
    d.spawn_as(ReplayKind::OpenRun, &room, &queue, "r2", None, "r2");
    drop(turn);
    assert_eq!(d.notice().await, "after:r1:0");
    assert_eq!(d.notice().await, "after:r2:0");
    assert!(!queue.worker().is_finished());
}

/// The handlers need a live room, so the source is checked: each queues its
/// kind and leaves the buffer to the worker.
#[test]
fn the_handlers_queue_their_kind_and_take_no_log_ahead() {
    let src = include_str!("handler.rs").replace("\r\n", "\n");
    let body = |start: &str| -> String {
        let b = &src[src.find(start).expect(start)..];
        b[..b.find("\n}\n").unwrap()].to_string()
    };
    let history = body("async fn handle_request_history(");
    let open = body("async fn handle_open_run(");
    assert!(history.contains("ReplayKind::History") && !history.contains("ReplayKind::OpenRun"));
    assert!(open.contains("ReplayKind::OpenRun") && !open.contains("ReplayKind::History"));
    for b in [&history, &open] {
        assert!(!b.contains("live_log("), "the buffer is read at the job's turn");
    }
}
