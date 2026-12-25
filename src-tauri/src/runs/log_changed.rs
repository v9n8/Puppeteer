//! A run's log changed on the host outside its live drain: a mirror sync, an
//! appended context reading, the transcript tail at exit, conductor cards.
//! Desktop views reload on `sessions:changed`; an open Controller replays the
//! run (`remote::log_replay`). One path, so a future emitter cannot forget the
//! Controller.

use crate::remote::{RemoteBus, RemoteRunEvent};
use tauri::{AppHandle, Emitter, Manager};

/// Tell the desktop and an open Controller that `run_id`'s log changed.
/// `payload` is the desktop event's, unchanged.
pub(crate) fn announce(app: &AppHandle, run_id: &str, payload: &serde_json::Value) {
    let _ = app.emit("sessions:changed", payload);
    publish(app.try_state::<RemoteBus>().as_deref(), run_id);
}

/// No bus (Remote never set up) or no receiver (no Controller): nothing to do.
pub(crate) fn publish(bus: Option<&RemoteBus>, run_id: &str) {
    if let Some(bus) = bus {
        bus.publish(RemoteRunEvent::LogChanged { run_id: run_id.to_string() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_change_reaches_the_bus_under_its_run() {
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();
        publish(Some(&bus), "r1");
        match rx.try_recv() {
            Ok(ev @ RemoteRunEvent::LogChanged { .. }) => assert_eq!(ev.run_id(), "r1"),
            other => panic!("unexpected {other:?}"),
        }
        publish(None, "r1");
        assert!(rx.try_recv().is_err(), "no bus, nothing published");
    }

    fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let rel = path.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }

    /// Every host-side `sessions:changed` goes through `announce`, with the
    /// desktop's names unchanged.
    #[test]
    fn every_emitter_announces_through_this_module() {
        let mut files = Vec::new();
        sources(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut files);
        let emits: Vec<&str> = files
            .iter()
            .filter(|(_, text)| text.contains(concat!("emit(", "\"sessions:changed\"")))
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(emits, ["src/runs/log_changed.rs"]);
        let text = |name: &str| &files.iter().find(|(n, _)| n == name).unwrap().1;
        for name in [
            "src/runs/session_watcher.rs",
            "src/commands/claude_window_reading.rs",
            "src/lib.rs",
            "src/runs/sidecar/drain_tail.rs",
            "src/conductor/wake.rs",
        ] {
            assert!(text(name).contains("log_changed::announce("), "{name}");
        }
        assert!(text("src/runs/session_watcher.rs").contains("emit(\"claude:sessions_changed\", &payload)"));
    }
}
