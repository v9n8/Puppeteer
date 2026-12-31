//! "Switch this on" on an agent's proposal (`schedule_propose`): one click switches
//! it on as proposed, the user's explicit go (an agent never enables one). Its
//! engine is pinned then, the Project's effective one when the proposal has none,
//! as a save would. Changing anything first goes through the editor's save.

use super::{get, next_run, stamp, Schedule, ENGINES, NO_TIME_LEFT};
use crate::db::Db;
use chrono::{DateTime, TimeZone, Utc};

/// Approving one that is not (or no longer) a proposal: a stale card must not switch
/// on a schedule the user has reviewed, and maybe switched off, since.
pub(crate) const NOT_PROPOSED: &str = "schedule_not_proposed: This schedule is not a proposal any more: it was already reviewed.";
/// Switching on or running a proposal another way (`set_enabled`, Run now).
pub(crate) const UNREVIEWED: &str =
    "schedule_proposed_unsaved: This schedule was proposed by an agent: switch it on from its card, or open it and save it first.";

/// Switches proposal `id` on: `proposed` cleared, engine pinned, next slot from `now`,
/// failure count and pause label cleared, all in one statement.
pub async fn approve<Tz: TimeZone>(db: &Db, id: &str, now: &DateTime<Tz>) -> Result<Schedule, String> {
    let s = get(db, id).await?;
    if !s.proposed {
        return Err(NOT_PROPOSED.into());
    }
    let next = s.timing.as_ref().and_then(|t| next_run(t, now)).ok_or(NO_TIME_LEFT)?;
    let engine = match s.engine.as_deref().map(str::trim).filter(|e| ENGINES.contains(e)) {
        Some(e) => e.to_string(),
        None => crate::commands::session_defaults::default_engine(db, &s.project_id).await,
    };
    // Only a save changes the timing or the engine, and it clears `proposed`: with
    // `proposed = 1` in the guard, what was read above is what gets switched on.
    let done = sqlx::query(
        "UPDATE schedules SET proposed = 0, enabled = 1, engine = ?, next_run_at = ?, consecutive_failures = 0,
            paused_reason = NULL, updated_at = ?
         WHERE id = ? AND proposed = 1 AND deleted_at IS NULL",
    )
    .bind(&engine)
    .bind(stamp(next))
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    if done == 0 {
        // Reviewed or trashed since the read: say which.
        get(db, id).await?;
        return Err(NOT_PROPOSED.into());
    }
    get(db, id).await
}

#[cfg(test)]
mod tests {
    use super::super::tests::{at, db};
    use super::super::{list, list_for_runner, save, set_enabled};
    use super::*;

    const DAILY_9: &str = r#"{"kind":"daily","times":["09:00"]}"#;

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(db).await.unwrap();
    }

    /// A proposal as `schedule_propose` writes it, from Session `r1`.
    async fn proposal(db: &Db, id: &str, timing: &str, engine: Option<&str>) {
        sqlx::query(
            "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, proposed, proposed_by_run_id, last_run_at, created_at, updated_at)
             VALUES (?, 'p1', 'PR report', 'List the PRs', ?, ?, 1, 'r1', 'l', 'c', 'c')",
        )
        .bind(id)
        .bind(engine)
        .bind(timing)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn approving_switches_on_with_the_next_slot() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        proposal(&db, "s1", DAILY_9, None).await;
        exec(&db, "UPDATE schedules SET consecutive_failures = 2, paused_reason = 'repeated_failures' WHERE id = 's1'").await;

        let s = approve(&db, "s1", &now).await.unwrap();
        assert!(s.enabled && !s.proposed);
        assert_eq!(s.next_run_at.as_deref(), Some("2026-11-08T02:00:00Z"));
        assert_eq!((s.consecutive_failures, s.paused_reason), (0, None));
        assert_eq!(s.engine.as_deref(), Some("claude"));
        assert_eq!(s.proposed_by_run_id.as_deref(), Some("r1"), "where it came from is kept");
        assert_eq!(s.last_run_at.as_deref(), Some("l"));
        assert_ne!(s.updated_at, "c");
    }

    #[tokio::test]
    async fn null_engine_gets_the_projects_engine() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        // (project override, app default) → pinned engine; a value that is no engine counts as unset.
        for (i, (project, global, want)) in [
            (Some("codex"), "claude", "codex"),
            (None, "codex", "codex"),
            (Some("gemini"), " codex ", "codex"),
            (Some("gemini"), "gpt", "claude"),
        ]
        .into_iter()
        .enumerate()
        {
            sqlx::query("UPDATE projects SET default_engine_override = ? WHERE id = 'p1'").bind(project).execute(&db).await.unwrap();
            sqlx::query("UPDATE settings SET value = ? WHERE key = 'default_engine'").bind(global).execute(&db).await.unwrap();
            let id = format!("s{i}");
            proposal(&db, &id, DAILY_9, None).await;
            let s = approve(&db, &id, &now).await.unwrap();
            assert_eq!(s.engine.as_deref(), Some(want), "{project:?} / {global}");
        }
    }

    #[tokio::test]
    async fn a_pinned_engine_is_kept() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        exec(&db, "UPDATE projects SET default_engine_override = 'claude' WHERE id = 'p1'").await;
        proposal(&db, "s1", DAILY_9, Some("codex")).await;
        assert_eq!(approve(&db, "s1", &now).await.unwrap().engine.as_deref(), Some("codex"));
        // A value no engine has is never stored as the pin.
        proposal(&db, "s2", DAILY_9, Some("gpt")).await;
        assert_eq!(approve(&db, "s2", &now).await.unwrap().engine.as_deref(), Some("claude"));
    }

    #[tokio::test]
    async fn an_already_reviewed_schedule_is_refused() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        proposal(&db, "s1", DAILY_9, None).await;
        let first = approve(&db, "s1", &now).await.unwrap();
        // A second click (another window, a stale card) changes nothing.
        let err = approve(&db, "s1", &at("2026-11-08T10:00:00+07:00")).await.unwrap_err();
        assert!(err.starts_with("schedule_not_proposed: "), "{err}");
        assert_eq!(get(&db, "s1").await.unwrap(), first);
        // Reviewed and switched off since: it stays off.
        set_enabled(&db, "s1", false, &now).await.unwrap();
        assert!(approve(&db, "s1", &now).await.unwrap_err().starts_with("schedule_not_proposed: "));
        assert!(!get(&db, "s1").await.unwrap().enabled);
    }

    #[tokio::test]
    async fn two_approvals_at_once_switch_it_on_once() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        proposal(&db, "s1", DAILY_9, None).await;
        let (a, b) = tokio::join!(approve(&db, "s1", &now), approve(&db, "s1", &now));
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1, "{a:?} / {b:?}");
        let err = a.err().or(b.err()).unwrap();
        assert!(err.starts_with("schedule_not_proposed: "), "{err}");
    }

    #[tokio::test]
    async fn a_proposal_with_no_time_left_is_refused() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        proposal(&db, "past", r#"{"kind":"once","at":"2026-11-01T09:00"}"#, None).await;
        proposal(&db, "broken", "not json", None).await;
        for id in ["past", "broken"] {
            let err = approve(&db, id, &now).await.unwrap_err();
            assert!(err.starts_with("schedule_no_time_left: "), "{id}: {err}");
            let s = get(&db, id).await.unwrap();
            assert!(s.proposed && !s.enabled && s.next_run_at.is_none() && s.engine.is_none(), "{id} unchanged");
        }
    }

    #[tokio::test]
    async fn a_trashed_or_unknown_proposal_is_refused() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        proposal(&db, "s1", DAILY_9, None).await;
        exec(&db, "UPDATE schedules SET deleted_at = 'd' WHERE id = 's1'").await;
        for id in ["s1", "nope"] {
            let err = approve(&db, id, &now).await.unwrap_err();
            assert!(err.starts_with("schedule_not_found: "), "{id}: {err}");
        }
        let enabled: i64 = sqlx::query_scalar("SELECT enabled FROM schedules WHERE id = 's1'").fetch_one(&db).await.unwrap();
        assert_eq!(enabled, 0, "still off in the Trash");
        // Restored, it is a proposal again.
        exec(&db, "UPDATE schedules SET deleted_at = NULL WHERE id = 's1'").await;
        assert!(approve(&db, "s1", &now).await.unwrap().enabled);
    }

    #[tokio::test]
    async fn the_source_session_title_is_read_with_the_schedule() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        exec(&db, "INSERT INTO runs (id, project_id, type, status, engine, created_at, title) VALUES ('r1', 'p1', 'session', 'done', 'claude', 'c', 'Clean old PRs')").await;
        proposal(&db, "s1", DAILY_9, None).await;
        let title = |s: Schedule| (s.proposed_by_run_id, s.proposed_by_run_title);
        let titled = (Some("r1".to_string()), Some("Clean old PRs".to_string()));
        assert_eq!(title(get(&db, "s1").await.unwrap()), titled);
        assert_eq!(title(list(&db).await.unwrap().remove(0)), titled);
        assert_eq!(title(list_for_runner(&db).await.unwrap().remove(0)), (Some("r1".into()), None), "the runner reads no runs");
        exec(&db, "UPDATE runs SET title = NULL WHERE id = 'r1'").await;
        assert_eq!(title(get(&db, "s1").await.unwrap()), (Some("r1".into()), Some(String::new())), "untitled: ''");
        exec(&db, "UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").await;
        assert_eq!(title(get(&db, "s1").await.unwrap()), (Some("r1".into()), None), "in the Trash: gone");
        // One made in the app has no source.
        let made = save(&db, super::super::tests::input(None, super::super::tests::daily("08:30")), &now).await.unwrap();
        assert_eq!(title(made), (None, None));
    }
}
