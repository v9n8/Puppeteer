//! A phone prompt (`start_run`, `send_chat_message`) for a session synced from the
//! CLI is refused: the app never writes into such a session, the user forks it on
//! the desktop ([`crate::runs::mirrored_guard`]). The refusal is always acked, since
//! the phone shows a refused turn from the ack's reason.

use crate::db::Db;
use crate::remote::command::RejectReason;
use crate::remote::handler::{command_ack, reject, HandlerCtx};
use crate::remote::protocol::CmdPayload;

/// The refusal for a phone prompt to `run_id`, if any. A failed read counts as
/// not synced: the handler's own path answers then, and a resume still refuses.
pub(super) async fn reason_for(db: &Db, run_id: &str) -> Option<RejectReason> {
    match crate::runs::mirrored_guard::is_mirrored(db, run_id).await {
        Ok(true) => Some(RejectReason::MirroredForkRequired),
        Ok(false) => None,
        Err(e) => {
            tracing::debug!(event = "remote_mirrored_check_failed", error = %e);
            None
        }
    }
}

/// Refuse the command (audit `rejected` + ack) when `run_id` is synced from the CLI.
/// Returns whether it was refused; call it before anything touches the run.
pub(super) async fn refused(ctx: &HandlerCtx, cmd: &CmdPayload, action: &str, run_id: &str) -> bool {
    let Some(reason) = reason_for(&ctx.db, run_id).await else { return false };
    reject(ctx, action, Some(run_id), reason).await;
    command_ack(ctx, cmd, false, Some(reason.as_str())).await;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::command::ALLOW_LIST;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for (id, mirrored) in [("synced", 1), ("app", 0)] {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at, session_id, mirrored) VALUES (?, 'p1', 'session', 'done', 'claude', 'c', ?, ?)")
                .bind(id)
                .bind(format!("s-{id}"))
                .bind(mirrored)
                .execute(&db)
                .await
                .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn only_a_synced_run_is_refused() {
        let db = db().await;
        assert_eq!(reason_for(&db, "synced").await, Some(RejectReason::MirroredForkRequired));
        assert_eq!(reason_for(&db, "app").await, None);
        assert_eq!(reason_for(&db, "missing").await, None);
    }

    /// The phone matches this string; no new action is exposed to it.
    #[test]
    fn the_reason_is_stable_and_nothing_new_is_allowed() {
        assert_eq!(RejectReason::MirroredForkRequired.as_str(), "mirrored_fork_required");
        assert_eq!(ALLOW_LIST.len(), 30);
        assert!(!ALLOW_LIST.iter().any(|a| a.contains("mirrored") || a.contains("fork")));
    }

    fn body_of(src: &str, head: &str, end: &str) -> String {
        let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
        let rest = &src[from..];
        rest[..rest.find(end).unwrap_or(rest.len())].to_string()
    }

    /// The handlers need an AppHandle (no mock runtime here), so check in the
    /// source that both prompt handlers refuse a synced run before they resume,
    /// start or write into it.
    #[test]
    fn both_prompt_handlers_refuse_before_touching_the_run() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        let cases = [
            ("async fn handle_start_run(", "let run_id = match (cmd.run_id.clone(), cmd.project_id.clone()) {", &["ceiling::launch_mode(", "publish_run_meta(", "resume_run_with(", "send_user_message_inner(", "start_run_inner("][..]),
            ("async fn handle_send_chat(", "let Some(run_id) = cmd.run_id.clone() else {", &["send_user_message_inner("][..]),
        ];
        let call = "if super::mirrored_refusal::refused(ctx, cmd, action, &run_id).await { return; }";
        for (head, resolved, later) in cases {
            let body = body_of(&src, head, "\n}\n");
            assert_eq!(body.matches(call).count(), 1, "{head}");
            let at = body.find(call).unwrap();
            assert!(body.find(resolved).unwrap_or_else(|| panic!("{head}: missing {resolved}")) < at, "{head}");
            for first in later {
                let first_at = body.find(first).unwrap_or_else(|| panic!("{head}: missing {first}"));
                assert!(at < first_at, "{head}: refused before {first}");
            }
        }
    }
}
