//! A schedule that keeps failing switches itself off: a project whose folder
//! is gone fails every slot, forever, and each failure notifies. A started
//! session sets the count back to 0 (`runner::record`), and switching the
//! schedule on again clears both the count and the reason (`set_enabled`).

use crate::db::Db;

/// Failed tick firings in a row that switch a schedule off.
pub const PAUSE_AFTER_FAILURES: i64 = 3;
/// `schedules.paused_reason` of a schedule switched off by [`count_failure`].
pub const REPEATED_FAILURES: &str = "repeated_failures";

/// Count one more failed tick firing of schedule `id`. `Ok(true)` when this
/// one switched it off. A schedule already off (the person switched it off
/// meanwhile, a `once` the claim used up) is left as it is.
pub async fn count_failure(db: &Db, id: &str) -> Result<bool, String> {
    // SET reads the old values on the right, so every CASE sees the same count.
    let failures: Option<i64> = sqlx::query_scalar(
        "UPDATE schedules SET consecutive_failures = consecutive_failures + 1,
            enabled = CASE WHEN consecutive_failures + 1 >= ?2 THEN 0 ELSE enabled END,
            paused_reason = CASE WHEN consecutive_failures + 1 >= ?2 THEN ?3 ELSE paused_reason END,
            next_run_at = CASE WHEN consecutive_failures + 1 >= ?2 THEN NULL ELSE next_run_at END
         WHERE id = ?1 AND enabled = 1
         RETURNING consecutive_failures",
    )
    .bind(id)
    .bind(PAUSE_AFTER_FAILURES)
    .bind(REPEATED_FAILURES)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(failures == Some(PAUSE_AFTER_FAILURES))
}
