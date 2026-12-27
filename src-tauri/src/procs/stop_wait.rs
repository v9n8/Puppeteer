//! The graceful phase of `terminate_blocking` on Unix: wait for the signalled
//! processes to exit, SIGKILL what is left at the deadline. `ps` and the
//! signals are passed in so the decision can be tested without real processes.

use std::time::{Duration, Instant};

/// Pids and process groups still ours.
pub(super) type Left = (Vec<u32>, Vec<u32>);

/// Polls `snapshot` every `poll` until nothing in `known` is left or `wait`
/// runs out; then calls `kill` with what is left. A failed `ps` (`None`) keeps
/// the set last verified and the wait goes on: giving up there would leave a
/// process that ignores SIGTERM running after Stop / Quit. So if the last poll
/// failed, the kill goes to that older set, a small pid-reuse window.
pub(super) fn wait_then_kill(
    mut known: Left,
    wait: Duration,
    poll: Duration,
    mut snapshot: impl FnMut() -> Option<Left>,
    mut kill: impl FnMut(&[u32], &[u32]),
) {
    let deadline = Instant::now() + wait;
    loop {
        std::thread::sleep(poll);
        if let Some(fresh) = snapshot() {
            known = fresh;
        }
        if known.0.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            kill(&known.0, &known.1);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `wait_then_kill` on scripted snapshots; returns every kill call.
    fn run(known: Left, wait: Duration, snaps: Vec<Option<Left>>) -> Vec<Left> {
        let mut snaps = snaps.into_iter();
        let mut kills = Vec::new();
        wait_then_kill(
            known,
            wait,
            Duration::from_millis(5),
            // Once the script ends, `ps` keeps failing.
            || snaps.next().flatten(),
            |p, g| kills.push((p.to_vec(), g.to_vec())),
        );
        kills
    }

    #[test]
    fn ps_failing_mid_wait_still_kills_the_last_known_set_at_the_deadline() {
        let kills = run(
            (vec![10, 11], vec![10]),
            Duration::from_millis(500),
            vec![Some((vec![10, 11], vec![10])), Some((vec![11], vec![]))],
        );
        assert_eq!(kills, vec![(vec![11], vec![])]);
    }

    #[test]
    fn ps_failing_on_every_poll_kills_the_initial_set_at_the_deadline() {
        let kills = run((vec![10, 11], vec![10]), Duration::from_millis(20), vec![]);
        assert_eq!(kills, vec![(vec![10, 11], vec![10])]);
    }

    #[test]
    fn everything_gone_before_the_deadline_kills_nothing() {
        let kills = run(
            (vec![10], vec![10]),
            Duration::from_secs(5),
            vec![None, Some((vec![], vec![]))],
        );
        assert!(kills.is_empty());
    }

    #[test]
    fn a_survivor_at_the_deadline_is_killed_with_the_fresh_set() {
        let left = || Some((vec![10, 11], vec![10]));
        let kills = run(
            (vec![10, 11, 12], vec![10]),
            Duration::from_millis(20),
            (0..100).map(|_| left()).collect(),
        );
        assert_eq!(kills, vec![(vec![10, 11], vec![10])]);
    }
}
