//! A message the app sends to a session by itself (TR-06's continue after a
//! quota reset, TR-16's `/compact` before the cache expires), through the same path as the user's follow-up: budget guard,
//! account and permission mode apply, and the turn shows in the log as usual.
//!
//! [`cancel_pending`] is the one hook every send to a run goes through (the
//! user's send and steer, an archive, an automatic send): it drops what is
//! still waiting to be sent automatically on that run.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::runs::RunRegistry;

/// SQL: run `r` (with its project `p` LEFT JOINed) is in the Trash: the run,
/// or its project, or the project is gone. No automatic send goes to it.
pub const TRASHED_SQL: &str = "(r.deleted_at IS NOT NULL OR p.id IS NULL OR p.deleted_at IS NOT NULL)";

/// `send` refused: a turn of that run is in flight.
pub const RUNNING: &str = "a turn is running";
/// `send` refused: the run must be resumed and the mode it ran in is not
/// known. The defaults could be wider, so nothing is sent on a guess.
pub const MODE_UNKNOWN: &str = "the permission mode this session ran in is not known";
/// `send` refused: the live sidecar runs in another mode than the send may
/// use, and a live sidecar keeps the mode it runs in.
pub const MODE_CHANGED: &str = "the live session runs in another permission mode than this send may use";

tokio::task_local! {
    /// Set while an automatic send runs (`send`).
    static AUTOMATIC: ();
}

/// Whether the send running now is the app's own ([`send`]): it never waits
/// behind a turn, as it would then run right after the user's turn, unasked.
pub fn is_automatic() -> bool {
    AUTOMATIC.try_with(|_| ()).is_ok()
}

/// Run → the permission mode its sidecar was last launched in (a start or a resume).
fn launched() -> &'static Mutex<HashMap<String, String>> {
    static LAUNCHED: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    LAUNCHED.get_or_init(Default::default)
}

/// A start or a resume launches `run_id`'s sidecar in `mode`.
pub fn note_launch(run_id: &str, mode: &str) {
    launched().lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), mode.to_string());
}

/// The permission mode `run_id` last ran in, never a default: a Codex run's
/// last turn (`codex_ran_mode`, a chip change on a live thread included),
/// else the mode its sidecar was launched in (a Claude sidecar keeps it).
pub async fn ran_mode(db: &Db, run_id: &str) -> Option<String> {
    let codex = engine_of(db, run_id).await.as_deref() == Some("codex");
    if codex {
        crate::runs::codex_ran_mode::restore(db, run_id).await;
    }
    let ran = codex.then(|| crate::runs::codex_ran_mode::last(run_id)).flatten();
    ran.or_else(|| launched().lock().unwrap_or_else(|e| e.into_inner()).get(run_id).cloned())
        .filter(|m| crate::commands::runs::is_valid_permission_mode(m))
}

async fn engine_of(db: &Db, run_id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT engine FROM runs WHERE id = ?").bind(run_id).fetch_optional(db).await.ok().flatten()
}

/// The mode an automatic send to `run_id` may use: `pinned`, or the run's
/// chip pick when that is narrower. A pick made after the session stopped
/// (never sent) still holds the send down, never up.
fn narrowed(run_id: &str, engine: &str, pinned: String) -> String {
    let rank = |m: &str| crate::conductor::tools::permission_rank(m, engine);
    match (crate::runs::codex_plan_mode::selected(run_id), rank(&pinned)) {
        (Some(pick), Some(ran)) if rank(&pick).is_some_and(|r| r < ran) => pick,
        _ => pinned,
    }
}

/// A live idle sidecar takes the message in the mode it runs in (`running`),
/// so that must be the mode the send may use.
fn live_mode_check(running: Option<&str>, mode: Option<&str>) -> Result<(), String> {
    match (running, mode) {
        (_, None) => Err(MODE_UNKNOWN.to_string()),
        (Some(r), Some(m)) if r == m => Ok(()),
        _ => Err(MODE_CHANGED.to_string()),
    }
}

/// Whether `run_id` has a turn in flight: its live sidecar is busy, or with
/// no live sidecar the row still says `running` (resumed another way).
pub async fn turn_in_flight(db: &Db, registry: &RunRegistry, run_id: &str) -> bool {
    if let Some(handle) = registry.lock().await.get(run_id) {
        return handle.turn_gate.busy;
    }
    sqlx::query_scalar::<_, String>("SELECT status FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .is_some_and(|s| s == "running")
}

/// Send `text` to `run_id` as an agent turn (not user activity) in `mode`,
/// the mode it ran in ([`ran_mode`], pinned by the caller) or a narrower chip
/// pick made since ([`narrowed`]): straight in when its sidecar is live, idle
/// and runs in that mode ([`MODE_CHANGED`] else), else resume it first in
/// that mode. With no mode it sends nothing ([`MODE_UNKNOWN`]): the defaults
/// may be wider than that session.
pub async fn send(app: &AppHandle, run_id: &str, text: &str, mode: Option<String>) -> Result<(), String> {
    let db = app.state::<Db>();
    crate::runs::mirrored_guard::skip_auto_send(db.inner(), run_id).await?;
    let engine = engine_of(db.inner(), run_id).await.unwrap_or_default();
    let mode = mode.map(|m| narrowed(run_id, &engine, m));
    let registry = app.state::<RunRegistry>();
    let live = registry.lock().await.get(run_id).map(|h| (h.stdin.is_some(), h.turn_gate.busy));
    match live {
        Some((_, true)) => return Err(RUNNING.to_string()),
        Some((true, false)) => live_mode_check(ran_mode(db.inner(), run_id).await.as_deref(), mode.as_deref())?,
        _ => {
            let mode = mode.ok_or_else(|| MODE_UNKNOWN.to_string())?;
            crate::commands::runs::resume_run_with(
                app.clone(),
                app.state::<Db>(),
                app.state::<RunRegistry>(),
                run_id.to_string(),
                Some(mode),
                None,
                None,
                None,
                None,
                false,
            )
            .await?;
        }
    }
    let message = crate::commands::runs::send_user_message_inner(
        app.state::<Db>().inner(),
        registry.inner(),
        crate::commands::runs::SendUserMessagePayload {
            run_id: run_id.to_string(),
            content: text.to_string(),
            images: Vec::new(),
            override_budget: false,
            quotes: Vec::new(),
            quote_set: None,
        },
        false,
    );
    AUTOMATIC.scope((), message).await.map(|_| ())
}

/// Drop every automatic send still waiting on `run_id`. An automatic send
/// passes here too, so one feature's send drops the other's (D-B11).
pub async fn cancel_pending(db: &Db, run_id: &str) {
    crate::runs::limit_resume::cancel(db, run_id).await;
    crate::runs::precompact::cancel(run_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip pick made after the stop holds the send down, never up.
    #[test]
    fn a_narrower_chip_pick_wins_a_wider_one_does_not() {
        let pick = |run: &str, mode: &str| crate::runs::codex_plan_mode::note_selected(run, Some(mode));
        pick("auto-send-narrow", "plan");
        assert_eq!(narrowed("auto-send-narrow", "claude", "acceptEdits".into()), "plan");
        pick("auto-send-wider", "bypassPermissions");
        assert_eq!(narrowed("auto-send-wider", "claude", "acceptEdits".into()), "acceptEdits");
        pick("auto-send-unknown", "nonsense");
        assert_eq!(narrowed("auto-send-unknown", "claude", "default".into()), "default");
        // Codex runs dontAsk with the acceptEdits policy: same rank, the pinned mode stays.
        pick("auto-send-codex", "dontAsk");
        assert_eq!(narrowed("auto-send-codex", "codex", "acceptEdits".into()), "acceptEdits");
        assert_eq!(narrowed("auto-send-no-pick", "claude", "auto".into()), "auto");
    }

    /// A live sidecar in another mode than the send may use refuses it loudly.
    #[test]
    fn a_live_sidecar_in_another_mode_refuses_the_send() {
        assert_eq!(live_mode_check(Some("plan"), Some("plan")), Ok(()));
        assert_eq!(live_mode_check(Some("acceptEdits"), Some("plan")), Err(MODE_CHANGED.to_string()));
        assert_eq!(live_mode_check(None, Some("plan")), Err(MODE_CHANGED.to_string()));
        assert_eq!(live_mode_check(Some("plan"), None), Err(MODE_UNKNOWN.to_string()));
        let src = include_str!("auto_send.rs");
        let body = &src[src.find("pub async fn send(").unwrap()..src.find("pub async fn cancel_pending(").unwrap()];
        assert!(body.contains("let mode = mode.map(|m| narrowed(run_id, &engine, m));"));
        assert!(body.contains("Some((true, false)) => live_mode_check(ran_mode(db.inner(), run_id).await.as_deref(), mode.as_deref())?,"));
    }
}
