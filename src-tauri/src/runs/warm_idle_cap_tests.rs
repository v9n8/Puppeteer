//! The cap on parked processes: one park over it closes the oldest other one.

use super::*;
use std::time::Instant;

#[test]
fn the_cap_comes_from_the_env_or_is_four() {
    assert_eq!(max_from(None), 4);
    assert_eq!(max_from(Some("6")), 6);
    assert_eq!(max_from(Some(" 6 ")), 6);
    assert_eq!(max_from(Some("1")), 1);
    for invalid in ["0", "-1", "x", "", "4.5", "+", "99999999999999999999999"] {
        assert_eq!(max_from(Some(invalid)), 4, "{invalid:?}");
    }
}

/// The oldest go first; a tie on the park time goes to the lower generation.
#[test]
fn the_oldest_go_first() {
    let t = Instant::now();
    let slot = |id: &str| (1, id.to_string());
    let others = || vec![(t, 9, slot("c")), (t + Duration::from_millis(5), 2, slot("d")), (t, 3, slot("b"))];
    assert_eq!(over_cap(others(), 4), Vec::<(usize, String)>::new(), "three and the new one fit");
    assert_eq!(over_cap(others(), 3), vec![slot("b")]);
    assert_eq!(over_cap(others(), 2), vec![slot("b"), slot("c")]);
    assert_eq!(over_cap(others(), 1), vec![slot("b"), slot("c"), slot("d")], "only the new one stays");
}

/// Parks `count` runs `wi-cap-<i>` in order, oldest first.
async fn park_runs(registry: &RunRegistry, count: usize) -> Vec<(u64, Echo, u64)> {
    let mut runs = Vec::new();
    for i in 0..count {
        runs.push(parked(registry, &format!("wi-cap-{i}")).await);
    }
    runs
}

#[tokio::test]
async fn one_park_over_the_cap_closes_the_oldest() {
    let _serial = serial().await;
    discard_all();
    let registry = crate::runs::new_registry();
    // The cap a dev shell may have set, not a literal 4.
    let n = max_parked();
    let mut runs = park_runs(&registry, n + 1).await;
    let (oldest, oldest_echo, oldest_token) = &mut runs[0];
    assert!(!is_parked_run("wi-cap-0") && !is_parked(*oldest), "the oldest left the table");
    assert!(exits(oldest_echo).await, "the oldest closed");
    // Its idle deadline finds nothing, and its drain ends without a word.
    expire(*oldest, *oldest_token);
    assert!(take_quiet(*oldest), "the evicted drain stays quiet");
    for (i, (generation, echo, _)) in runs.iter_mut().enumerate().skip(1) {
        assert!(is_parked_run(&format!("wi-cap-{i}")) && is_parked(*generation), "run {i} stays parked");
        assert!(still_runs(echo).await, "run {i} still runs");
    }
    discard_all();
}

/// Several over the cap at once all go, oldest first, each logged.
#[tokio::test]
async fn a_lower_cap_closes_every_extra_process() {
    let _serial = serial().await;
    discard_all();
    let registry = crate::runs::new_registry();
    let mut runs = park_runs(&registry, 2).await;
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let (generation, mut echo) = live(&registry, "wi-cap-last").await;
    let stdin = registry.lock().await.get_mut("wi-cap-last").unwrap().stdin.take().unwrap();
    park_capped(&registry, "wi-cap-last", generation, stdin, 1).await.expect("parked");
    for (i, (old, old_echo, _)) in runs.iter_mut().enumerate() {
        assert!(!is_parked(*old), "run {i} closed");
        assert!(exits(old_echo).await, "run {i} exited");
    }
    assert!(is_parked(generation) && still_runs(&mut echo).await, "the new one stays");
    let log = lines.text();
    assert_eq!(log.matches("warm_evicted").count(), 2, "{log}");
    assert!(log.contains("run_id=wi-cap-0") && log.contains("run_id=wi-cap-1") && log.contains("parked=3"), "{log}");
    discard_all();
}

#[tokio::test]
async fn a_leased_process_neither_counts_nor_closes() {
    let _serial = serial().await;
    discard_all();
    let registry = crate::runs::new_registry();
    let n = max_parked();
    let (leased, mut leased_echo, _) = parked(&registry, "wi-cap-leased").await;
    let lease = lease(&registry, "wi-cap-leased").await.expect("leased");
    let mut runs = park_runs(&registry, n).await;
    assert!(runs.iter().all(|(generation, _, _)| is_parked(*generation)), "a leased process does not count");
    let (newest, mut newest_echo, _) = parked(&registry, &format!("wi-cap-{n}")).await;
    let (oldest, oldest_echo, _) = &mut runs[0];
    assert!(!is_parked(*oldest), "the oldest held one closes, not the leased one");
    assert!(exits(oldest_echo).await);
    assert!(is_parked_run("wi-cap-leased") && is_parked(leased), "the leased one keeps its slot");
    assert!(still_runs(&mut leased_echo).await, "the leased one still runs");
    assert!(is_parked(newest) && still_runs(&mut newest_echo).await);
    drop(lease);
    discard_all();
}

/// A resume waiting for the park's `run:done` gets nothing once the cap closed
/// that process: it spawns a new one, never takes the closed one.
#[tokio::test]
async fn a_lease_waiting_on_an_evicted_process_gets_none() {
    let _serial = serial().await;
    discard_all();
    let registry = crate::runs::new_registry();
    let (generation, mut echo) = live(&registry, "wi-cap-waiting").await;
    let stdin = registry.lock().await.get_mut("wi-cap-waiting").unwrap().stdin.take().unwrap();
    park(&registry, "wi-cap-waiting", generation, stdin).await.expect("parked");
    let n = max_parked();
    let _runs = park_runs(&registry, n - 1).await;
    // Waiting from just before the park that evicts, well within `ANNOUNCE_WAIT`.
    let waiting = {
        let registry = registry.clone();
        tokio::spawn(async move { lease(&registry, "wi-cap-waiting").await.is_some() })
    };
    tokio::task::yield_now().await;
    let _last = parked(&registry, &format!("wi-cap-{}", n - 1)).await;
    // The drain's `run:done` follows the park (`drain_warm`): a slot still
    // holding its process would be leased now.
    announced(generation);
    assert!(!waiting.await.unwrap(), "no lease");
    assert!(!is_parked(generation) && exits(&mut echo).await, "the cap closed it");
    discard_all();
}

#[tokio::test]
async fn parking_the_same_run_again_evicts_no_other() {
    let _serial = serial().await;
    discard_all();
    let registry = crate::runs::new_registry();
    let n = max_parked();
    let mut runs = park_runs(&registry, n).await;
    let (again, mut again_echo, _) = parked(&registry, "wi-cap-0").await;
    let (replaced, replaced_echo, _) = &mut runs[0];
    assert!(!is_parked(*replaced), "the run's own older process is replaced");
    assert!(exits(replaced_echo).await);
    assert!(is_parked(again) && still_runs(&mut again_echo).await);
    for (i, (generation, echo, _)) in runs.iter_mut().enumerate().skip(1) {
        assert!(is_parked_run(&format!("wi-cap-{i}")) && is_parked(*generation), "run {i} stays parked");
        assert!(still_runs(echo).await, "run {i} still runs");
    }
    discard_all();
}
