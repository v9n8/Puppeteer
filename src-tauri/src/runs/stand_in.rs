//! Stand-in "sidecar" processes for tests, the same on every OS: Node runs
//! where `cat` / `sleep` do not (Windows), and every CI Rust leg sets it up.
//! A missing `node` panics rather than skips, so no test passes unseen.

use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

/// Lines the echo stand-in writes back.
pub(crate) type Echo = tokio::io::Lines<BufReader<tokio::process::ChildStdout>>;

fn node(script: &str) -> Command {
    let mut cmd = Command::new("node");
    cmd.arg("-e").arg(script).kill_on_drop(true);
    cmd
}

/// A child that writes back each line it reads, like `cat`, and ends when its
/// stdin closes. Returned once Node is up, so its start-up never counts
/// against a test's own timeout. The child's stdin is left in place.
pub(crate) async fn spawn_echo() -> (Child, Echo) {
    let mut child = node("process.stdout.write('ready\\n');process.stdin.pipe(process.stdout)")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node on PATH");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let ready = tokio::time::timeout(Duration::from_secs(20), lines.next_line())
        .await
        .expect("the echo stand-in started")
        .unwrap();
    assert_eq!(ready.as_deref(), Some("ready"));
    (child, lines)
}

/// A child that reads its stdin and never answers, like `cat` with stdout unread.
pub(crate) fn sink() -> Command {
    let mut cmd = node("process.stdin.resume()");
    cmd.stdin(Stdio::piped()).stdout(Stdio::null());
    cmd
}

/// A child that idles for 30 s, like `sleep 30`.
pub(crate) fn idle() -> Command {
    node("setTimeout(()=>{},30000)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn the_echo_writes_back_a_line() {
        let (mut child, mut echo) = spawn_echo().await;
        child.stdin.as_mut().unwrap().write_all(b"hello\n").await.unwrap();
        let line = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap();
        assert_eq!(line.as_deref(), Some("hello"));
        drop(child.stdin.take());
        let end = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap();
        assert_eq!(end, None, "ends when its stdin closes");
    }

    #[tokio::test]
    async fn the_idle_child_keeps_running() {
        let mut child = idle().spawn().expect("node on PATH");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(child.try_wait().unwrap().is_none());
    }

    #[tokio::test]
    async fn the_sink_takes_input_and_keeps_running() {
        let mut child = sink().spawn().expect("node on PATH");
        child.stdin.as_mut().unwrap().write_all(b"anything\n").await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(child.try_wait().unwrap().is_none());
    }
}
