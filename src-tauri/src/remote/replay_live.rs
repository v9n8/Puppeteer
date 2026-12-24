//! A live run's history replay also takes the log lines its buffer has not
//! written to the file yet, so the Controller does not lose up to one flush
//! tick (500 ms) of a run that is streaming while it loads.

use crate::remote::replay_slim;
use crate::runs::{LogBuf, RunRegistry};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

/// The run's log buffer when the run is live; None replays the file only.
pub type LiveLog = Option<Arc<Mutex<LogBuf>>>;

/// The run's buffer, when the run is live in the registry (not finished or mirrored).
pub async fn live_log(registry: &RunRegistry, run_id: &str) -> LiveLog {
    registry.lock().await.get(run_id).map(|h| h.log_buf.clone())
}

/// Reads tried while a flush is writing, before falling back to the file alone.
const ATTEMPTS: usize = 4;
const RETRY: Duration = Duration::from_millis(5);

async fn read(path: PathBuf) -> (Vec<String>, bool) {
    tokio::task::spawn_blocking(move || replay_slim::log_tail_ends(&path)).await.unwrap_or_default()
}

/// The replay's raw lines, oldest first: the file's tail, then the unwritten
/// lines. The file is read between two equal even flush epochs, so it holds
/// exactly the log before the unwritten lines: no line twice, none missing.
/// A flush that stays mid-write leaves the file alone, as before.
pub(crate) async fn replay_lines(path: PathBuf, buf: &Mutex<LogBuf>) -> Vec<String> {
    let mut last = None;
    for _ in 0..ATTEMPTS {
        let before = buf.lock().await.flush_epoch();
        if before % 2 == 1 {
            tokio::time::sleep(RETRY).await;
            continue;
        }
        let (lines, ends_with_newline) = read(path.clone()).await;
        let (after, unwritten) = buf.lock().await.unwritten();
        if after == before {
            return replay_slim::with_unwritten(lines, ends_with_newline, &unwritten);
        }
        last = Some(lines);
    }
    tracing::debug!(event = "replay_unwritten_skipped");
    match last {
        Some(lines) => lines,
        None => read(path).await.0,
    }
}

/// The replay of `path` (plus the live buffer): lines sent, and their batches.
pub(crate) async fn replay_batches(path: PathBuf, log: LiveLog) -> (usize, Vec<Vec<String>>) {
    // Slimming parses every line: CPU work, off the async runtime.
    let Some(buf) = log else {
        return tokio::task::spawn_blocking(move || replay_slim::replay_batches(&path)).await.unwrap_or_default();
    };
    let lines = replay_lines(path, &buf).await;
    tokio::task::spawn_blocking(move || replay_slim::replay_batches_of(lines)).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::replay_slim::{REPLAY_BUDGET_BYTES, REPLAY_MAX_LINES};

    fn tmp_log(text: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("puppeteer-replay-live-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.log");
        std::fs::write(&path, text).unwrap();
        (path, dir)
    }

    fn buffer(text: &str) -> Arc<Mutex<LogBuf>> {
        let mut b = LogBuf::new();
        b.push_str(text);
        Arc::new(Mutex::new(b))
    }

    #[tokio::test]
    async fn a_live_run_replays_the_file_then_its_unwritten_lines() {
        let (path, dir) = tmp_log("a\nb\n");
        // `e` is not a whole line yet: it stays out.
        assert_eq!(replay_lines(path, &buffer("c\nd\ne")).await, ["a", "b", "c", "d"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_torn_append_is_not_replayed_twice() {
        // A failed append left `b` half written; the buffer still holds it whole.
        let (path, dir) = tmp_log("a\nb");
        assert_eq!(replay_lines(path, &buffer("b\nc\n")).await, ["a"]);
        let _ = std::fs::remove_dir_all(dir);
        // The torn prefix can hold whole lines of the failed chunk too: none comes twice.
        let (path, dir) = tmp_log("x\na\nb\nc");
        assert_eq!(replay_lines(path, &buffer("a\nb\nc\nd\n")).await, ["x", "a", "b"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_run_not_in_the_registry_replays_the_file_only() {
        let (path, dir) = tmp_log("a\nb");
        assert!(live_log(&crate::runs::new_registry(), "r1").await.is_none());
        let today = replay_slim::replay_batches(&path);
        assert_eq!(replay_batches(path.clone(), None).await, today);
        // A live run with nothing unwritten replays the same lines too.
        assert_eq!(replay_batches(path, Some(buffer(""))).await, today);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_limits_apply_to_the_combined_lines() {
        let file: String = (0..1995).map(|i| format!("f-{i}\n")).collect();
        let unwritten: String = (0..10).map(|i| format!("u-{i}\n")).collect();
        let (path, dir) = tmp_log(&file);
        let lines = replay_lines(path, &buffer(&unwritten)).await;
        assert_eq!(lines.len(), REPLAY_MAX_LINES);
        assert_eq!((lines[0].as_str(), lines[REPLAY_MAX_LINES - 1].as_str()), ("f-5", "u-9"));
        let _ = std::fs::remove_dir_all(dir);

        // Over the byte budget, newest last line over the string cap: as a file holding it all.
        let big: String =
            (0..40).map(|i| format!("{{\"type\":\"user\",\"i\":{i},\"s\":\"{}\"}}\n", "y".repeat(60 * 1024))).collect();
        let unwritten = format!("{big}{{\"type\":\"user\",\"s\":\"{}\"}}\n", "x".repeat(70 * 1024));
        let (path, dir) = tmp_log("a\n");
        let (whole, whole_dir) = tmp_log(&format!("a\n{unwritten}"));
        let (sent, batches) = replay_batches(path, Some(buffer(&unwritten))).await;
        assert_eq!((sent, batches.clone()), replay_slim::replay_batches(&whole));
        assert!(sent < 42, "the oldest lines are over the budget");
        let kept: Vec<String> = batches.into_iter().flatten().collect();
        assert!(kept.iter().map(String::len).sum::<usize>() <= REPLAY_BUDGET_BYTES);
        assert!(kept.last().unwrap().contains("…[truncated"));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(whole_dir);
    }
}
