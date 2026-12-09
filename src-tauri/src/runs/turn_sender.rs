//! Who sent the prompt being delivered, so a Conductor's turn origin
//! (`conductor::relay_origin`, AU-43) changes only when that prompt's line
//! actually reaches the sidecar.
//!
//! A desktop send used to mark the origin `local` before it ran: a send that
//! failed, or only waited behind the running turn, still lifted the remote
//! ceiling of a paired device's turn in flight. Now the sender travels as a
//! task-local ([`scope`], set by `codex_mode_origin::sent` / `from_remote`):
//! * a direct send marks `local` once its line is written ([`written`]); a
//!   write that timed out (`SendOutcome::Queued`) marks nothing, as there is
//!   no confirmation later (the stricter origin stays);
//! * a prompt that waits for the turn keeps its sender (`QueuedPrompt`) and
//!   marks it when its turn starts ([`started`]); one that never starts
//!   changes nothing;
//! * the app's own turns (no sender) never change the origin.
//!
//! A paired device's send is marked `remote` at once by `from_remote`, before
//! it runs: the strict direction needs no confirmation.

use std::future::Future;

use crate::runs::stdin_writer::SendOutcome;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sender {
    Desktop,
    Device,
}

tokio::task_local! {
    static SENDER: Sender;
}

/// `send` runs as a send from `sender`.
pub async fn scope<F: Future>(sender: Sender, send: F) -> F::Output {
    SENDER.scope(sender, send).await
}

/// The sender of the send running now (none: the app itself).
pub fn current() -> Option<Sender> {
    SENDER.try_with(|s| *s).ok()
}

/// The origin a prompt line sets once handed to the sidecar (`Some(remote)`),
/// or None to leave it: a desktop prompt only when written, a paired device's
/// at its queued start (already marked when sent directly).
pub fn origin_after(sender: Option<Sender>, outcome: SendOutcome, queued_start: bool) -> Option<bool> {
    match (sender?, outcome) {
        (Sender::Desktop, SendOutcome::Written) => Some(false),
        (Sender::Device, _) if queued_start => Some(true),
        _ => None,
    }
}

/// A direct send's prompt line went to `run_id`'s sidecar with `outcome`.
pub async fn written(run_id: &str, outcome: SendOutcome) {
    if let Some(remote) = origin_after(current(), outcome, false) {
        crate::conductor::relay_origin::mark(run_id, remote).await;
    }
}

/// A queued prompt from `sender` started its turn on `run_id` with `outcome`.
pub async fn started(run_id: &str, sender: Option<Sender>, outcome: SendOutcome) {
    if let Some(remote) = origin_after(sender, outcome, true) {
        crate::conductor::relay_origin::mark(run_id, remote).await;
    }
}

#[cfg(test)]
#[path = "turn_sender_tests.rs"]
mod tests;
