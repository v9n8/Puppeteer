//! What the drain (`sidecar::drain_sidecar`) checks while it still reads the
//! sidecar's pipes.
//!
//! A Stop, an account switch or a quota stop removes the run's entry and kills
//! its process; a resume may register the next generation. Either way this
//! drain's session is over, even when a descendant still holds stdout open, so
//! it stops waiting for EOF; and its late events no longer move a conductor's
//! turn state, which is keyed by run id only.

use std::collections::HashMap;

use tauri::{AppHandle, Manager};

use crate::runs::generation::RegistryGen;
use crate::runs::{RunHandles, RunRegistry};

/// The watchdog's exit check: the session is provably over when the drain's
/// own entry is gone (absent, or another generation's) or its process exited.
/// The drain then gives stdout `SIDECAR_EXIT_GRACE` to close.
pub(crate) fn session_over(reg: &mut HashMap<String, RunHandles>, run_id: &str, generation: u64) -> bool {
    reg.own_mut(run_id, generation)
        .is_none_or(|h| matches!(h.child.try_wait(), Ok(Some(_))))
}

/// A stderr read that ends the pipe for good: EOF only. A read error is not
/// one: `Lines` skips an invalid UTF-8 line, and to stop reading there would
/// leave the sidecar blocked on a full stderr pipe.
pub(crate) fn stderr_ended(line: &std::io::Result<Option<String>>) -> bool {
    matches!(line, Ok(None))
}

/// `then()` while the drain owns its run's generation; otherwise None, and
/// `then` is not called.
pub(crate) async fn owned<T>(registry: &RunRegistry, run_id: &str, generation: u64, then: impl FnOnce() -> Option<T>) -> Option<T> {
    let owns = registry.lock().await.own(run_id, generation).is_some();
    if owns {
        then()
    } else {
        None
    }
}

/// The conductor state, for a drain that still owns its generation: a killed
/// process' late `system init` or `result` starts or ends no conductor turn.
pub(crate) async fn conductor<'a>(
    app: &'a AppHandle,
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
) -> Option<tauri::State<'a, crate::conductor::ConductorState>> {
    owned(registry, run_id, generation, || app.try_state()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain_loop() -> String {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub async fn drain_sidecar(").unwrap()..];
        let body = &body[body.find("\n    loop {\n").unwrap()..];
        let body = &format!("{}{body}", concat!(include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs")).replace("\r\n", "\n"));
        body[..body.find("routing.close().await;").unwrap()].to_string()
    }

    #[test]
    fn only_eof_ends_stderr() {
        assert!(stderr_ended(&Ok(None)));
        assert!(!stderr_ended(&Ok(Some("warn".into()))));
        assert!(!stderr_ended(&Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "utf-8"))));
    }

    /// The drain needs a running app, so its wiring is checked in the source:
    /// the watchdog arms the exit deadline through `session_over`, and the
    /// stderr arm is disabled once stderr reached EOF.
    #[test]
    fn the_drain_stops_waiting_and_stops_polling_a_closed_stderr() {
        let body = drain_loop();
        assert!(body.contains(
            "if exit_deadline.is_none() && super::drain_watch::session_over(&mut *registry.lock().await, &run_id, generation) {"
        ));
        assert!(body.contains("line = stderr_reader.next_line(), if !stderr_done => {"));
        assert!(body.contains("stderr_done = super::drain_watch::stderr_ended(&line);"));
    }

    /// A stale drain's events reach the conductor only through `conductor`,
    /// which asks for the generation first.
    #[test]
    fn the_drain_reaches_the_conductor_only_while_it_owns_the_run() {
        let body = drain_loop();
        assert!(!body.contains("try_state::<crate::conductor::ConductorState>"), "unscoped conductor access");
        assert_eq!(body.matches("super::drain_watch::conductor(&app, &registry, &run_id, generation).await").count(), 3);
        for call in ["cst.turn_started(&run_id);", "cst.main_turn_began(&run_id);", "cst.notify_worker_turn_ended(", "cst.notify_conductor_turn_ended("] {
            assert!(body.contains(call), "{call}");
        }
    }

    // The stand-in sidecars are `sh`, `cat` and `sleep`, which Windows does not ship.
    #[cfg(unix)]
    mod live {
        use super::super::*;
        use crate::runs::bg_tasks::stop_tests::insert_live;
        use crate::runs::TurnGate;
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, BufReader, Lines};
        use tokio::process::ChildStdout;
        use tokio::time::Instant;

        const TICK: Duration = Duration::from_millis(50);
        const GRACE: Duration = Duration::from_millis(200);

        /// Registers `run_id` at `generation` with a sidecar whose stdout a
        /// background `sleep` also holds: killing the sidecar leaves it open.
        async fn held_stdout(registry: &RunRegistry, run_id: &str, generation: u64) -> (Lines<BufReader<ChildStdout>>, i32) {
            let _ = insert_live(registry, run_id, TurnGate::default()).await;
            let mut cmd = tokio::process::Command::new("sh");
            cmd.arg("-c")
                .arg("sleep 30 & echo up; exec cat")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .kill_on_drop(true);
            crate::runs::sidecar::detach_process_group(&mut cmd);
            let mut child = cmd.spawn().unwrap();
            let pgid = child.id().unwrap() as i32;
            let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
            // The holder is forked once `up` is out.
            assert_eq!(stdout.next_line().await.unwrap().as_deref(), Some("up"));
            let mut reg = registry.lock().await;
            let entry = reg.get_mut(run_id).unwrap();
            entry.child = child;
            entry.generation = generation;
            (stdout, pgid)
        }

        /// The drain's watchdog, deadline and stdout arms, with short ticks.
        /// True: it stopped waiting (detached); false: stdout ended.
        async fn drain_until_over(stdout: &mut Lines<BufReader<ChildStdout>>, registry: &RunRegistry, run_id: &str, generation: u64) -> bool {
            let mut ticks = tokio::time::interval(TICK);
            let mut exit_deadline: Option<Instant> = None;
            loop {
                tokio::select! {
                    _ = ticks.tick() => {
                        if exit_deadline.is_none() && session_over(&mut *registry.lock().await, run_id, generation) {
                            exit_deadline = Some(Instant::now() + GRACE);
                        }
                    }
                    _ = crate::runs::deadline::sleep_until(exit_deadline) => return true,
                    line = stdout.next_line() => if !matches!(line, Ok(Some(_))) { return false },
                }
            }
        }

        fn kill_group(pgid: i32) {
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
        }

        #[tokio::test]
        async fn its_own_live_or_exited_process_decides() {
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "dw-own", TurnGate::default()).await;
            registry.lock().await.get_mut("dw-own").unwrap().generation = 4;
            assert!(!session_over(&mut *registry.lock().await, "dw-own", 4), "live: keep reading");
            registry.lock().await.get_mut("dw-own").unwrap().child.kill().await.unwrap();
            assert!(session_over(&mut *registry.lock().await, "dw-own", 4), "exited");
        }

        #[tokio::test]
        async fn a_gone_or_replaced_entry_ends_the_session() {
            let registry = crate::runs::new_registry();
            assert!(session_over(&mut *registry.lock().await, "dw-gone", 4), "absent");
            let _out = insert_live(&registry, "dw-gone", TurnGate::default()).await;
            registry.lock().await.get_mut("dw-gone").unwrap().generation = 5;
            assert!(session_over(&mut *registry.lock().await, "dw-gone", 4), "another generation, still live");
        }

        /// A Stop removed the entry and killed the sidecar; a descendant still
        /// holds stdout. The drain stops waiting within the grace period.
        #[tokio::test]
        async fn a_stopped_run_with_held_stdout_stops_waiting() {
            let registry = crate::runs::new_registry();
            let (mut stdout, pgid) = held_stdout(&registry, "dw-stop", 7).await;
            let mut handles = registry.lock().await.remove("dw-stop").unwrap();
            handles.child.kill().await.unwrap();
            let started = std::time::Instant::now();
            let over = tokio::time::timeout(Duration::from_secs(5), drain_until_over(&mut stdout, &registry, "dw-stop", 7)).await;
            kill_group(pgid);
            assert_eq!(over.ok(), Some(true), "the drain still waits on the held pipe");
            assert!(started.elapsed() < TICK + GRACE + Duration::from_secs(1));
        }

        /// A resume registered the next generation while the old process'
        /// stdout stays open: the old drain stops waiting too.
        #[tokio::test]
        async fn a_replaced_generation_stops_waiting() {
            let registry = crate::runs::new_registry();
            let (mut stdout, pgid) = held_stdout(&registry, "dw-next", 7).await;
            registry.lock().await.get_mut("dw-next").unwrap().generation = 8;
            let over = tokio::time::timeout(Duration::from_secs(5), drain_until_over(&mut stdout, &registry, "dw-next", 7)).await;
            kill_group(pgid);
            assert_eq!(over.ok(), Some(true));
        }

        /// Its own live session keeps the drain reading, as before.
        #[tokio::test]
        async fn its_own_live_session_keeps_the_drain_reading() {
            let registry = crate::runs::new_registry();
            let (mut stdout, pgid) = held_stdout(&registry, "dw-live", 7).await;
            let over = tokio::time::timeout(TICK * 4 + GRACE * 2, drain_until_over(&mut stdout, &registry, "dw-live", 7)).await;
            kill_group(pgid);
            assert!(over.is_err(), "stopped waiting on a live session");
        }

        /// stderr reaches EOF while stdout stays open: its arm, guarded as the
        /// drain guards it, is polled to the EOF once and then never again.
        #[tokio::test]
        async fn a_closed_stderr_is_not_polled_again() {
            let mut child = tokio::process::Command::new("sh")
                .arg("-c")
                .arg("exec 2>&-; exec sleep 30")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
            let mut stderr_reader = BufReader::new(child.stderr.take().unwrap()).lines();
            let (mut stderr_done, mut stderr_polls) = (false, 0u32);
            let window = tokio::time::sleep(Duration::from_millis(300));
            tokio::pin!(window);
            loop {
                tokio::select! {
                    _ = &mut window => break,
                    line = stdout.next_line() => panic!("stdout ended: {line:?}"),
                    line = stderr_reader.next_line(), if !stderr_done => {
                        stderr_polls += 1;
                        stderr_done = stderr_ended(&line);
                    }
                }
            }
            let _ = child.kill().await;
            assert!(stderr_done);
            assert_eq!(stderr_polls, 1, "a closed stderr kept winning the select");
        }

        #[tokio::test]
        async fn only_the_owning_generation_reaches_the_conductor() {
            let registry = crate::runs::new_registry();
            let calls = std::cell::Cell::new(0);
            let call = || {
                calls.set(calls.get() + 1);
                Some(())
            };
            assert_eq!(owned(&registry, "dw-cst", 4, call).await, None, "absent");
            let _out = insert_live(&registry, "dw-cst", TurnGate::default()).await;
            registry.lock().await.get_mut("dw-cst").unwrap().generation = 5;
            assert_eq!(owned(&registry, "dw-cst", 4, call).await, None, "stale");
            assert_eq!(calls.get(), 0, "a stale drain looked the conductor up");
            assert_eq!(owned(&registry, "dw-cst", 5, call).await, Some(()));
            assert_eq!(calls.get(), 1);
        }
    }
}
