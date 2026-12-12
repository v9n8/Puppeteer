//! Waking a conductor when one of its workers finishes (auto-resume). Moved
//! out of `tools.rs` as is (CO-07): that file had reached the size the agents'
//! file reader stops at.

use sqlx::Row;
use tauri::Manager;

use super::ConductorState;
use crate::db::Db;
use crate::runs::RunRegistry;

/// Called (via the wake channel) when ANY run's sidecar exits. Closes the
/// conductor control loop so the human never has to prod it:
///   • if the run is a conductor, its turn is over: release its auto-wake slot,
///     settle a nudge that never started its turn, and deliver any wake a
///     worker deferred while it was busy;
///   • if the run is a worker, wake its conductor.
/// A no-op for ordinary (non-conductor, non-worker) runs. A conductor's turn
/// that ends with its sidecar alive comes to `on_conductor_turn_ended`.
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
        // Before a resume writes after them: cards pushed once the drain had
        // written the log a last time go into the file now (CO-31).
        if super::card_log::settle_exit(&db_from(app), run_id).await {
            cards_written(app, &cst, run_id);
        }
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
    wake_conductor_for_worker(app, &cst, run_id).await;
}

/// A conductor's turn ended while its sidecar lives on (CO-25). Only the slot
/// goes back and a deferred wake goes out: a nudge written but not begun is
/// still in that process, its turn ahead (it may be the queued prompt that
/// just began), so it is neither lost nor resent; and a Stop's note is left
/// for the exit it is about.
pub async fn on_conductor_turn_ended(app: &tauri::AppHandle, run_id: &str) {
    let Some(cst) = app.try_state::<crate::conductor::ConductorState>() else {
        return;
    };
    if conductor_turn_over(cst.inner(), run_id) {
        wake_conductor(app, cst.inner(), run_id).await;
    }
}

/// [`on_conductor_turn_ended`] short of the wake: whether one is due.
fn conductor_turn_over(cst: &ConductorState, run_id: &str) -> bool {
    cst.session(run_id).is_some() && cst.turn_ended(run_id)
}

/// A conductor's sidecar exited: what became of the nudge waiting for its
/// turn, and whether to wake it now.
async fn conductor_exited(db: &Db, cst: &ConductorState, run_id: &str, stop_asked: bool) -> (super::nudge_delivery::Lost, bool) {
    // Stopped on purpose: the user's Stop / Cancel, or a quota stop (a resume
    // would hit the same budget lock). Known from the ask, and from the
    // `cancelled` the drain wrote before this event. Free the slot, but no
    // wake: one deferred meanwhile, or a resend, would start again the
    // conductor the user just stopped. The deferred one is kept for the end
    // of its next turn, one the user starts (a5): its workers are still
    // unreported, and a turn's end is when a running conductor hears of them.
    if stop_asked || super::tools::worker_status(db, run_id).await.is_ok_and(|s| s == "cancelled") {
        super::nudge_delivery::forget(run_id);
        if cst.turn_ended(run_id) {
            cst.defer_wake(run_id);
        }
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

/// What a wake does, settled before any resume or send.
#[derive(Debug)]
enum Prepared {
    /// Nothing now: the server is down, the conductor is mid-turn (deferred),
    /// its row cannot be read, or another wake holds the slot.
    Nothing,
    /// The conductor had read every worker itself (CO-10).
    Skipped(crate::conductor::worker_results::Skip),
    Send(Nudge),
}

#[derive(Debug)]
struct Nudge {
    alive: bool,
    results: Vec<crate::conductor::worker_results::WorkerResult>,
    text: String,
}

/// Everything [`wake_conductor`] decides before it resumes or sends: it needs
/// no running app, so it is what the tests drive.
async fn prepare(db: &Db, registry: &RunRegistry, cst: &ConductorState, conductor_run_id: &str) -> Prepared {
    // Server down (the switch went off and nothing was left running): a resume
    // would be a plain run that cannot follow the nudge.
    if cst.port() == 0 {
        return Prepared::Nothing;
    }
    if cst.defer_wake_if_busy(conductor_run_id) {
        return Prepared::Nothing;
    }
    let alive = match super::tools::worker_status(db, conductor_run_id).await {
        Ok(s) => s == "running",
        Err(_) => return Prepared::Nothing,
    };
    if !cst.begin_wake_turn(conductor_run_id) {
        return Prepared::Nothing;
    }

    let idle = super::idle::idle_turns(registry).await;
    let mut results = crate::conductor::worker_results::collect(db, conductor_run_id, &idle).await;
    // The conductor already read every one of them with session_read (often
    // right after session_wait, CO-10): a wake would cost a whole model call
    // over its context just to repeat that. Skip it and move the mark past them.
    let skip = crate::conductor::worker_results::skip_if_read(db, registry, conductor_run_id, &results).await;
    if skip != crate::conductor::worker_results::Skip::No {
        return Prepared::Skipped(skip);
    }
    // Read only once the nudge's turn starts (CO-14, `worker_results::confirm`).
    let text = crate::conductor::worker_results::nudge(db, conductor_run_id, &mut results).await;
    Prepared::Send(Nudge { alive, results, text })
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
    let db = db_from(app);
    let Nudge { alive, results, text: nudge } = match prepare(&db, &registry_from(app), cst, conductor_run_id).await {
        Prepared::Nothing => return,
        Prepared::Skipped(skip) => {
            if skip == crate::conductor::worker_results::Skip::CardsInFile {
                cards_written(app, cst, conductor_run_id);
            }
            // The slot goes back; a wake deferred in the meantime goes out now.
            if cst.turn_ended(conductor_run_id) {
                Box::pin(wake_conductor(app, cst, conductor_run_id)).await;
            }
            return;
        }
        Prepared::Send(n) => n,
    };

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
        crate::conductor::worker_results::deliver(&registry, conductor_run_id, &results, send).await
    }
    .await;

    if let Err(e) = outcome {
        // Couldn't wake now (budget gate, lost race, sidecar shutting down…).
        // Release the slot and keep the wake pending: if the live sidecar was on
        // its way out, its exit (`run:done`) delivers it via a resume instead.
        eprintln!("conductor auto-wake failed for {}: {}", conductor_run_id, e);
        if crate::commands::runs::session_selection::is_refusal(&e) {
            super::nudge_delivery::report_refused(app, conductor_run_id, &e);
        } else if lost_twice(&db, conductor_run_id).await {
            super::nudge_delivery::report_lost(app, conductor_run_id, &e);
        }
        cst.turn_ended(conductor_run_id);
        if alive {
            cst.defer_wake(conductor_run_id);
        }
    }
}

/// A failed wake forgets its nudge; whether that was the resend, lost for
/// good. Not when the user stopped the conductor meanwhile (the resume or the
/// send then fails): that is a Stop, not a lost nudge (a3).
async fn lost_twice(db: &Db, conductor_run_id: &str) -> bool {
    super::nudge_delivery::failed(conductor_run_id)
        && !super::nudge_delivery::is_stop_asked(conductor_run_id)
        && !super::tools::worker_status(db, conductor_run_id).await.is_ok_and(|s| s == "cancelled")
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
        for (id, st, of, at) in [(conductor.to_string(), status, None, None), (w1(conductor), "done", Some(conductor), Some("2026-01-03T00:00:00Z"))] {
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

    /// The worker every fixture conductor has: its own id, since the reads
    /// and cards it gets are kept in maps shared by every test (CO-28).
    fn w1(conductor: &str) -> String {
        format!("w1@{conductor}")
    }

    fn cst(conductor: &str) -> ConductorState {
        let cst = ConductorState::new();
        cst.register_session(conductor, "p", 3);
        cst
    }

    /// A nudge for its `w1` written into the conductor, its turn not begun.
    fn nudge_waiting(conductor: &str) {
        let w1 = WorkerResult {
            id: w1(conductor),
            title: String::new(),
            status: "done".into(),
            finished_at: "2026-01-03T00:00:00Z".into(),
            duration_ms: None,
            total_tokens: None,
            retried: None,
        };
        sending(conductor, &[w1]);
        prompt_written(conductor, NUDGE_OPENING);
    }

    async fn set_status(db: &Db, id: &str, status: &str) {
        sqlx::query("UPDATE runs SET status = ? WHERE id = ?").bind(status).bind(id).execute(db).await.unwrap();
    }

    /// M1: a Stop (the run ends `cancelled`) before the nudge's turn began
    /// neither resumes the conductor nor keeps the nudge; its worker stays
    /// unreported, so the next wake names it again. A wake deferred during
    /// the stopped turn does not resume it either: it waits for the end of
    /// the next turn, one the user starts (a5).
    #[tokio::test]
    async fn a_stop_before_the_nudges_turn_does_not_resume_the_conductor() {
        let db = db("c-stop", "cancelled").await;
        let cst = cst("c-stop");
        nudge_waiting("c-stop");
        cst.defer_wake("c-stop");
        assert_eq!(conductor_exited(&db, &cst, "c-stop", false).await, (Lost::No, false));
        assert_eq!(exited("c-stop"), Lost::No, "the nudge is gone");
        assert!(cst.turn_ended("c-stop"), "the deferred wake waits for the next turn's end");
        assert!(!cst.turn_ended("c-stop"), "once");
        let left: Vec<_> = collect(&db, "c-stop", &HashMap::new()).await.into_iter().map(|w| w.id).collect();
        assert_eq!(left, [w1("c-stop")]);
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
        assert!(!cst.turn_ended("c-asked"), "no wake deferred, none kept");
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
        let cst = cst("c-gone-unregistered");
        nudge_waiting("c-gone-unregistered");
        cst.unregister_session("c-gone-unregistered");
        assert_eq!(exited("c-gone-unregistered"), Lost::No);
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

    fn live_cst(conductor: &str) -> ConductorState {
        let cst = cst(conductor);
        cst.set_port(1);
        cst
    }

    /// CO-10/19: a wake for workers the conductor read itself is skipped: no
    /// nudge waits for a turn, and the mark moves past them.
    #[tokio::test]
    async fn a_wake_for_workers_already_read_sends_no_nudge() {
        let db = db("c-read", "done").await;
        let cst = live_cst("c-read");
        crate::conductor::nudge_reports::mark_read(&w1("c-read"), "2026-01-03T00:00:00Z");
        let got = prepare(&db, &crate::runs::new_registry(), &cst, "c-read").await;
        assert!(matches!(got, Prepared::Skipped(_)), "{got:?}");
        assert_eq!(exited("c-read"), Lost::No);
        assert!(collect(&db, "c-read", &HashMap::new()).await.is_empty());
    }

    /// A wake for an unread worker builds its nudge, but nothing counts as
    /// reported yet: neither the mark nor an idle worker's turn (CO-14).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_wake_names_unread_workers_without_reporting_them() {
        let db = db("c-unread", "running").await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, status, created_at, conductor_run_id) VALUES ('w-idle-plan', 'p', 'session', 'claude', 'running', 'c', 'c-unread')",
        )
        .execute(&db)
        .await
        .unwrap();
        let registry = crate::runs::new_registry();
        let gate = crate::runs::TurnGate { turn_ended_at: Some("2026-01-04T00:00:00Z".into()), ..Default::default() };
        let _live = crate::runs::bg_tasks::stop_tests::insert_live(&registry, "w-idle-plan", gate).await;
        crate::conductor::turn_key::turn_began_at("w-idle-plan", "2026-01-03T12:00:00Z".parse().unwrap());
        let cst = live_cst("c-unread");

        let Prepared::Send(nudge) = prepare(&db, &registry, &cst, "c-unread").await else { panic!("no nudge") };
        assert!(nudge.alive);
        assert!(nudge.text.starts_with(NUDGE_OPENING) && nudge.text.contains("- worker w-idle-p (idle)"));
        assert!(!crate::conductor::nudge_reports::all_read(&nudge.results[1..]), "its turn not read yet");
        assert_eq!(exited("c-unread"), Lost::No, "nothing sent yet");
        assert_eq!(collect(&db, "c-unread", &HashMap::new()).await.len(), 1);
        // It exits before the nudge's turn began: its exit is still news.
        set_status(&db, "w-idle-plan", "done").await;
        sqlx::query("UPDATE runs SET finished_at = '2026-01-05T00:00:00Z' WHERE id = 'w-idle-plan'").execute(&db).await.unwrap();
        let idle = nudge.results.iter().find(|r| r.id == "w-idle-plan").unwrap().clone();
        let exit = WorkerResult { finished_at: "2026-01-05T00:00:00Z".into(), ..idle };
        assert!(!crate::conductor::nudge_reports::all_read(&[exit]));
    }

    /// No wake with the server down; one for a conductor mid-turn waits for
    /// that turn's end.
    #[tokio::test]
    async fn a_wake_waits_for_the_server_and_the_conductors_turn() {
        let db = db("c-wait", "running").await;
        let cst = cst("c-wait");
        assert!(matches!(prepare(&db, &crate::runs::new_registry(), &cst, "c-wait").await, Prepared::Nothing));
        cst.set_port(1);
        cst.turn_started("c-wait");
        assert!(matches!(prepare(&db, &crate::runs::new_registry(), &cst, "c-wait").await, Prepared::Nothing));
        assert!(cst.turn_ended("c-wait"), "deferred to the turn's end");
    }

    /// An idle worker `id` of `conductor`: its turn began at `began` and
    /// ended at `ended`, its sidecar still up.
    #[cfg(unix)]
    async fn idle_worker(db: &Db, registry: &RunRegistry, conductor: &str, id: &str, began: &str, ended: &str) -> crate::runs::bg_tasks::stop_tests::Echo {
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, status, created_at, conductor_run_id) VALUES (?, 'p', 'session', 'claude', 'running', 'c', ?)")
            .bind(id)
            .bind(conductor)
            .execute(db)
            .await
            .unwrap();
        crate::conductor::turn_key::turn_began_at(id, began.parse().unwrap());
        let gate = crate::runs::TurnGate { turn_ended_at: Some(ended.into()), ..Default::default() };
        crate::runs::bg_tasks::stop_tests::insert_live(registry, id, gate).await
    }

    /// The worker's sidecar exited at `at`.
    async fn worker_exited(db: &Db, registry: &RunRegistry, id: &str, at: &str) {
        registry.lock().await.remove(id);
        sqlx::query("UPDATE runs SET status = 'done', finished_at = ? WHERE id = ?").bind(at).bind(id).execute(db).await.unwrap();
    }

    /// The conductor took the nudge `prepare` built: written, its turn begun.
    async fn nudge_read(db: &Db, registry: &RunRegistry, conductor: &'static str, nudge: &Nudge) {
        let send = async {
            prompt_written(conductor, NUDGE_OPENING);
            Ok::<(), String>(())
        };
        crate::conductor::worker_results::deliver(registry, conductor, &nudge.results, send).await.unwrap();
        crate::conductor::worker_results::confirm(db, conductor).await;
    }

    /// A2: a nudge naming an idle worker begins its turn only after that
    /// worker exited and was resumed (`session_send`) into a new turn. The new
    /// turn is not the one the nudge named: its end still wakes the conductor.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_resumed_workers_new_turn_is_not_taken_for_the_one_a_nudge_named() {
        let db = db("c-a2", "running").await;
        let registry = crate::runs::new_registry();
        let _w = idle_worker(&db, &registry, "c-a2", "w-a2", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
        let cst = live_cst("c-a2");
        let Prepared::Send(nudge) = prepare(&db, &registry, &cst, "c-a2").await else { panic!("no nudge") };
        assert!(nudge.results.iter().any(|r| r.id == "w-a2" && r.status == "idle"));
        sending("c-a2", &nudge.results);
        worker_exited(&db, &registry, "w-a2", "2026-01-03T10:06:00Z").await;
        crate::conductor::turn_key::turn_began_at("w-a2", "2026-01-03T11:00:00Z".parse().unwrap());
        nudge_read(&db, &registry, "c-a2", &nudge).await;
        worker_exited(&db, &registry, "w-a2", "2026-01-03T11:30:00Z").await;
        cst.turn_ended("c-a2");
        let Prepared::Send(next) = prepare(&db, &registry, &cst, "c-a2").await else { panic!("the new turn's end must wake it") };
        assert_eq!(next.results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["w-a2"]);
    }

    /// B1: an idle worker whose nudge (and card) went through exits with no
    /// turn since: the same turn, so no nudge and no second card.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_idle_worker_exiting_with_no_turn_since_gets_one_card() {
        let db = db("c-b1", "running").await;
        let registry = crate::runs::new_registry();
        let _c = crate::runs::bg_tasks::stop_tests::insert_live(&registry, "c-b1", Default::default()).await;
        let _w = idle_worker(&db, &registry, "c-b1", "w-b1", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
        let cst = live_cst("c-b1");
        let Prepared::Send(nudge) = prepare(&db, &registry, &cst, "c-b1").await else { panic!("no nudge") };
        nudge_read(&db, &registry, "c-b1", &nudge).await;
        worker_exited(&db, &registry, "w-b1", "2026-01-03T10:20:00Z").await;
        cst.turn_ended("c-b1");
        let got = prepare(&db, &registry, &cst, "c-b1").await;
        assert!(matches!(got, Prepared::Skipped(_)), "{got:?}");
        let log = registry.lock().await.get("c-b1").unwrap().log_buf.clone();
        let log = log.lock().await.pending().to_owned();
        let cards: Vec<_> = log.lines().filter(|l| l.contains("\"w-b1\"")).collect();
        assert_eq!(cards.len(), 1, "{log}");
        assert_eq!(exited("c-b1"), Lost::No, "no nudge waits");
    }

    /// CO-10 kept: an idle worker read with `session_read` (its turn's end as
    /// the key) that exits with no turn since wakes no one; one that began a
    /// turn after the read does.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_exit_after_a_read_turn_wakes_only_after_a_new_turn() {
        use crate::conductor::nudge_reports::mark_read;
        let db = db("c-co10", "running").await;
        let registry = crate::runs::new_registry();
        let _q = idle_worker(&db, &registry, "c-co10", "w-co10-quiet", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
        let _b = idle_worker(&db, &registry, "c-co10", "w-co10-woken", "2026-01-03T10:00:00Z", "2026-01-03T10:05:00Z").await;
        mark_read(&w1("c-co10"), "2026-01-03T00:00:00Z");
        for id in ["w-co10-quiet", "w-co10-woken"] {
            mark_read(id, "2026-01-03T10:05:00Z");
        }
        crate::conductor::turn_key::turn_began_at("w-co10-woken", "2026-01-03T10:10:00Z".parse().unwrap());
        worker_exited(&db, &registry, "w-co10-quiet", "2026-01-03T10:20:00Z").await;
        let cst = live_cst("c-co10");
        assert!(matches!(prepare(&db, &registry, &cst, "c-co10").await, Prepared::Skipped(_)));
        cst.turn_ended("c-co10");
        worker_exited(&db, &registry, "w-co10-woken", "2026-01-03T10:30:00Z").await;
        let Prepared::Send(nudge) = prepare(&db, &registry, &cst, "c-co10").await else { panic!("a new turn is news") };
        assert_eq!(nudge.results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["w-co10-woken"]);
    }

    /// A1: the nudge queued behind the user's turn is written as that turn
    /// ends. That end is a turn end, not an exit: no resend, no report; the
    /// nudge's own turn then moves the mark, once.
    #[tokio::test]
    async fn a_turn_end_leaves_the_queued_nudge_to_its_turn() {
        let db = db("c-turn-end", "running").await;
        let cst = cst("c-turn-end");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        cst.set_wake_sender(tx);
        cst.notify_conductor_turn_ended("c-turn-end".into());
        assert!(matches!(rx.try_recv(), Ok(crate::conductor::WakeEvent::ConductorTurnEnded(id)) if id == "c-turn-end"));
        nudge_waiting("c-turn-end");
        assert!(!conductor_turn_over(&cst, "c-turn-end"), "nothing deferred, no wake");
        assert!(crate::conductor::nudge_delivery::is_written("c-turn-end"), "still the turn ahead");
        crate::conductor::worker_results::confirm(&db, "c-turn-end").await;
        assert!(collect(&db, "c-turn-end", &HashMap::new()).await.is_empty(), "the mark moved past its w1");
        assert_eq!(crate::conductor::nudge_delivery::started("c-turn-end"), None, "moved once");
        assert_eq!(exited("c-turn-end"), Lost::No, "no nudge left to resend");
        // A wake deferred during that turn goes out at its end.
        cst.defer_wake("c-turn-end");
        assert!(conductor_turn_over(&cst, "c-turn-end"));
    }

    /// a4: a Stop asked while a turn end waits in the channel is still known
    /// at the exit that follows; the turn end does not take it.
    #[test]
    fn a_turn_end_leaves_the_stop_note_to_the_exit() {
        use crate::conductor::nudge_delivery::{stop_asked, take_stop_asked};
        let cst = cst("c-turn-stop");
        stop_asked("c-turn-stop");
        conductor_turn_over(&cst, "c-turn-stop");
        assert!(take_stop_asked("c-turn-stop"));
    }

    /// a4: an exit no consumer settles (before the MCP server starts) takes
    /// its Stop note with it; with a consumer the note waits for it.
    #[test]
    fn an_exit_nobody_settles_leaves_no_stop_note() {
        use crate::conductor::nudge_delivery::{stop_asked, take_stop_asked};
        let cst = cst("c-no-consumer");
        stop_asked("c-no-consumer");
        cst.notify_run_finished("c-no-consumer".into());
        assert!(!take_stop_asked("c-no-consumer"), "a later exit is not a Stop");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        cst.set_wake_sender(tx);
        stop_asked("c-no-consumer");
        cst.notify_run_finished("c-no-consumer".into());
        assert!(take_stop_asked("c-no-consumer"), "left for the consumer");
    }

    /// a3: the resend's wake fails because the user stopped the conductor
    /// meanwhile: forgotten, not reported as lost twice. Without a Stop it is.
    #[tokio::test]
    async fn a_resend_cut_by_a_stop_is_not_lost_twice() {
        use crate::conductor::nudge_delivery::{stop_asked, take_stop_asked};
        let db = db("c-resend-stop", "running").await;
        nudge_waiting("c-resend-stop");
        assert_eq!(exited("c-resend-stop"), Lost::Resend);
        stop_asked("c-resend-stop");
        assert!(!lost_twice(&db, "c-resend-stop").await);
        assert!(take_stop_asked("c-resend-stop"), "left for its exit");
        nudge_waiting("c-resend-stop");
        assert_eq!(exited("c-resend-stop"), Lost::Resend);
        set_status(&db, "c-resend-stop", "cancelled").await;
        assert!(!lost_twice(&db, "c-resend-stop").await);
        set_status(&db, "c-resend-stop", "running").await;
        nudge_waiting("c-resend-stop");
        assert_eq!(exited("c-resend-stop"), Lost::Resend);
        assert!(lost_twice(&db, "c-resend-stop").await);
    }

    /// A deleted run takes its turns, its read report and its cards along:
    /// none of them is needed again, and nothing else would clear them.
    #[test]
    fn a_deleted_run_leaves_no_turn_state_behind() {
        use crate::conductor::nudge_delivery::{carded, uncarded};
        use crate::conductor::turn_key::{of, turn_began_at, TurnKey};
        let cst = cst("c-deleted");
        let at = "2026-01-03T10:05:00Z";
        turn_began_at("w-deleted", "2026-01-03T10:00:00Z".parse().unwrap());
        crate::conductor::nudge_reports::mark_read("w-deleted", at);
        let w = WorkerResult { id: "w-deleted".into(), title: String::new(), status: "idle".into(), finished_at: at.into(), duration_ms: None, total_tokens: None, retried: None };
        carded("c-deleted", std::slice::from_ref(&w));
        cst.unregister_session("w-deleted");
        cst.unregister_session("c-deleted");
        assert_eq!(of("w-deleted", at), TurnKey::At(at.into()));
        assert!(!crate::conductor::nudge_reports::all_read(std::slice::from_ref(&w)));
        assert_eq!(uncarded("c-deleted", std::slice::from_ref(&w)).len(), 1);
    }

    /// A wake that begins names every worker since the mark, so it covers one
    /// deferred earlier (kept over a Stop, a5): that one does not go out again,
    /// empty, at the end of its turn.
    #[test]
    fn a_wake_that_begins_covers_one_deferred_earlier() {
        let cst = cst("c-cover");
        cst.defer_wake("c-cover");
        assert!(cst.begin_wake_turn("c-cover"));
        assert!(!cst.turn_ended("c-cover"));
    }
}
