//! The Windows hold: `SetThreadExecutionState` on a thread of its own.
//!
//! The state belongs to the thread that sets it, so a tokio worker cannot hold
//! it (the loop may set it on one worker and clear it from another, and the
//! flag would stick). One plain thread per hold sets it, waits for the stop
//! signal, clears it and ends. When the app dies, Windows drops the request
//! with the process.
//!
//! Declared here instead of pulling in a Windows crate (as `process_tree/win.rs`
//! does); signature and constants as in `windows-sys` 0.61 (`Win32/System/Power`).
//! Only `std` and `super::hold`: the Windows check crate includes this file.

use std::sync::mpsc;
use std::thread;

use super::hold::Backend;

const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

#[link(name = "kernel32")]
extern "system" {
    /// Returns the previous state, 0 on failure.
    fn SetThreadExecutionState(flags: u32) -> u32;
}

pub struct ThreadBackend;

pub struct ThreadHold {
    /// Dropping it stops the thread (release, a dropped keeper, quit).
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
}

impl Backend for ThreadBackend {
    type Hold = ThreadHold;

    fn take(&self) -> Result<ThreadHold, String> {
        let (stop, stopped) = mpsc::channel::<()>();
        let (ready_tx, ready) = mpsc::channel::<Result<(), String>>();
        let thread = thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || {
                // Only system sleep, as `caffeinate -i`: the screen may still turn off.
                // SAFETY: flag bits only; it changes this thread's state.
                if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } == 0 {
                    let _ = ready_tx.send(Err(std::io::Error::last_os_error().to_string()));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                // Err once the sender is dropped: that is the stop signal.
                let _ = stopped.recv();
                // SAFETY: as above; clears the request before the thread ends.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })
            .map_err(|e| e.to_string())?;
        // The handshake turns an OS refusal into an error instead of a dead thread.
        match ready.recv() {
            Ok(Ok(())) => Ok(ThreadHold { stop, thread }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the keep-awake thread ended before it held".into()),
        }
    }

    fn holds(&self, hold: &mut ThreadHold) -> bool {
        !hold.thread.is_finished()
    }

    fn release(&self, hold: ThreadHold) -> impl std::future::Future<Output = ()> + Send {
        // The stop signal. No join: the thread clears the state and ends on its own.
        drop(hold.stop);
        async {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn the_thread_holds_until_told_to_stop() {
        let mut hold = ThreadBackend.take().unwrap();
        assert!(ThreadBackend.holds(&mut hold));
        let ThreadHold { stop, thread } = hold;
        drop(stop);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !thread.is_finished() {
            assert!(Instant::now() < deadline, "the keep-awake thread did not end");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
