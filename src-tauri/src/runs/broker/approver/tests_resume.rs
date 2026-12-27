//! A resume registers the same run id again while the old process may still be
//! tearing down: the older guard and approver must not act on the newer entry,
//! and "allow for this run" must never outlive the registration that granted it.

use std::time::Duration;

use tokio::sync::watch;

use super::remember_for_run;
use super::run_memory::{self, MemoryKey};
use crate::runs::broker::exec::children;
use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard, BrokerRuns};

/// `run_memory` and `children` are process-wide: every test gets its own run id.
fn run_id(tag: &str) -> String {
    format!("fu05-{tag}-{}", uuid::Uuid::new_v4().simple())
}

fn key() -> MemoryKey {
    let argv = ["ec2".to_string(), "describe-instances".to_string()];
    run_memory::key_for("aws", &argv, "unknown or unlisted aws command — needs confirmation").expect("a rememberable shape")
}

fn ctx(cwd: &str) -> BrokerRunCtx {
    BrokerRunCtx { cwd: Some(cwd.into()), ..Default::default() }
}

/// The end signal of `id`'s current entry, as the resolver hands it to its approver.
fn ended_of(runs: &BrokerRuns, id: &str) -> watch::Receiver<()> {
    runs.lock().unwrap()[id].ended.clone().expect("a registered run has an end signal")
}

#[test]
fn an_old_guard_dropped_after_a_resume_keeps_the_new_registration() {
    let (runs, id) = (new_broker_runs(), run_id("keep"));
    let old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let _new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    let new_ended = ended_of(&runs, &id);
    drop(old);
    let map = runs.lock().unwrap();
    let entry = map.get(&id).expect("the resumed run is still registered");
    assert_eq!(entry.cwd.as_deref(), Some("b"));
    assert!(entry.registered_by(&new_ended));
    assert!(matches!(new_ended.has_changed(), Ok(false)), "the resumed run has not ended");
}

#[test]
fn an_old_guard_dropped_after_a_resume_keeps_the_new_runs_memory_and_children() {
    let (runs, id) = (new_broker_runs(), run_id("children"));
    let old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    // A pid no process group has: the kill signals nothing.
    children::add(&id, 999_999_051);
    drop(old);
    assert!(run_memory::contains(&id, &key()), "the resumed run's answer survives the old teardown");
    assert_eq!(children::pids_of(&id), vec![999_999_051]);
    drop(new);
    assert!(!run_memory::contains(&id, &key()));
    assert!(children::pids_of(&id).is_empty());
}

#[test]
fn an_allow_for_run_after_the_run_ended_is_not_remembered() {
    let (runs, id) = (new_broker_runs(), run_id("late"));
    let guard = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let ended = ended_of(&runs, &id);
    drop(guard);
    assert!(!remember_for_run(&runs, &id, Some(&ended), key()));
    assert!(!run_memory::contains(&id, &key()));
}

#[test]
fn a_remembered_answer_dies_with_its_run() {
    let (runs, id) = (new_broker_runs(), run_id("dies"));
    let guard = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    drop(guard);
    assert!(!run_memory::contains(&id, &key()));
}

#[test]
fn an_answer_to_the_old_registrations_prompt_is_not_remembered() {
    let (runs, id) = (new_broker_runs(), run_id("old-prompt"));
    let _old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let old_ended = ended_of(&runs, &id);
    let _new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    assert!(!remember_for_run(&runs, &id, Some(&old_ended), key()));
    assert!(!run_memory::contains(&id, &key()));
}

#[test]
fn an_allow_for_run_in_a_live_run_is_remembered() {
    let (runs, id) = (new_broker_runs(), run_id("live"));
    let _guard = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    // The next request of the same shape skips the prompt, and the one after it.
    assert!(run_memory::contains(&id, &key()));
    assert!(run_memory::contains(&id, &key()));
    // Answering again is harmless.
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    assert!(run_memory::contains(&id, &key()));
}

#[test]
fn a_resume_does_not_inherit_the_old_registrations_memory() {
    let (runs, id) = (new_broker_runs(), run_id("inherit"));
    let _old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    let _new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    assert!(!run_memory::contains(&id, &key()), "the resumed run asks again");
}

#[test]
fn a_context_without_an_end_signal_never_remembers() {
    let (runs, id) = (new_broker_runs(), run_id("no-end"));
    let (_foreign_tx, foreign) = watch::channel(());
    // No entry at all.
    assert!(!remember_for_run(&runs, &id, Some(&foreign), key()));
    assert!(!runs.lock().unwrap().contains_key(&id), "remembering registers nothing");
    // An entry put in the map without a guard (tests only): no end signal on either side.
    runs.lock().unwrap().insert(id.clone(), BrokerRunCtx::default());
    assert!(!remember_for_run(&runs, &id, None, key()));
    assert!(!remember_for_run(&runs, &id, Some(&foreign), key()));
    // An entry with an end signal, an approver without one.
    runs.lock().unwrap().get_mut(&id).unwrap().ended = Some(foreign.clone());
    assert!(!remember_for_run(&runs, &id, None, key()));
    assert!(!run_memory::contains(&id, &key()));
}

#[test]
fn a_stale_guard_dropped_after_the_newer_one_does_nothing() {
    let (runs, id) = (new_broker_runs(), run_id("order"));
    let old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    drop(new);
    assert!(!runs.lock().unwrap().contains_key(&id));
    // A third registration lands before the stale one finally drops.
    let _third = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("c"));
    assert!(remember_for_run(&runs, &id, Some(&ended_of(&runs, &id)), key()));
    drop(old);
    assert_eq!(runs.lock().unwrap()[&id].cwd.as_deref(), Some("c"));
    assert!(run_memory::contains(&id, &key()));
}

/// Only the newest of several registrations cleans up, whatever order the older
/// ones drop in; a context copied from an older entry carries no old ownership.
#[test]
fn only_the_newest_of_three_registrations_cleans_up() {
    let (runs, id) = (new_broker_runs(), run_id("three"));
    let a = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let a_ended = ended_of(&runs, &id);
    let copied = runs.lock().unwrap()[&id].clone();
    let b = BrokerRunGuard::register(runs.clone(), id.clone(), copied);
    assert!(!runs.lock().unwrap()[&id].registered_by(&a_ended), "register replaces the passed-in end signal");
    let c = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("c"));
    let c_ended = ended_of(&runs, &id);
    assert!(remember_for_run(&runs, &id, Some(&c_ended), key()));
    children::add(&id, 999_999_052);
    drop(b);
    drop(a);
    assert!(runs.lock().unwrap()[&id].registered_by(&c_ended));
    assert!(run_memory::contains(&id, &key()));
    assert_eq!(children::pids_of(&id), vec![999_999_052]);
    drop(c);
    assert!(!runs.lock().unwrap().contains_key(&id));
    assert!(!run_memory::contains(&id, &key()));
    assert!(children::pids_of(&id).is_empty());
}

/// A stale guard still ends its own registration: its waiting `Ask`s wake and deny.
#[tokio::test]
async fn a_stale_guard_wakes_only_its_own_waiting_asks() {
    let (runs, id) = (new_broker_runs(), run_id("wake"));
    let old = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let mut old_ended = ended_of(&runs, &id);
    let _new = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("b"));
    let new_ended = ended_of(&runs, &id);
    drop(old);
    let woken = tokio::time::timeout(Duration::from_secs(2), old_ended.changed()).await;
    assert!(woken.expect("woken by the drop").is_err());
    assert!(matches!(new_ended.has_changed(), Ok(false)));
}

/// A panic elsewhere while holding the map must not keep the run (or its
/// remembered answers) alive, nor let a new answer in.
#[test]
fn a_poisoned_map_still_ends_the_run_and_remembers_nothing() {
    let (runs, id) = (new_broker_runs(), run_id("poison"));
    let guard = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("a"));
    let ended = ended_of(&runs, &id);
    assert!(remember_for_run(&runs, &id, Some(&ended), key()));
    let poisoner = runs.clone();
    let _ = std::thread::spawn(move || {
        let _map = poisoner.lock().unwrap();
        panic!("poison the broker runs map");
    })
    .join();
    assert!(runs.is_poisoned());
    run_memory::forget(&id);
    assert!(!remember_for_run(&runs, &id, Some(&ended), key()), "fail closed on a poisoned map");
    assert!(!run_memory::contains(&id, &key()));
    run_memory::remember(&id, key());
    drop(guard);
    let map = runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(!map.contains_key(&id), "the run is deregistered");
    assert!(!run_memory::contains(&id, &key()), "and its memory forgotten");
}

/// Register / drop / remember racing on one run id from several threads ends
/// (no lock-order deadlock) and leaves nothing behind.
#[test]
fn racing_registrations_and_answers_finish_and_leave_nothing() {
    let (runs, id) = (new_broker_runs(), run_id("race"));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    for _ in 0..4 {
        let (runs, id, done_tx) = (runs.clone(), id.clone(), done_tx.clone());
        std::thread::spawn(move || {
            for _ in 0..200 {
                let guard = BrokerRunGuard::register(runs.clone(), id.clone(), ctx("r"));
                let ended = runs.lock().unwrap().get(&id).and_then(|c| c.ended.clone());
                remember_for_run(&runs, &id, ended.as_ref(), key());
                let _ = run_memory::contains(&id, &key());
                drop(guard);
            }
            done_tx.send(()).unwrap();
        });
    }
    drop(done_tx);
    for _ in 0..4 {
        done_rx.recv_timeout(Duration::from_secs(30)).expect("a racing thread finished");
    }
    assert!(!runs.lock().unwrap().contains_key(&id));
    assert!(!run_memory::contains(&id, &key()));
}
