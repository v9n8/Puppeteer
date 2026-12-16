use super::*;
use super::super::PENDING_TTL;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

/// Counts its drops: a dropped handover never runs.
struct Dropped(Arc<AtomicUsize>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn handover(drops: &Arc<AtomicUsize>) -> Handover {
    let flag = Dropped(drops.clone());
    Box::new(move |_app: &AppHandle| drop(flag))
}

type Log = Mutex<Vec<&'static str>>;

fn push(log: &Log, step: &'static str) {
    log.lock().unwrap().push(step);
}

fn steps(log: &Log) -> Vec<&'static str> {
    log.lock().unwrap().clone()
}

#[test]
fn the_slot_holds_one_handover_taken_once() {
    let slot = Slot::default();
    assert_eq!(slot.take(), None::<u8>);
    slot.store(1);
    slot.store(2);
    assert_eq!(slot.take(), Some(2), "a newer handover replaces the stored one");
    assert_eq!(slot.take(), None, "taken once");
    slot.store(3);
    slot.clear();
    assert_eq!(slot.take(), None);
}

/// No question needed (no user work, or a remembered policy): the cleanup runs, then the
/// handover, without asking.
#[test]
fn without_a_question_the_handover_runs_after_the_cleanup() {
    let slot = Slot::default();
    let log = Log::default();
    let ran = request(
        &slot,
        false,
        "restart",
        || {
            push(&log, "cleanup");
            true
        },
        |h| push(&log, h),
        || panic!("the handover runs instead of the exit"),
    );
    assert!(ran);
    assert_eq!(steps(&log), ["cleanup", "restart"]);
    assert_eq!(slot.take(), None, "nothing left to run twice");
}

/// The question is asked: nothing runs yet. Accepting runs it (once); cancelling drops it,
/// and the same button can ask again.
#[test]
fn a_question_waits_for_its_answer() {
    let slot = Slot::default();
    let log = Log::default();
    let asked = || {
        push(&log, "asked");
        false
    };
    assert!(!request(&slot, false, "install", asked, |h| push(&log, h), || unreachable!()));
    assert_eq!(steps(&log), ["asked"]);

    // Cancel.
    slot.clear();
    assert_eq!(slot.take(), None);

    // Asked again, then accepted: the answer takes it once.
    assert!(!request(&slot, false, "install", || false, |h| push(&log, h), || unreachable!()));
    assert_eq!(slot.take(), Some("install"));
    assert_eq!(slot.take(), None);
    assert_eq!(steps(&log), ["asked"], "only the answer runs it");
}

/// A second click while the question is open replaces the handover and never reaches the
/// quit check, whose force-quit branch would skip consent.
#[test]
fn an_open_question_never_force_quits() {
    let slot = Slot::default();
    slot.store("first");
    let checked = AtomicUsize::new(0);
    let ran = request(
        &slot,
        true,
        "second",
        || {
            checked.fetch_add(1, Ordering::SeqCst);
            true
        },
        |_| panic!("must not run before the answer"),
        || panic!("must not exit before the answer"),
    );
    assert!(!ran);
    assert_eq!(checked.load(Ordering::SeqCst), 0);
    assert_eq!(slot.take(), Some("second"));
}

/// The real state: a plain quit and a cancel drop the stored handover without running it.
#[test]
fn clearing_the_quit_state_drops_the_handover() {
    let qs = QuitState::default();
    let drops = Arc::new(AtomicUsize::new(0));
    qs.handover.store(handover(&drops));
    qs.handover.store(handover(&drops));
    assert_eq!(drops.load(Ordering::SeqCst), 1, "the replaced one is dropped");
    qs.handover.clear();
    assert_eq!(drops.load(Ordering::SeqCst), 2);
    assert!(qs.handover.take().is_none());
}

/// Opens the question the way `ask` does, `ago` in the past.
fn asked_at(qs: &QuitState, ago: std::time::Duration) {
    let at = std::time::Instant::now().checked_sub(ago).expect("uptime");
    *qs.pending.lock().unwrap() = Some(at);
}

/// A question that never answers (the webview reloaded and lost it): once it no longer
/// counts as open, its handover is dropped, which releases what it holds, and a new request
/// asks again. While it is open, or before it was asked, nothing is dropped.
#[test]
fn a_lost_question_drops_its_handover_so_the_next_request_asks_again() {
    let qs = QuitState::default();
    let drops = Arc::new(AtomicUsize::new(0));

    // Stored, the quit check still running: not asked yet, so not stale.
    qs.handover.store(handover(&drops));
    assert!(take_stale(&qs).is_none());

    // Asked and open.
    assert!(!request(&qs.handover, false, handover(&drops), || {
        asked_at(&qs, std::time::Duration::ZERO);
        false
    }, |_| panic!("must wait for the answer"), || unreachable!()));
    assert_eq!(drops.load(Ordering::SeqCst), 1, "the unasked one was replaced");
    assert!(take_stale(&qs).is_none(), "an open question keeps its handover");

    // Accepted: the cleanup runs and the handover is about to run; it is not stale.
    qs.confirmed.store(true, Ordering::SeqCst);
    asked_at(&qs, PENDING_TTL);
    assert!(take_stale(&qs).is_none());
    reopen(&qs);

    // Lost: no longer pending and never answered.
    drop(take_stale(&qs).expect("stale"));
    assert_eq!(drops.load(Ordering::SeqCst), 2, "dropping it releases its hold");
    assert!(qs.handover.take().is_none());

    // The next request asks again instead of waiting for the lost answer.
    let asked = AtomicUsize::new(0);
    assert!(!request(&qs.handover, qs.is_pending(), handover(&drops), || {
        asked.fetch_add(1, Ordering::SeqCst);
        false
    }, |_| panic!("must wait for the answer"), || unreachable!()));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// A second request while the question is open waits for that question, so it is stale
/// once that question is lost.
#[test]
fn a_request_waiting_on_an_open_question_counts_as_asked() {
    let slot = Slot::default();
    assert!(!request(&slot, true, "second", || unreachable!(), |_| unreachable!(), || unreachable!()));
    assert_eq!(slot.take_asked(), Some("second"));
}

/// "Restart to update" asked, then the user picks tray Quit / Cmd+Q / a native close, which
/// only raises the open question: the handover is dropped, so answering "Stop all" quits
/// instead of restarting or running an installer. The repeat is no consent: the question
/// stays open and nothing is confirmed.
#[test]
fn a_plain_quit_while_asked_drops_the_handover() {
    let qs = QuitState::default();
    let drops = Arc::new(AtomicUsize::new(0));
    assert!(!request(&qs.handover, false, handover(&drops), || {
        asked_at(&qs, std::time::Duration::ZERO);
        false
    }, |_| panic!("must wait for the answer"), || unreachable!()));

    drop_stored(&qs);

    assert_eq!(drops.load(Ordering::SeqCst), 1, "dropped without running");
    assert!(qs.is_pending(), "the question stays open");
    assert!(!qs.confirmed.load(Ordering::SeqCst), "no force-quit");
    assert!(qs.handover.take().is_none(), "the answer finds no handover to run");
}

/// "Restart to update" with nothing to ask: while its quit check still runs (not confirmed),
/// the user presses Cmd+Q / tray Quit / a native close, which drops the handover. The check
/// then confirms: with the cleanup done and nothing to run, it exits instead of leaving the
/// app stopped but alive (every later quit would return at "confirmed").
#[test]
fn a_handover_dropped_during_the_quit_check_still_exits() {
    let qs = QuitState::default();
    let drops = Arc::new(AtomicUsize::new(0));
    let log = Log::default();
    let done = request(
        &qs.handover,
        false,
        handover(&drops),
        || {
            drop_stored(&qs);
            qs.confirmed.store(true, Ordering::SeqCst);
            true
        },
        |_| panic!("the dropped handover never runs"),
        || push(&log, "exit"),
    );
    assert!(done);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(steps(&log), ["exit"]);
}

#[test]
fn a_failed_handover_lets_the_next_quit_ask_again() {
    let qs = QuitState::default();
    qs.confirmed.store(true, Ordering::SeqCst);
    reopen(&qs);
    assert!(!qs.confirmed.load(Ordering::SeqCst));
}

/// The body of `fn <name>` in `src` (to the next top-level `fn`).
fn body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src.find(name).unwrap_or_else(|| panic!("{name}"));
    let rest = &src[start..];
    let end = rest[1..].find("\nfn ").or_else(|| rest[1..].find("\npub fn ")).map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

/// The hooks in `quit.rs`: every plain quit and a cancel drop the handover; an accepted
/// question runs the cleanup (`finish`) first, then the handover instead of the exit.
#[test]
fn quit_rs_drops_and_runs_the_handover_in_order() {
    let src = include_str!("quit.rs").replace("\r\n", "\n");

    let plain = body(&src, "pub fn request_quit(");
    let clear = plain.find("handover.clear()").expect("request_quit drops the handover");
    assert!(clear < plain.find("ask(app)").expect("then asks"));

    let resolve = body(&src, "pub async fn resolve_quit(");
    let cancel = &resolve[resolve.find("if action == \"cancel\"").unwrap()..];
    let cancel = &cancel[..cancel.find("return Ok(())").unwrap()];
    assert!(cancel.contains("handover.clear()"), "cancel drops the handover");

    let finish = resolve.find("finish(&app2, parsed)").expect("the cleanup");
    let run = resolve.find("handover::run_stored(&app).await").expect("the handover");
    assert!(finish < run, "cleanup first, then the handover");
    assert!(resolve[run..].trim_start_matches("handover::run_stored(&app).await {").trim_start().starts_with("return Ok(());"));
}
