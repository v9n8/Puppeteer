//! Per-run sidecar input: a single task owns the sidecar's stdin and writes
//! queued NDJSON lines one at a time, each fully, in order.
//!
//! Why a task instead of writing from the caller: a write blocks once the pipe
//! is full (the sidecar stopped reading). Cancelling such a write on a timeout
//! can leave half a JSON line in the pipe, and closing stdin to recover would
//! end the session (the codex sidecar treats EOF as "shut down"). So nothing is
//! ever cancelled or closed because of a timeout here:
//! * callers enqueue and wait for an ack with a timeout; on timeout they get
//!   `SendOutcome::Queued`: their line stays queued and is written later, in
//!   order, so they carry on as if it were written;
//! * a write stuck for long raises a notice (via the stall hook) and clears it
//!   once it completes;
//! * the input closes only explicitly — when every `SidecarInput` handle is
//!   dropped (end of turn, cancel, stop) — and only after the queue is drained.

use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

/// How long a caller waits for its line to be written before giving up waiting.
pub const ACK_TIMEOUT: Duration = Duration::from_secs(30);
/// A single write blocked this long raises the "not reading its input" notice.
pub const STALL_NOTICE_AFTER: Duration = Duration::from_secs(30);

// A `Queued` line never reaches the user as an error, so the stall notice is
// the only sign the session is slow to read. It fires when one write has been
// blocked that long; a reader that is slow but still moving (several lines each
// taking a while) can make a send give up waiting without it.
const _: () = assert!(STALL_NOTICE_AFTER.as_secs() <= ACK_TIMEOUT.as_secs());

/// What became of a line handed to [`SidecarInput::send`]. Both mean "accepted
/// for in-order delivery": callers do all their post-write bookkeeping on
/// either. `Queued`: not written within the ack timeout (the sidecar is not
/// reading; the stall hook raises the notice), still queued and written in
/// order later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Written,
    Queued,
}

const NOT_ACCEPTING: &str = "run is not accepting input";
const WRITE_FAILED: &str = "write stdin: ";

/// Whether `err` from [`SidecarInput::send`] / [`SidecarInput::queue`] means
/// the sidecar's input is dead (it exited): no later line can reach it either.
pub fn is_closed_input(err: &str) -> bool {
    err == NOT_ACCEPTING || err.starts_with(WRITE_FAILED)
}

/// Called with `true` when a write has been blocked for `STALL_NOTICE_AFTER`,
/// and with `false` once that write completed.
pub type StallHook = Box<dyn Fn(bool) + Send + Sync>;

struct WriteReq {
    line: String,
    ack: oneshot::Sender<Result<(), String>>,
}

/// Handle to a run's input writer. Cheap to clone; the input closes (EOF to
/// the sidecar, after all queued lines) once the last handle is dropped.
#[derive(Clone)]
pub struct SidecarInput {
    tx: mpsc::UnboundedSender<WriteReq>,
    ack_timeout: Duration,
}

impl SidecarInput {
    pub fn spawn<W>(pipe: W, on_stall: StallHook) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::spawn_with(pipe, on_stall, STALL_NOTICE_AFTER)
    }

    fn spawn_with<W>(mut pipe: W, on_stall: StallHook, stall_after: Duration) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<WriteReq>();
        tokio::spawn(async move {
            // Once a write fails the pipe is dead (the sidecar exited); later
            // lines fail fast with the same error.
            let mut broken: Option<String> = None;
            while let Some(req) = rx.recv().await {
                if let Some(err) = &broken {
                    let _ = req.ack.send(Err(err.clone()));
                    continue;
                }
                let write = async {
                    pipe.write_all(req.line.as_bytes()).await?;
                    pipe.flush().await
                };
                tokio::pin!(write);
                let mut stalled = false;
                let res = loop {
                    tokio::select! {
                        r = &mut write => break r,
                        _ = tokio::time::sleep(stall_after), if !stalled => {
                            stalled = true;
                            on_stall(true);
                        }
                    }
                };
                if stalled {
                    on_stall(false);
                }
                let res = res.map_err(|e| format!("{WRITE_FAILED}{e}"));
                if let Err(e) = &res {
                    broken = Some(e.clone());
                }
                let _ = req.ack.send(res);
            }
            // Every handle dropped: the queue is drained, close the pipe (EOF).
            drop(pipe);
        });
        Self { tx, ack_timeout: ACK_TIMEOUT }
    }

    /// Shorter ack timeout, so tests see `Queued` without waiting 30 s.
    #[cfg(test)]
    pub(crate) fn with_ack_timeout(mut self, ack_timeout: Duration) -> Self {
        self.ack_timeout = ack_timeout;
        self
    }

    /// Queue `line` without waiting for it to be written (fire-and-forget; a
    /// stuck write still raises the stall notice). Errors only if the input is
    /// already closed.
    pub fn queue(&self, line: String) -> Result<(), String> {
        let (ack, _) = oneshot::channel();
        self.tx
            .send(WriteReq { line, ack })
            .map_err(|_| NOT_ACCEPTING.to_string())
    }

    /// Queue `line` and wait (up to the ack timeout) until it has been written.
    /// On timeout the line stays queued and will still be delivered in order:
    /// `Ok(Queued)`. `Err` only when it never will be: the input is closed or
    /// the write failed.
    pub async fn send(&self, line: String) -> Result<SendOutcome, String> {
        let (ack, done) = oneshot::channel();
        self.tx
            .send(WriteReq { line, ack })
            .map_err(|_| NOT_ACCEPTING.to_string())?;
        match tokio::time::timeout(self.ack_timeout, done).await {
            Ok(Ok(res)) => res.map(|()| SendOutcome::Written),
            Ok(Err(_)) => Err(NOT_ACCEPTING.to_string()),
            Err(_) => Ok(SendOutcome::Queued),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::AsyncReadExt;

    fn recorder() -> (StallHook, Arc<Mutex<Vec<bool>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        (Box::new(move |v| s.lock().unwrap().push(v)), seen)
    }

    // The sidecar doesn't read for a while: the caller stops waiting and is
    // told the line is queued (not failed), and nothing is closed or cut — a
    // later line is queued behind it, and once the sidecar reads, it receives
    // both lines whole and in order, then EOF on close.
    #[tokio::test]
    async fn ack_timeout_reports_queued_and_keeps_order() {
        // A small pipe so a large line blocks until the reader starts.
        let (writer, mut reader) = tokio::io::duplex(1024);
        let (hook, stalls) = recorder();
        let input = SidecarInput::spawn_with(writer, hook, Duration::from_millis(100))
            .with_ack_timeout(Duration::from_millis(200));

        let big = format!(
            "{{\"type\":\"prompt\",\"text\":\"{}\"}}\n",
            "a".repeat(200_000)
        );
        assert_eq!(input.send(big.clone()).await, Ok(SendOutcome::Queued));

        // Queued behind the stuck write; must not overtake or interleave it.
        let input2 = input.clone().with_ack_timeout(Duration::from_secs(5));
        let second = tokio::spawn(async move { input2.send("{\"type\":\"end\"}\n".to_string()).await });

        // The sidecar starts reading again.
        let mut got = Vec::new();
        let read = tokio::spawn(async move {
            reader.read_to_end(&mut got).await.unwrap();
            got
        });
        assert_eq!(second.await.unwrap(), Ok(SendOutcome::Written));
        assert_eq!(*stalls.lock().unwrap(), vec![true, false]);

        // Explicit close: drop every handle → EOF after the queue drained.
        drop(input);
        let got = tokio::time::timeout(Duration::from_secs(5), read)
            .await
            .expect("EOF after close")
            .unwrap();
        let expected = format!("{}{{\"type\":\"end\"}}\n", big);
        assert_eq!(String::from_utf8(got).unwrap(), expected);
    }

    // Fast path: no stall notice, immediate ack.
    #[tokio::test]
    async fn healthy_write_acks_without_notice() {
        let (writer, mut reader) = tokio::io::duplex(64 * 1024);
        let (hook, stalls) = recorder();
        let input = SidecarInput::spawn_with(writer, hook, Duration::from_millis(100));
        assert_eq!(input.send("{\"x\":1}\n".to_string()).await, Ok(SendOutcome::Written));
        drop(input);
        let mut got = String::new();
        reader.read_to_string(&mut got).await.unwrap();
        assert_eq!(got, "{\"x\":1}\n");
        assert!(stalls.lock().unwrap().is_empty());
    }

    // The sidecar is gone (pipe closed): the error is reported, and later lines
    // fail fast instead of hanging.
    #[tokio::test]
    async fn dead_pipe_fails_fast() {
        let (writer, reader) = tokio::io::duplex(64);
        drop(reader);
        let (hook, _) = recorder();
        let input = SidecarInput::spawn_with(writer, hook, Duration::from_secs(5));
        assert!(input.send("a\n".to_string()).await.unwrap_err().starts_with("write stdin:"));
        let later = input.send("b\n".to_string()).await.unwrap_err();
        assert!(later.starts_with("write stdin:") && is_closed_input(&later));
    }

    // Nothing will ever write the line (the writer task is gone): a failure,
    // never `Queued`.
    #[tokio::test]
    async fn closed_channel_fails() {
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        let input = SidecarInput { tx, ack_timeout: Duration::from_millis(50) };
        assert_eq!(input.send("a\n".to_string()).await, Err(NOT_ACCEPTING.to_string()));
        assert_eq!(input.queue("b\n".to_string()), Err(NOT_ACCEPTING.to_string()));
        assert!(is_closed_input(NOT_ACCEPTING) && !is_closed_input("run not active"));
    }
}

#[cfg(test)]
#[path = "stdin_writer_queued_tests.rs"]
pub(crate) mod queued_tests;
