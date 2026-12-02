//! Waking a conductor when one of its workers finishes (auto-resume). Moved
//! out of `tools.rs` as is (CO-07): that file had reached the size the agents'
//! file reader stops at.

use sqlx::Row;
use tauri::Manager;

use super::ConductorState;
use crate::db::Db;
use crate::runs::RunRegistry;

/// Called (via the wake channel) when ANY run's sidecar exits, and when a
/// conductor's turn ends while its sidecar stays alive. Closes the conductor
/// control loop so the human never has to prod it:
///   • if the run is a conductor, its turn is over: release its auto-wake slot
///     and deliver any wake a worker deferred while it was busy;
///   • if the run is a worker, wake its conductor.
/// A no-op for ordinary (non-conductor, non-worker) runs.
pub async fn on_run_finished(app: &tauri::AppHandle, run_id: &str) {
    let Some(cst) = app.try_state::<crate::conductor::ConductorState>() else {
        return;
    };
    let cst = cst.inner().clone();
    // Read for every run, so a worker's note does not outlive its exit.
    let stop_asked = super::nudge_delivery::take_stop_asked(run_id);

    // A finishing conductor frees its slot BEFORE we consider any worker wake, so
    // a worker that finished during the conductor's turn can wake it next.
    if cst.session(run_id).is_some() {
        let (lost, wake) = conductor_exited(&db_from(app), &cst, run_id, stop_asked).await;
        if lost == super::nudge_delivery::Lost::GaveUp {
            super::nudge_delivery::report_lost(app, run_id, "its sidecar exited before the turn started");
        }
        if wake {
            wake_conductor(app, &cst, run_id).await;
        }
        if lost == super::nudge_delivery::Lost::Resend {
            super::nudge_delivery::resend_done(run_id);
        }
        return;
    }

    // Closes the worker's routing row; a FAIL retried one tier up wakes no one yet.
    if crate::runs::routing::escalate::on_worker_finished(app, run_id).await {
        return;
    }
    super::idle::settle_exit(&db_from(app), run_id).await;
    wake_conductor_for_worker(app, &cst, run_id).await;
}

/// A conductor's sidecar exited: what became of the nudge waiting for its
/// turn, and whether to wake it now.
async fn conductor_exited(db: &Db, cst: &ConductorState, run_id: &str, stop_asked: bool) -> (super::nudge_delivery::Lost, bool) {
    // Stopped on purpose: the user's Stop / Cancel, or a quota stop (a resume
    // would hit the same budget lock). Known from the ask, and from the
    // `cancelled` the drain wrote before this event. Free the slot, but no
    // wake: one deferred meanwhile, or a resend, would start again the
    // conductor the user just stopped.
    if stop_asked || super::tools::worker_status(db, run_id).await.is_ok_and(|s| s == "cancelled") {
        super::nudge_delivery::forget(run_id);
        cst.turn_ended(run_id);
        return (super::nudge_delivery::Lost::No, false);
    }
    // CO-11: a nudge still waiting for its turn was never read; its
    // workers are behind the mark still, so a wake names them again.
    let lost = super::nudge_delivery::exited(run_id);
    let wake = cst.turn_ended(run_id) || lost == super::nudge_delivery::Lost::Resend;
    (lost, wake)
}

/// A conductor's turn began while a nudge waited for it: the nudge was
/// delivered, so its workers count as reported now (CO-11).
pub async fn on_turn_started(app: &tauri::AppHandle, run_id: &str) {
    crate::conductor::worker_results::confirm(&db_from(app), run_id).await;
}

/// A worker's turn ended while background tasks keep its sidecar up (BG-04):
/// wake its conductor now. Its routing row and a FAIL retry wait for the exit
/// (`on_run_finished`). Nothing when it is no longer idle: a new turn began
/// (its end comes back here) or it exited (its `Exited` follows).
pub async fn on_worker_turn_ended(app: &tauri::AppHandle, run_id: &str) {
    let Some(cst) = app.try_state::<crate::conductor::ConductorState>() else {
        return;
    };
    if super::idle::idle_turn(&registry_from(app), run_id).await.is_none() {
        return;
    }
    wake_conductor_for_worker(app, cst.inner(), run_id).await;
}

/// If `worker_run_id` is a worker of a live (tracked) conductor, wake that
/// conductor. No-op when the run isn't a worker or its conductor is a
/// finished/forgotten session.
async fn wake_conductor_for_worker(
    app: &tauri::AppHandle,
    cst: &crate::conductor::ConductorState,
    worker_run_id: &str,
) {
    let db = db_from(app);

    // DB is the source of truth for the role + conductor link.
    let row = match sqlx::query("SELECT role, conductor_run_id FROM runs WHERE id = ?")
        .bind(worker_run_id)
        .fetch_optional(&db)
        .await
    {
        Ok(Some(r)) => r,
        _ => return,
    };
    let role: Option<String> = row.get("role");
    if role.as_deref() != Some("worker") {
        return;
    }
    let Some(conductor_run_id) = row.get::<Option<String>, _>("conductor_run_id") else {
        return;
    };

    // Only wake a conductor we still track in memory — it has a live token so the
    // resumed run keeps its `session_*` tools. A finished/forgotten conductor is
    // left alone.
    if cst.session(&conductor_run_id).is_none() {
        return;
    }

    wake_conductor(app, cst, &conductor_run_id).await;
}

/// Nudge a conductor to read its finished workers. Three cases:
///   • mid-turn → defer; the nudge is delivered when that turn ends (injecting
///     now would collide with the in-flight turn);
///   • turn over but sidecar still alive (DB `running`, e.g. kept up by a
///     backgrounded Bash) → send the nudge straight to the live sidecar;
///   • sidecar exited → resume the conductor, then send the nudge.
/// A burst of workers finishing produces one nudge naming (and carrying the
/// reports of) every worker that finished since the last one.
async fn wake_conductor(
    app: &tauri::AppHandle,
    cst: &crate::conductor::ConductorState,
    conductor_run_id: &str,
) {
    // Server down (the switch went off and nothing was left running): a resume
    // would be a plain run that cannot follow the nudge.
    if cst.port() == 0 {
        return;
    }
    let db = db_from(app);

    if cst.defer_wake_if_busy(conductor_run_id) {
        return;
    }
    let alive = match super::tools::worker_status(&db, conductor_run_id).await {
        Ok(s) => s == "running",
        Err(_) => return,
    };
    if !cst.begin_wake_turn(conductor_run_id) {
        return;
    }

    let idle = super::idle::idle_turns(&registry_from(app)).await;
    let mut results = crate::conductor::worker_results::collect(&db, conductor_run_id, &idle).await;
    // The conductor already read every one of them with session_read (often
    // right after session_wait, CO-10): a wake would cost a whole model call
    // over its context just to repeat that. Skip it, move the mark past them,
    // and give the slot back; a wake deferred in the meantime goes out now.
    let skip = crate::conductor::worker_results::skip_if_read(&db, &registry_from(app), conductor_run_id, &results).await;
    if skip == crate::conductor::worker_results::Skip::CardsInFile {
        cards_written(app, cst, conductor_run_id);
    }
    if skip != crate::conductor::worker_results::Skip::No {
        if cst.turn_ended(conductor_run_id) {
            Box::pin(wake_conductor(app, cst, conductor_run_id)).await;
        }
        return;
    }
    // Counted before the reports are read: a turn that begins after this is
    // not covered by them (`idle::settle_exit`).
    let idle_turns: Vec<(String, u64)> = results
        .iter()
        .filter(|r| r.status == "idle")
        .map(|r| (r.id.clone(), super::idle::turns(&r.id)))
        .collect();
    let nudge = crate::conductor::worker_results::nudge(&db, conductor_run_id, &mut results).await;

    let outcome = async {
        if !alive {
            let permission_mode = wake_permission_mode(cst, conductor_run_id)?;
            crate::commands::runs::resume_run_with(
                app.clone(),
                app.state::<Db>(),
                app.state::<RunRegistry>(),
                conductor_run_id.to_string(),
                Some(permission_mode),
                None,
                None,
                None,
                Some(false),
                false,
            )
            .await?;
        }
        let registry = registry_from(app);
        let send = crate::commands::runs::send_user_message_inner(
            &db,
            &registry,
            crate::commands::runs::SendUserMessagePayload {
                run_id: conductor_run_id.to_string(),
                content: nudge.clone(),
                images: Vec::new(),
                override_budget: false,
                quotes: Vec::new(),
                quote_set: None,
            },
            false,
        );
        crate::conductor::worker_results::deliver(&registry, conductor_run_id, &results, idle_turns.clone(), send).await
    }
    .await;

    if let Err(e) = outcome {
        // Couldn't wake now (budget gate, lost race, sidecar shutting down…).
        // Release the slot and keep the wake pending: if the live sidecar was on
        // its way out, its exit (`run:done`) delivers it via a resume instead.
        eprintln!("conductor auto-wake failed for {}: {}", conductor_run_id, e);
        if super::nudge_delivery::failed(conductor_run_id) {
            super::nudge_delivery::report_lost(app, conductor_run_id, &e);
        }
        cst.turn_ended(conductor_run_id);
        if alive {
            cst.defer_wake(conductor_run_id);
        }
    }
}

/// Cards went into the log file of a conductor no longer live. Its open
/// session stopped listening at `run:done`, so it is told to re-read the log,
/// the way an outside change to a session is (`runs::session_watcher`).
fn cards_written(app: &tauri::AppHandle, cst: &ConductorState, conductor_run_id: &str) {
    use tauri::Emitter;
    let Some(project_id) = cst.session(conductor_run_id).map(|s| s.project_id) else { return };
    let _ = app.emit("sessions:changed", serde_json::json!({ "project_id": project_id, "run_id": conductor_run_id }));
}

/// The mode a woken conductor resumes with: the one it last ran with. Without
/// it the resume would fall back to `default_permission_mode`, which may be
/// looser (a `plan` session woken in bypass, then free to spawn bypass workers).
/// Unknown (never stored, `launch_mode`) means no wake: guessing could loosen it.
pub(super) fn wake_permission_mode(cst: &ConductorState, conductor_run_id: &str) -> Result<String, String> {
    cst.session(conductor_run_id)
        .and_then(|s| s.permission_mode)
        .ok_or_else(|| "its permission mode is unknown; resume it by hand".to_string())
}

fn db_from(app: &tauri::AppHandle) -> Db {
    app.state::<Db>().inner().clone()
}

fn registry_from(app: &tauri::AppHandle) -> RunRegistry {
    app.state::<RunRegistry>().inner().clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conductor::nudge_delivery::{exited, prompt_written, sending, Lost};
    use crate::conductor::worker_results::{collect, WorkerResult, NUDGE_OPENING};
    use std::collections::HashMap;

    async fn db(conductor: &str, status: &str) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')")
            .execute(&db)
            .await
            .unwrap();
        for (id, st, of, at) in [(conductor, status, None, None), ("w1", "done", Some(conductor), Some("2026-01-03T00:00:00Z"))] {
            sqlx::query(
                "INSERT INTO runs (id, project_id, type, engine, status, created_at, conductor_run_id, finished_at, last_activity_at)
                 VALUES (?, 'p', 'session', 'claude', ?, '2026-01-01', ?, ?, '2026-01-02T00:00:00Z')",
            )
            .bind(id)
            .bind(st)
            .bind(of)
            .bind(at)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    fn cst(conductor: &str) -> ConductorState {
        let cst = ConductorState::new();
        cst.register_session(conductor, "p", 3);
        cst
    }

    /// A nudge for `w1` written into the conductor, its turn not begun.
    fn nudge_waiting(conductor: &str) {
        let w1 = WorkerResult {
            id: "w1".into(),
            title: String::new(),
            status: "done".into(),
            finished_at: "2026-01-03T00:00:00Z".into(),
            duration_ms: None,
            total_tokens: None,
            retried: None,
        };
        sending(conductor, &[w1], Vec::new());
        prompt_written(conductor, NUDGE_OPENING);
    }

    async fn set_status(db: &Db, id: &str, status: &str) {
        sqlx::query("UPDATE runs SET status = ? WHERE id = ?").bind(status).bind(id).execute(db).await.unwrap();
    }

    /// M1: a Stop (the run ends `cancelled`) before the nudge's turn began
    /// neither resumes the conductor nor keeps the nudge; its worker stays
    /// unreported, so the next wake names it again. A wake deferred during
    /// the stopped turn does not resume it either.
    #[tokio::test]
    async fn a_stop_before_the_nudges_turn_does_not_resume_the_conductor() {
        let db = db("c-stop", "cancelled").await;
        let cst = cst("c-stop");
        nudge_waiting("c-stop");
        cst.defer_wake("c-stop");
        assert_eq!(conductor_exited(&db, &cst, "c-stop", false).await, (Lost::No, false));
        assert_eq!(exited("c-stop"), Lost::No, "the nudge is gone");
        assert!(!cst.turn_ended("c-stop"), "the deferred wake went with the stop");
        let left: Vec<_> = collect(&db, "c-stop", &HashMap::new()).await.into_iter().map(|w| w.id).collect();
        assert_eq!(left, ["w1"]);
    }

    /// M1: stopped again (the next wake's nudge, or the resend's) → still no
    /// "failed twice", which is for nudges the app lost, not ones the user stopped.
    #[tokio::test]
    async fn a_second_stop_is_not_reported_as_a_lost_nudge() {
        let db = db("c-stop2", "done").await;
        let cst = cst("c-stop2");
        nudge_waiting("c-stop2");
        assert_eq!(conductor_exited(&db, &cst, "c-stop2", false).await, (Lost::Resend, true));
        // The resend went out; the user stopped the resumed conductor.
        nudge_waiting("c-stop2");
        set_status(&db, "c-stop2", "cancelled").await;
        assert_eq!(conductor_exited(&db, &cst, "c-stop2", false).await, (Lost::No, false));
        nudge_waiting("c-stop2");
        assert_eq!(conductor_exited(&db, &cst, "c-stop2", false).await, (Lost::No, false));
    }

    /// The Stop is known from when it was asked (`turn_cut::on_cancel`), not
    /// from the row alone: a message sent right after it may have resumed the
    /// conductor, its row `running` again, before this exit is settled.
    #[tokio::test]
    async fn a_stop_is_known_even_once_the_row_runs_again() {
        let db = db("c-asked", "running").await;
        let cst = cst("c-asked");
        nudge_waiting("c-asked");
        assert_eq!(conductor_exited(&db, &cst, "c-asked", true).await, (Lost::No, false));
        assert_eq!(exited("c-asked"), Lost::No);
    }

    /// A Stop on a live run is noted for its exit; one on a run not live
    /// here leaves nothing behind for a later exit to misread.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_stop_asked_on_a_live_run_is_noted_once() {
        use crate::conductor::nudge_delivery::take_stop_asked;
        let registry = crate::runs::new_registry();
        let _live = crate::runs::bg_tasks::stop_tests::insert_live(&registry, "c-cancel", Default::default()).await;
        crate::runs::turn_cut::on_cancel(&registry, "c-cancel", true).await;
        crate::runs::turn_cut::on_cancel(&registry, "c-not-live", true).await;
        assert!(take_stop_asked("c-cancel"));
        assert!(!take_stop_asked("c-cancel"), "taken by its exit");
        assert!(!take_stop_asked("c-not-live"));
    }

    /// A conductor session dropped (deleted) takes its waiting nudge with it.
    #[test]
    fn an_unregistered_conductor_keeps_no_nudge() {
        let cst = cst("c-gone");
        nudge_waiting("c-gone");
        cst.unregister_session("c-gone");
        assert_eq!(exited("c-gone"), Lost::No);
    }

    /// CO-11 unchanged: a sidecar that exits on its own before the nudge's
    /// turn gets the nudge once more.
    #[tokio::test]
    async fn a_sidecar_gone_by_itself_still_gets_the_nudge_again() {
        let db = db("c-exit", "done").await;
        let cst = cst("c-exit");
        nudge_waiting("c-exit");
        assert_eq!(conductor_exited(&db, &cst, "c-exit", false).await, (Lost::Resend, true));
        set_status(&db, "c-exit", "failed").await;
        nudge_waiting("c-exit");
        assert_eq!(conductor_exited(&db, &cst, "c-exit", false).await, (Lost::GaveUp, false));
    }

    /// The wake needs a running app, so the source is checked: a wake whose
    /// workers were all read returns before any resume or nudge (CO-10).
    #[test]
    fn a_wake_for_workers_already_read_is_skipped_before_the_resume() {
        let src = include_str!("wake.rs").replace("\r\n", "\n");
        let body = &src[src.find("async fn wake_conductor(").unwrap()..];
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("missing {s}"));
        let skip = at("if skip != crate::conductor::worker_results::Skip::No {");
        assert!(at("worker_results::collect(&db, conductor_run_id, &idle)") < skip);
        assert!(skip < at("worker_results::nudge(&db, conductor_run_id, &mut results)"));
        assert!(skip < at("resume_run_with("));
        // CO-14: an idle worker counts as reported once the nudge's turn starts
        // (`worker_results::confirm`), not when the nudge is written.
        assert!(!body[..body.find("\n}\n").unwrap()].contains("note_reported"));
    }
}
