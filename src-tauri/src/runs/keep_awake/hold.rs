//! The keep-awake hold as a small state machine over an OS backend, so the
//! take / re-take / release rules are tested on every OS with a fake.
//!
//! Only `std` here (no `crate::` paths): the Windows check crate includes this
//! file as it is.

use std::future::Future;

/// One OS way of holding idle sleep off.
pub trait Backend {
    type Hold: Send;
    /// Take the OS hold. `Err` says why not (tool missing, OS refused).
    fn take(&self) -> Result<Self::Hold, String>;
    /// The hold still stands (its process / thread has not ended).
    fn holds(&self, hold: &mut Self::Hold) -> bool;
    /// Let go of the hold.
    fn release(&self, hold: Self::Hold) -> impl Future<Output = ()> + Send;
}

/// Something worth one log line.
#[derive(Debug, PartialEq, Eq)]
pub struct Warning {
    pub event: &'static str,
    pub reason: String,
}

pub struct Keeper<B: Backend> {
    backend: B,
    hold: Option<B::Hold>,
    /// A failure was already logged and no hold has stood a whole tick since:
    /// a box that can never hold (no `systemd-inhibit`, logind refuses) logs
    /// once, not every tick.
    failing: bool,
}

impl<B: Backend> Keeper<B> {
    pub fn new(backend: B) -> Self {
        Self { backend, hold: None, failing: false }
    }

    #[cfg(test)]
    fn is_holding(&self) -> bool {
        self.hold.is_some()
    }

    /// One look: drop a hold that ended by itself, take one when wanted and
    /// none stands (so a hold killed by hand is taken up again), let go when
    /// not wanted.
    pub async fn tick(&mut self, want: bool) -> Option<Warning> {
        let mut warning = None;
        if let Some(hold) = self.hold.as_mut() {
            if self.backend.holds(hold) {
                self.failing = false;
            } else {
                self.hold = None;
                warning = self.note("keep_awake_hold_ended", "the hold ended by itself".to_string());
            }
        }
        if want && self.hold.is_none() {
            match self.backend.take() {
                Ok(hold) => self.hold = Some(hold),
                Err(reason) => warning = warning.or(self.note("keep_awake_spawn_failed", reason)),
            }
        } else if !want {
            if let Some(hold) = self.hold.take() {
                self.backend.release(hold).await;
            }
        }
        warning
    }

    fn note(&mut self, event: &'static str, reason: String) -> Option<Warning> {
        if self.failing {
            return None;
        }
        self.failing = true;
        Some(Warning { event, reason })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Counters behind `Arc`s so the test keeps a view after the keeper takes
    /// the fake, and atomics so `release`'s future is `Send`.
    #[derive(Clone, Default)]
    struct Fake {
        takes: Arc<AtomicUsize>,
        releases: Arc<AtomicUsize>,
        /// `take` fails while set.
        refuse: Arc<AtomicBool>,
        /// Holds end by themselves while set.
        dying: Arc<AtomicBool>,
    }

    impl Backend for Fake {
        type Hold = ();

        fn take(&self) -> Result<(), String> {
            if self.refuse.load(Ordering::SeqCst) {
                return Err("tool missing".into());
            }
            self.takes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn holds(&self, _hold: &mut ()) -> bool {
            !self.dying.load(Ordering::SeqCst)
        }

        fn release(&self, _hold: ()) -> impl Future<Output = ()> + Send {
            let releases = self.releases.clone();
            async move {
                releases.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    fn count(c: &AtomicUsize) -> usize {
        c.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn the_hold_is_taken_once_while_wanted_and_let_go_when_not() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        for _ in 0..3 {
            assert_eq!(keeper.tick(true).await, None);
        }
        assert_eq!(count(&fake.takes), 1);
        assert!(keeper.is_holding());

        assert_eq!(keeper.tick(false).await, None);
        assert_eq!(count(&fake.releases), 1);
        assert!(!keeper.is_holding());

        keeper.tick(false).await;
        assert_eq!((count(&fake.takes), count(&fake.releases)), (1, 1));
    }

    #[tokio::test]
    async fn a_hold_that_ended_by_itself_is_taken_again() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        keeper.tick(true).await;
        fake.dying.store(true, Ordering::SeqCst);
        let warning = keeper.tick(true).await.unwrap();
        assert_eq!(warning.event, "keep_awake_hold_ended");
        assert_eq!(count(&fake.takes), 2);
        assert!(keeper.is_holding());
        // A dead hold is not "released": nothing is left to let go of.
        assert_eq!(count(&fake.releases), 0);
    }

    #[tokio::test]
    async fn a_failing_take_is_logged_once_per_streak() {
        let fake = Fake::default();
        let mut keeper = Keeper::new(fake.clone());
        fake.refuse.store(true, Ordering::SeqCst);
        let mut warnings = Vec::new();
        for _ in 0..5 {
            warnings.extend(keeper.tick(true).await);
        }
        assert_eq!(warnings, [Warning { event: "keep_awake_spawn_failed", reason: "tool missing".into() }]);
        assert!(!keeper.is_holding());

        // The tool comes back; a hold that stands a whole tick ends the streak.
        fake.refuse.store(false, Ordering::SeqCst);
        assert_eq!(keeper.tick(true).await, None);
        assert_eq!(keeper.tick(true).await, None);

        // It fails again: a new streak, a new line (and the re-take fails too).
        fake.dying.store(true, Ordering::SeqCst);
        fake.refuse.store(true, Ordering::SeqCst);
        let warning = keeper.tick(true).await.unwrap();
        assert_eq!(warning.event, "keep_awake_hold_ended");
        assert_eq!(keeper.tick(true).await, None);
    }

    #[tokio::test]
    async fn a_hold_that_always_ends_at_once_is_logged_once_and_retried() {
        // Linux without logind: `systemd-inhibit` starts, then exits at once.
        let fake = Fake::default();
        fake.dying.store(true, Ordering::SeqCst);
        let mut keeper = Keeper::new(fake.clone());
        let mut warnings = Vec::new();
        for _ in 0..5 {
            warnings.extend(keeper.tick(true).await);
        }
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].event, "keep_awake_hold_ended");
        assert_eq!(count(&fake.takes), 5);
    }
}
