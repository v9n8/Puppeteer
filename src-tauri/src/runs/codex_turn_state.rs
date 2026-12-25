//! AU-19: a fresh `<current_state>` block (`runs::current_state`) on every
//! Codex turn. The Codex sidecar stays up across turns, so the block cannot
//! ride an env set at spawn as Claude's does: it travels as a `state` field
//! on each `prompt` line, taken when the line is written, and the sidecar puts
//! it before that turn's input (not on a slash call, a steer or a tool-less
//! session; `startTurn` in `sidecar-codex/index.mjs`).
//!
//! Every writer of a turn's `prompt` line builds it with [`prompt_line`]. A
//! spawn registers its run here ([`track`]) under its generation; a line for
//! any other generation (a Claude spawn of the same run, an older Codex one)
//! comes out exactly as before, without `state`. Kept beside the registry, not
//! on `RunHandles`, so no constructor of it changes. A Claude process adopted
//! warm gets the block in its next prompt's text (`warm_idle::with_turn_state`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// Codex run → (generation of its live spawn, cwd). One small entry per run,
/// overwritten by its next spawn, removed when its drain ends ([`untrack`]).
static TRACKED: LazyLock<Mutex<HashMap<String, (u64, PathBuf)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The Codex spawn `generation` of `run_id` works in `cwd`: its turns get the block.
pub fn track(run_id: &str, generation: u64, cwd: impl AsRef<Path>) {
    let mut tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    tracked.insert(run_id.to_string(), (generation, cwd.as_ref().to_path_buf()));
}

/// The drain of `run_id`'s spawn `generation` ended: forget it, unless a newer
/// spawn of the run already took the entry over.
pub fn untrack(run_id: &str, generation: u64) {
    let mut tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    if tracked.get(run_id).is_some_and(|(g, _)| *g == generation) {
        tracked.remove(run_id);
    }
}

fn cwd_of(run_id: &str, generation: u64) -> Option<PathBuf> {
    let tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    tracked.get(run_id).filter(|(g, _)| *g == generation).map(|(_, cwd)| cwd.clone())
}

/// The stdin line (newline included) that starts a turn of `run_id`'s spawn
/// `generation`, with this moment's `state` when that spawn is a tracked Codex one.
pub async fn prompt_line(run_id: &str, generation: u64, text: &str, images: Vec<serde_json::Value>) -> String {
    let stated = crate::runs::warm_idle::with_turn_state(generation, text).await;
    let mut line = serde_json::json!({ "type": "prompt", "text": stated.as_deref().unwrap_or(text), "images": images });
    if let Some(cwd) = cwd_of(run_id, generation) {
        line["state"] = crate::runs::current_state::now(&cwd).await.into();
        // The run's selected permission mode: a chip change applies on this turn,
        // never a refused one from a paired device (AU-37).
        if let Some(mode) = crate::runs::codex_mode_origin::line_mode(run_id) {
            line["mode"] = mode.into();
        }
        // The mode this turn runs in is where the thread last ran (AU-51).
        let ran_in = line["mode"].as_str().map(str::to_string).or_else(|| crate::runs::codex_plan_mode::ran(run_id));
        if let Some(m) = ran_in {
            crate::runs::codex_ran_mode::record(run_id, &m).await;
        }
    }
    format!("{line}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> serde_json::Value {
        assert!(line.ends_with('\n'), "{line:?}");
        serde_json::from_str(line.trim_end()).unwrap()
    }

    fn image() -> Vec<serde_json::Value> {
        vec![serde_json::json!({ "media_type": "image/png", "data": "AAAA" })]
    }

    #[tokio::test]
    async fn a_tracked_codex_turn_carries_the_state_of_its_cwd() {
        let dir = std::env::temp_dir().join(format!("puppeteer-turn-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "-q", "-b", "feature-x"])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        track("turn-state-a", 7, &dir);
        let line = parse(&prompt_line("turn-state-a", 7, "hello", image()).await);
        let state = line["state"].as_str().unwrap();
        assert!(state.starts_with("<current_state>\nToday: "), "{state}");
        assert!(state.contains("\nBranch: feature-x, no upstream\n") && state.ends_with("</current_state>"), "{state}");
        assert_eq!((line["type"].as_str(), line["text"].as_str()), (Some("prompt"), Some("hello")));
        assert_eq!(line["images"], serde_json::Value::Array(image()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A Claude run (never tracked) writes the very line it wrote before.
    #[tokio::test]
    async fn an_untracked_run_gets_the_old_line_byte_for_byte() {
        let old = format!("{}\n", serde_json::json!({ "type": "prompt", "text": "hi \"there\"", "images": image() }));
        assert_eq!(prompt_line("turn-state-never", 1, "hi \"there\"", image()).await, old);
    }

    // A newer spawn of the run (a Claude resume, another Codex spawn) or an
    // older one's line: no state.
    #[tokio::test]
    async fn another_generation_gets_no_state() {
        let dir = std::env::temp_dir();
        track("turn-state-c", 3, &dir);
        assert!(parse(&prompt_line("turn-state-c", 3, "x", vec![]).await).get("state").is_some());
        assert!(parse(&prompt_line("turn-state-c", 4, "x", vec![]).await).get("state").is_none());
        track("turn-state-c", 5, &dir);
        assert!(parse(&prompt_line("turn-state-c", 3, "x", vec![]).await).get("state").is_none());
    }

    // An older drain's end leaves a newer spawn's entry; its own drain end removes it.
    #[test]
    fn a_drain_end_untracks_only_its_own_generation() {
        let dir = std::env::temp_dir();
        track("turn-state-u", 3, &dir);
        untrack("turn-state-u", 2);
        assert_eq!(cwd_of("turn-state-u", 3), Some(dir.clone()));
        untrack("turn-state-u", 3);
        assert_eq!(cwd_of("turn-state-u", 3), None);
        assert!(!TRACKED.lock().unwrap().contains_key("turn-state-u"));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap_or_else(|| panic!("{from} missing"))..];
        &body[..body.find(to).unwrap_or_else(|| panic!("{to} missing"))]
    }

    /// Spawns need an `AppHandle`, so the wiring is checked in the source: the
    /// start's own first line carries the block, both Codex spawns track their
    /// run, and every later turn's line comes from [`prompt_line`], whether
    /// `send_prompt` or the drain's queued-turn delivery writes it.
    #[test]
    fn codex_spawns_track_and_every_turn_line_comes_from_here() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let start = section(&src, "pub(crate) async fn start_run_inner(", "#[tauri::command]");
        let start_codex = &start[start.find("// ---- Codex: drive the").unwrap()..];
        assert!(start_codex.contains("\"state\": crate::runs::current_state::now(&cwd).await,"));
        let track = "crate::runs::codex_turn_state::track(";
        assert_eq!(start.matches(track).count(), 1);
        assert!(start_codex.contains(track));
        let resume = section(&src, "pub(crate) async fn resume_run_with(", "\n}\n");
        assert_eq!(resume.matches(track).count(), 1);
        assert!(resume.contains("if codex.is_some() {\n        crate::runs::codex_turn_state::track(&run_id, generation, &cwd);"));
        let send = section(&src, "pub(crate) async fn send_prompt(", "\n}\n");
        assert!(send.contains("crate::runs::codex_turn_state::prompt_line(run_id, generation, text, images_payload(images)).await"));
        assert!(!send.contains("\"type\": \"prompt\""), "send_prompt builds its own line again");
        // The drain's queued-turn delivery (AU-14) writes the same line.
        let queued = include_str!("queued_turn.rs").replace("\r\n", "\n");
        let hand_over = section(&queued, "async fn hand_over(", "\n}\n");
        let line = "crate::runs::codex_turn_state::prompt_line(run_id, generation, &prompt.text, images_payload(&prompt.images)).await";
        assert!(hand_over.contains(line), "hand_over does not build its line here");
        assert!(!hand_over.contains("\"type\": \"prompt\""), "hand_over builds its own line again");
        assert!(hand_over.find("before_turn(").unwrap() < hand_over.find(line).unwrap(), "state taken before the turn number");
    }
}
