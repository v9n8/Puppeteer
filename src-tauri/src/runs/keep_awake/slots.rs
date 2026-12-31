//! The schedule part of the keep-awake hold: a slot of an enabled schedule is
//! near, so idle sleep must not stop it from firing.
//!
//! The runner claims a slot (moves `next_run_at` on) and opens its session in
//! the same tick, so the window closes on its own once the slot is claimed.
//! `GRACE` bounds a slot nobody claims (Schedules switched off, a stuck row),
//! so the hold never stays on for good.

use chrono::{DateTime, Duration, Utc};

use crate::db::Db;
use crate::features;

/// How long before a slot sleep is held off.
const LEAD: Duration = Duration::minutes(10);
/// How long after a slot that is still unclaimed sleep stays held off.
const GRACE: Duration = Duration::minutes(10);

/// Whether one of `slots` is within the window around `now`.
fn near(now: DateTime<Utc>, slots: &[DateTime<Utc>]) -> bool {
    slots.iter().any(|s| *s - LEAD <= now && now <= *s + GRACE)
}

/// Whether a slot of an enabled schedule is near and both switches (this
/// hold's and Schedules') are on. A failed read counts as no slot: the run
/// hold and Remote Control's are unaffected, and the next tick reads again.
pub(super) async fn soon(db: &Db, now: DateTime<Utc>) -> bool {
    if !features::is_on(db, super::SCHEDULES_FEATURE).await || !features::is_on(db, crate::schedules::FEATURE).await {
        return false;
    }
    // `list` leaves out what the runner never fires: the Trash and trashed projects.
    let schedules = match crate::schedules::list(db).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(event = "keep_awake_schedule_check_failed", error = %e);
            return false;
        }
    };
    let slots: Vec<_> = schedules
        .iter()
        .filter(|s| s.enabled && !s.proposed)
        .filter_map(|s| s.next_run_at.as_deref().and_then(crate::schedules::parse_stamp))
        .collect();
    near(now, &slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedules::tests::{db, input};
    use crate::schedules::{save, set_enabled, Timing};

    fn t(s: &str) -> DateTime<Utc> {
        crate::schedules::parse_stamp(s).unwrap()
    }

    const SLOT: &str = "2026-12-31T09:00:00Z";

    #[test]
    fn the_window_opens_ten_minutes_before_a_slot_and_closes_ten_after() {
        let slot = [t(SLOT)];
        assert!(!near(t("2026-12-31T08:49:00Z"), &slot), "before");
        assert!(near(t("2026-12-31T08:50:00Z"), &slot), "opens");
        assert!(near(t("2026-12-31T08:59:00Z"), &slot), "inside");
        assert!(near(t("2026-12-31T09:01:00Z"), &slot), "not claimed yet");
        assert!(near(t("2026-12-31T09:10:00Z"), &slot), "closes");
        assert!(!near(t("2026-12-31T09:11:00Z"), &slot), "after");
        assert!(!near(t("2026-12-31T08:55:00Z"), &[]), "no slot");
    }

    #[test]
    fn any_of_several_slots_opens_the_window() {
        let slots = [t("2026-12-31T07:00:00Z"), t(SLOT), t("2026-12-31T12:00:00Z")];
        assert!(near(t("2026-12-31T08:55:00Z"), &slots));
        assert!(!near(t("2026-12-31T10:00:00Z"), &slots));
    }

    async fn set(db: &Db, key: &str, on: bool) {
        crate::commands::settings::set_setting(db, key, if on { "true" } else { "false" }).await.unwrap();
    }

    /// An enabled schedule whose next slot is `SLOT`.
    async fn enabled_at_slot(db: &Db) -> String {
        let now = chrono::Local::now();
        let id = save(db, input(None, Timing::Interval { every_minutes: 30, anchor: None }), &now).await.unwrap().id;
        set_enabled(db, &id, true, &now).await.unwrap();
        sqlx::query("UPDATE schedules SET next_run_at = ? WHERE id = ?").bind(SLOT).bind(&id).execute(db).await.unwrap();
        id
    }

    #[tokio::test]
    async fn an_enabled_schedule_in_the_window_holds_only_with_both_switches_on() {
        let db = db().await;
        enabled_at_slot(&db).await;
        let now = t("2026-12-31T08:55:00Z");
        assert!(!soon(&db, now).await, "both switches off by default");
        set(&db, "feature.orchestration.schedules", true).await;
        assert!(!soon(&db, now).await, "this switch off");
        set(&db, "feature.app.keep_awake_schedules", true).await;
        assert!(soon(&db, now).await, "both on");
        assert!(!soon(&db, t("2026-12-31T08:40:00Z")).await, "too early");
        set(&db, "feature.orchestration.schedules", false).await;
        assert!(!soon(&db, now).await, "Schedules off");
    }

    #[tokio::test]
    async fn a_disabled_proposed_or_trashed_schedule_does_not_hold() {
        let db = db().await;
        set(&db, "feature.orchestration.schedules", true).await;
        set(&db, "feature.app.keep_awake_schedules", true).await;
        let now = t("2026-12-31T08:55:00Z");
        let id = enabled_at_slot(&db).await;
        assert!(soon(&db, now).await);

        for (change, what) in [
            ("UPDATE schedules SET enabled = 0 WHERE id = ?", "disabled"),
            ("UPDATE schedules SET proposed = 1 WHERE id = ?", "proposed"),
            ("UPDATE schedules SET deleted_at = 'd' WHERE id = ?", "trashed"),
        ] {
            sqlx::query(change).bind(&id).execute(&db).await.unwrap();
            assert!(!soon(&db, now).await, "{what}");
            sqlx::query("UPDATE schedules SET enabled = 1, proposed = 0, deleted_at = NULL WHERE id = ?")
                .bind(&id)
                .execute(&db)
                .await
                .unwrap();
            assert!(soon(&db, now).await, "{what}: restored");
        }
    }
}
