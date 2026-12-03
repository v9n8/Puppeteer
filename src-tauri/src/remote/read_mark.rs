//! Controller action `mark_run_read` (FX-22): the phone showed the end of a
//! turn on screen, so the run is read, as when a window shows it
//! ([`crate::runs::unread::mark_read`]). The phone sends it only from a visible
//! page for the run it has open; a page iOS froze runs no code, so a turn
//! nobody saw is never claimed. The host does not guess from a phone that has
//! the run open, which hides without closing it.
//!
//! Payload: `{ action: "mark_run_read", run_id }`. The run gate in
//! [`super::handler::handle`] has already checked `run_id`. Advertised as the
//! host feature [`FEATURE`]; a phone never sends it to a host without it.

use crate::remote::command::RejectReason;
use crate::remote::handler::{accept, reject, HandlerCtx};
use crate::remote::protocol::CmdPayload;

const ACTION: &str = "mark_run_read";
pub(crate) const FEATURE: &str = "read_mark";

/// The run the command names.
fn run_of(run_id: Option<&str>) -> Result<&str, RejectReason> {
    run_id.map(str::trim).filter(|r| !r.is_empty()).ok_or(RejectReason::Malformed)
}

pub(crate) async fn handle(ctx: &HandlerCtx, cmd: &CmdPayload) {
    match run_of(cmd.run_id.as_deref()) {
        Ok(run_id) => {
            crate::runs::unread::mark_read(&ctx.db, run_id).await;
            accept(ctx, ACTION, Some(run_id), None).await;
        }
        Err(reason) => reject(ctx, ACTION, None, reason).await,
    }
}

#[cfg(test)]
mod tests {
    use crate::remote::command::{is_allowed_action, is_read_only_action};
    use crate::remote::protocol::HOST_FEATURES;

    #[test]
    fn the_action_is_allowed_on_the_browse_budget_and_advertised() {
        assert!(is_allowed_action(super::ACTION));
        // Once per turn end, like `open_run`: it only clears a dot.
        assert!(is_read_only_action(super::ACTION));
        assert!(HOST_FEATURES.contains(&super::FEATURE));
    }

    #[test]
    fn the_handler_routes_the_action_here() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        assert_eq!(src.matches("\"mark_run_read\" => crate::remote::read_mark::handle(ctx, &cmd).await,").count(), 1);
    }

    #[test]
    fn a_command_without_a_run_is_malformed() {
        assert_eq!(super::run_of(None), Err(crate::remote::command::RejectReason::Malformed));
        assert_eq!(super::run_of(Some("  ")), Err(crate::remote::command::RejectReason::Malformed));
        assert_eq!(super::run_of(Some("r1")), Ok("r1"));
    }
}
