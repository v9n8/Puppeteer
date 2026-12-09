//! AU-37: a turn a paired device sends never switches a Codex session into a
//! mode the permission ceiling refuses (`remote::permission_ceiling`).
//!
//! Every Codex `prompt` line carries the run's selected mode
//! (`codex_plan_mode::selected`), and the desktop may have selected Bypass
//! permissions / Don't ask without applying it yet: a sidecar spawned in a
//! checked mode by a Controller resume, or a live session whose chip changed
//! since its last turn. The line is built where the turn starts
//! (`codex_turn_state::prompt_line`), so who sent the turn travels with it as
//! a task-local:
//! * a phone / web Controller or remote-desktop send runs inside
//!   [`from_remote`]: its line leaves out a refused mode, unless the session
//!   already runs in that mode (then the mode changes nothing);
//! * a message that waited for the turn before it is started by the drain
//!   inside [`queued`]. The drain cannot tell whose message it is, so it is
//!   treated as remote while a paired device has sent to the run since the
//!   desktop last started a turn itself. That is the safe direction: the
//!   desktop's pick then applies on the desktop's next turn;
//! * any other send (the desktop, schedules) carries the selection as it is;
//!   a Conductor's relay to a worker inherits the origin of the Conductor's
//!   turn (`conductor::relay_origin`, AU-43), which these sends mark: a
//!   paired device's at once, the desktop's only once its prompt line is
//!   written or its queued turn starts (`turn_sender`).
//!
//! A Controller launch also stores the mode it checked as the run's selection
//! ([`selection_after_launch`]), so the store and the composer match the mode
//! the sidecar was spawned in.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{LazyLock, Mutex};

use crate::commands::runs::SendUserMessagePayload;
use crate::remote::permission_ceiling::refused;
use crate::runs::codex_plan_mode;
use crate::runs::RunRegistry;

/// Who starts the turn whose line is being built (none: this machine).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    Remote,
    Queued,
}

tokio::task_local! {
    static ORIGIN: Origin;
}

/// Runs a paired device sent to since the desktop last started a turn.
static REMOTE_SENT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn remote_sent() -> std::sync::MutexGuard<'static, HashSet<String>> {
    REMOTE_SENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// `send` (a message from a paired device to `run_id`) runs as a remote send.
pub async fn from_remote<F: Future>(run_id: &str, send: F) -> F::Output {
    remote_sent().insert(run_id.to_string());
    crate::conductor::relay_origin::mark(run_id, true).await;
    ORIGIN.scope(Origin::Remote, crate::runs::turn_sender::scope(crate::runs::turn_sender::Sender::Device, send)).await
}

/// `send` runs as a remote send when `remote`, else as the desktop's: its
/// `local` mark waits for the prompt's delivery (`turn_sender`).
pub async fn sent<F: Future>(remote: bool, run_id: &str, send: F) -> F::Output {
    if remote {
        from_remote(run_id, send).await
    } else {
        crate::runs::turn_sender::scope(crate::runs::turn_sender::Sender::Desktop, send).await
    }
}

/// The `send_user_message` command: a remote send when the remote desktop's
/// bridge webview calls it.
pub async fn send<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    db: &crate::db::Db,
    registry: &RunRegistry,
    payload: SendUserMessagePayload,
) -> Result<Option<i64>, String> {
    let run_id = payload.run_id.clone();
    let send = crate::commands::runs::send_user_message_inner(db, registry, payload, true);
    sent(crate::remote::guard::from_remote_bridge(webview), &run_id, send).await
}

/// `build` (the drain's line for a message that waited) runs as a queued start.
pub async fn queued<F: Future>(build: F) -> F::Output {
    ORIGIN.scope(Origin::Queued, build).await
}

/// The mode the `prompt` line of `run_id`'s next turn carries, for the turn's origin.
pub fn line_mode(run_id: &str) -> Option<String> {
    let remote = match ORIGIN.try_with(|o| *o) {
        Ok(Origin::Remote) => true,
        Ok(Origin::Queued) => remote_sent().contains(run_id),
        // The desktop starts a turn: nothing a paired device sent is waiting.
        Err(_) => {
            remote_sent().remove(run_id);
            false
        }
    };
    allowed(remote, codex_plan_mode::selected(run_id)?, codex_plan_mode::ran(run_id).as_deref())
}

/// `mode` when a turn of that origin may carry it: a remote one never carries
/// a refused mode the session does not already run in.
pub fn allowed(remote: bool, mode: String, ran: Option<&str>) -> Option<String> {
    (!remote || !refused(&mode) || ran == Some(mode.as_str())).then_some(mode)
}

/// The selection a Controller command stores: the mode it launched with (a
/// resume or a start, checked by the ceiling), else its own pick.
pub fn selection_after_launch(launch_mode: Option<String>, pick: Option<String>) -> Option<String> {
    launch_mode.or(pick)
}

/// The run was deleted.
pub fn forget(run_id: &str) {
    remote_sent().remove(run_id);
    crate::conductor::relay_origin::forget(run_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::codex_turn_state::{prompt_line, track};
    use serde_json::Value;

    async fn line(run_id: &str) -> Value {
        serde_json::from_str(prompt_line(run_id, 1, "x", vec![]).await.trim_end()).unwrap()
    }

    /// Desktop picked Bypass permissions, the sidecar exited, and a paired
    /// device resumes the run without a pick: the resume spawns in the
    /// checked mode, which becomes the selection, and the first line carries
    /// no refused mode.
    #[tokio::test]
    async fn a_remote_resume_without_a_pick_sends_no_refused_mode() {
        let store = crate::remote::RunMetaStore::default();
        store.merge("cmo-resume", None, None, Some("bypassPermissions".into()));
        // `resume_run_with` spawns in the checked `default` (`spawn_env`).
        codex_plan_mode::spawned("cmo-resume", "default");
        track("cmo-resume", 1, std::env::temp_dir());
        // Without the stored launch mode the remote line still leaves it out.
        assert!(from_remote("cmo-resume", line("cmo-resume")).await.get("mode").is_none());
        store.merge("cmo-resume", None, None, selection_after_launch(Some("default".into()), None));
        assert_eq!(codex_plan_mode::selected("cmo-resume").as_deref(), Some("default"));
        assert_eq!(from_remote("cmo-resume", line("cmo-resume")).await["mode"], "default");
        // A pick the ceiling let through is what was launched.
        assert_eq!(selection_after_launch(Some("plan".into()), Some("plan".into())).as_deref(), Some("plan"));
        // A live run launches nothing: the pick (filtered by `publish_run_meta`).
        assert_eq!(selection_after_launch(None, Some("acceptEdits".into())).as_deref(), Some("acceptEdits"));
    }

    /// A live session in `default` whose desktop chip says Bypass permissions
    /// (not applied yet): a remote message, or a message waiting behind a
    /// remote one, carries no refused mode; the desktop's own turn does.
    #[tokio::test]
    async fn a_remote_send_to_a_live_run_drops_a_refused_mode() {
        for refused_mode in ["bypassPermissions", "dontAsk"] {
            let run = format!("cmo-live-{refused_mode}");
            codex_plan_mode::spawned(&run, "default");
            codex_plan_mode::note_selected(&run, Some(refused_mode));
            track(&run, 1, std::env::temp_dir());
            assert!(from_remote(&run, line(&run)).await.get("mode").is_none(), "{refused_mode}");
            assert!(queued(line(&run)).await.get("mode").is_none(), "queued behind a remote send");
            assert_eq!(line(&run).await["mode"], refused_mode, "the desktop's turn");
            assert_eq!(queued(line(&run)).await["mode"], refused_mode, "queued behind the desktop's turn");
            assert!(sent(true, &run, line(&run)).await.get("mode").is_none());
        }
    }

    #[tokio::test]
    async fn a_local_send_carries_the_selection() {
        codex_plan_mode::spawned("cmo-local", "default");
        codex_plan_mode::note_selected("cmo-local", Some("bypassPermissions"));
        track("cmo-local", 1, std::env::temp_dir());
        assert_eq!(line("cmo-local").await["mode"], "bypassPermissions");
        assert_eq!(sent(false, "cmo-local", line("cmo-local")).await["mode"], "bypassPermissions");
    }

    /// Modes a paired device may use pass; a refused mode the session already
    /// runs in changes nothing, so it may stay on the line.
    #[test]
    fn only_a_refused_mode_not_in_force_is_left_out() {
        for mode in ["default", "acceptEdits", "plan", "auto"] {
            assert_eq!(allowed(true, mode.into(), Some("default")).as_deref(), Some(mode));
        }
        assert_eq!(allowed(true, "bypassPermissions".into(), None), None);
        assert_eq!(allowed(true, "dontAsk".into(), Some("bypassPermissions")), None);
        assert_eq!(allowed(true, "dontAsk".into(), Some("dontAsk")).as_deref(), Some("dontAsk"));
        assert_eq!(allowed(false, "dontAsk".into(), None).as_deref(), Some("dontAsk"));
        remote_sent().insert("cmo-forget".into());
        forget("cmo-forget");
        assert!(!remote_sent().contains("cmo-forget"));
    }

    fn body<'a>(src: &'a str, from: &str) -> &'a str {
        let b = &src[src.find(from).unwrap_or_else(|| panic!("{from} missing"))..];
        &b[..b.find("\n}\n").unwrap()]
    }

    /// The senders need an `AppHandle` / a webview, so the wiring is checked in
    /// the source: every paired-device send runs as remote, the drain's line
    /// as queued, and the Controller stores the mode it launched with.
    #[test]
    fn every_paired_device_send_is_marked_remote() {
        let handler = include_str!("../remote/handler.rs").replace("\r\n", "\n");
        let remote_send = "crate::runs::codex_mode_origin::from_remote(&run_id, crate::commands::runs::send_user_message_inner(&ctx.db, &ctx.registry, payload, true)).await";
        assert_eq!(handler.matches(remote_send).count(), 2);
        assert_eq!(handler.matches("send_user_message_inner(").count(), 2);
        assert!(body(&handler, "async fn handle_send_chat(").contains(remote_send));
        assert!(handler.contains("publish_run_meta(ctx, &run_id, engine.clone(), model.clone(), crate::runs::codex_mode_origin::selection_after_launch(launch_mode.clone(), permission_mode));"));

        let runs = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let cmd = body(&runs, "pub async fn send_user_message(");
        assert!(cmd.contains("crate::runs::codex_mode_origin::send(&webview, db.inner(), registry.inner(), payload).await"));
        assert!(!cmd.contains("send_user_message_inner("));

        // The cut-off-run banner's resume (its own test allows no other file to
        // name its functions): its one send runs as remote from the bridge.
        let interrupted = include_str!("interrupted.rs").replace("\r\n", "\n");
        let code = &interrupted[..interrupted.find("#[cfg(test)]").unwrap()];
        assert_eq!(code.matches("send_user_message_inner(").count(), 1);
        assert!(code.contains("crate::runs::codex_mode_origin::sent(from_bridge, &run_id.clone(), crate::commands::runs::send_user_message_inner("));

        let queued_turn = include_str!("queued_turn.rs").replace("\r\n", "\n");
        assert!(body(&queued_turn, "async fn hand_over(").contains("crate::runs::codex_mode_origin::queued(async {\n        crate::runs::codex_turn_state::prompt_line("));

        let turn_state = include_str!("codex_turn_state.rs");
        assert!(turn_state.contains("if let Some(mode) = crate::runs::codex_mode_origin::line_mode(run_id) {"));

        // The turn origin of a Conductor: a paired device's send is marked at
        // once and carries its sender; the desktop's waits for its delivery.
        let origin = include_str!("codex_mode_origin.rs").replace("\r\n", "\n");
        let from_remote = body(&origin, "pub async fn from_remote<");
        assert!(from_remote.contains("crate::conductor::relay_origin::mark(run_id, true).await;"));
        assert!(from_remote.contains("crate::runs::turn_sender::scope(crate::runs::turn_sender::Sender::Device, send)"));
        let sent = body(&origin, "pub async fn sent<");
        assert!(!sent.contains("relay_origin::mark("), "no local mark before the send ran");
        assert!(sent.contains("crate::runs::turn_sender::scope(crate::runs::turn_sender::Sender::Desktop, send).await"));
        let prompt = body(&runs, "pub(crate) async fn send_prompt(");
        let write = prompt.find("let outcome = write_run_stdin(").expect("send_prompt keeps the outcome");
        assert!(prompt[write..].contains("crate::runs::turn_sender::written(run_id, outcome).await;"));
        let hand_over = body(&queued_turn, "async fn hand_over(");
        let write = hand_over.find("let outcome = input.send(line).await?;").expect("hand_over keeps the outcome");
        assert!(hand_over[write..].contains("crate::runs::turn_sender::started(run_id, prompt.sender, outcome).await;"));
    }
}
