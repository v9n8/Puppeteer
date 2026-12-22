//! Readers of a run log against a Rewind cutting it (TU-09).
//!
//! A side chat copies its main session's log without taking the run claim (the
//! session may be running, and a claim closes its warm process), so the claim no
//! longer keeps a Rewind away from the copy. Here a Rewind's cut waits until the
//! readers of that log are done, and a read asked for while a cut is in progress
//! is refused (`source_busy`): a copy is made from the whole log or the cut one,
//! never from a log half cut. Appends need no guard: a reader copies a length it
//! pinned before.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Default)]
struct Use {
    readers: usize,
    cuts: usize,
}

fn uses() -> &'static Mutex<HashMap<String, Use>> {
    static USES: OnceLock<Mutex<HashMap<String, Use>>> = OnceLock::new();
    USES.get_or_init(Default::default)
}

fn with<T>(run_id: &str, f: impl FnOnce(&mut Use) -> T) -> T {
    let mut map = uses().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(run_id.to_string()).or_default();
    let out = f(entry);
    if entry.readers == 0 && entry.cuts == 0 {
        map.remove(run_id);
    }
    out
}

/// Held while a log is read for a copy.
pub(crate) struct ReadGuard {
    run_id: String,
}

impl Drop for ReadGuard {
    fn drop(&mut self) {
        with(&self.run_id, |u| u.readers = u.readers.saturating_sub(1));
    }
}

/// Held while a Rewind cuts a log.
pub(crate) struct CutGuard {
    run_id: String,
}

impl Drop for CutGuard {
    fn drop(&mut self) {
        with(&self.run_id, |u| u.cuts = u.cuts.saturating_sub(1));
    }
}

/// Read `run_id`'s log; refused while a cut of it is in progress.
pub(crate) fn read(run_id: &str) -> Result<ReadGuard, &'static str> {
    with(run_id, |u| {
        if u.cuts > 0 {
            return Err("source_busy");
        }
        u.readers += 1;
        Ok(ReadGuard { run_id: run_id.to_string() })
    })
}

/// Cut `run_id`'s log once no reader holds it; None while one does. Tests only:
/// Rewind waits for readers with `cut`.
#[cfg(test)]
pub(crate) fn try_cut(run_id: &str) -> Option<CutGuard> {
    with(run_id, |u| {
        if u.readers > 0 {
            return None;
        }
        u.cuts += 1;
        Some(CutGuard { run_id: run_id.to_string() })
    })
}

/// Cut `run_id`'s log: new reads are refused at once, and this waits for the
/// readers already copying it (a copy takes moments, not turns).
pub(crate) async fn cut(run_id: &str) -> CutGuard {
    let guard = with(run_id, |u| {
        u.cuts += 1;
        CutGuard { run_id: run_id.to_string() }
    });
    while with(run_id, |u| u.readers) > 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    guard
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_refused_while_a_cut_runs() {
        let cut = try_cut("lr-a").unwrap();
        assert_eq!(read("lr-a").err(), Some("source_busy"));
        assert!(read("lr-other").is_ok(), "another run's log is not affected");
        drop(cut);
        assert!(read("lr-a").is_ok());
    }

    #[test]
    fn a_cut_waits_for_the_readers() {
        let first = read("lr-b").unwrap();
        let second = read("lr-b").unwrap();
        assert!(try_cut("lr-b").is_none());
        drop(first);
        assert!(try_cut("lr-b").is_none(), "one reader is still copying");
        drop(second);
        assert!(try_cut("lr-b").is_some());
    }

    #[tokio::test]
    async fn the_async_cut_blocks_new_reads_and_ends_when_the_reader_is_done() {
        let reader = read("lr-c").unwrap();
        let cutting = tokio::spawn(async { cut("lr-c").await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!cutting.is_finished(), "waits for the reader");
        assert_eq!(read("lr-c").err(), Some("source_busy"), "no new read once the cut is asked for");
        drop(reader);
        let guard = cutting.await.unwrap();
        drop(guard);
        assert!(read("lr-c").is_ok());
    }
}
