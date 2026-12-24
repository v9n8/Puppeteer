//! A history replay of a live run while its buffer is being flushed: the flush
//! epoch keeps a line the write already put in the file from coming twice.

use super::*;
use crate::remote::replay_live::replay_lines;
use std::sync::Arc;
use std::time::Duration;

/// Every wait in these tests ends: a broken flush must fail the test, not hang it.
const BOUND: Duration = Duration::from_secs(10);

fn tmp_log() -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("puppeteer-log-replay-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    (dir.join("r.log"), dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flush_in_progress_is_replayed_once() {
    let (path, dir) = tmp_log();
    std::fs::write(&path, "old\n").unwrap();
    let buf = Arc::new(Mutex::new(LogBuf::new()));
    buf.lock().await.push_str("a\nb\n");
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let file = path.clone();
    let flusher = tokio::spawn({
        let buf = buf.clone();
        async move {
            flush_with(&buf, false, move |text| {
                use std::io::Write;
                std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(text.as_bytes()).unwrap();
                // The bytes are in the file and still in the buffer until the test lets go.
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(BOUND).is_ok()
            })
            .await
        }
    });
    tokio::task::spawn_blocking(move || started_rx.recv_timeout(BOUND)).await.unwrap().expect("the write started");
    assert_eq!(buf.lock().await.flush_epoch() % 2, 1, "odd while the write may be landing");
    buf.lock().await.push_str("c\n");

    // Mid-write the replay cannot tell what landed: the file alone, nothing twice.
    let during = tokio::time::timeout(BOUND, replay_lines(path.clone(), &buf)).await.expect("bounded retries");
    assert_eq!(during, ["old", "a", "b"]);

    release_tx.send(()).unwrap();
    let chunk = tokio::time::timeout(BOUND, flusher).await.expect("the flush ends").unwrap();
    assert_eq!(chunk.text, "a\nb\n");
    assert_eq!(buf.lock().await.flush_epoch() % 2, 0);
    // Once it landed: the file, then the line written meanwhile, each once.
    assert_eq!(replay_lines(path.clone(), &buf).await, ["old", "a", "b", "c"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_flush_leaves_the_epoch_even_and_the_lines_unwritten() {
    let buf = Mutex::new(LogBuf::new());
    buf.lock().await.push_str("a\nb\nunfinished");
    flush_with(&buf, false, |_| false).await;
    let (epoch, text) = buf.lock().await.unwritten();
    assert_eq!((epoch, text.as_str()), (2, "a\nb\n"));
}
