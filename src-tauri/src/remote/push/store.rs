//! Push subscriptions (`remote_push_subscriptions`) and the push settings.

use super::coalesce::PushEvents;
use crate::db::Db;
use serde::Serialize;
use sqlx::Row;

/// Settings key: the desktop's per-kind switches (JSON [`PushEvents`]).
pub const KEY_PUSH_EVENTS: &str = "remote_push_events";
/// Settings key: push only while the user is away from the computer
/// (`"true"` / `"false"`; missing = on). Machine-local, like every `remote_*` key.
pub const KEY_PUSH_AWAY_ONLY: &str = "remote_push_away_only";
/// Settings key: optional VAPID contact (`mailto:` / `https:`); defaults to the
/// relay's origin.
pub const KEY_PUSH_CONTACT: &str = "remote_push_contact";

/// Cap on stored devices: each one costs an HTTPS request per notification.
pub const MAX_SUBSCRIPTIONS: i64 = 20;

/// One subscribed browser.
#[derive(Debug, Clone)]
pub struct Subscription {
    pub id: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub label: String,
    pub events: PushEvents,
    pub created_at: String,
    pub last_ok_at: Option<String>,
    /// The Host public key it subscribed with (base64url).
    pub vapid_key: String,
    /// Read by the store's own queries (and tests), not through this struct.
    #[cfg_attr(not(test), allow(dead_code))]
    pub session_tag: String,
    pub removed: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub auth_failures: i64,
    /// The last failed send (short, never the endpoint); cleared by a delivery.
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
    /// Why the Host removed it on its own ([`REMOVED_GONE`] / [`REMOVED_UNAUTHORIZED`]);
    /// `None` on a removed row means it was removed on the desktop.
    pub removed_reason: Option<String>,
    pub removed_at: Option<String>,
}

/// Consecutive 401/403 answers after which a subscription counts as gone.
pub const MAX_AUTH_FAILURES: i64 = 3;

/// `removed_reason`: the push service answered 404 / 410.
pub const REMOVED_GONE: &str = "gone";
/// `removed_reason`: the push service refused our key [`MAX_AUTH_FAILURES`] times in a row.
pub const REMOVED_UNAUTHORIZED: &str = "unauthorized";
/// Days a device the Host removed on its own stays in the desktop list.
pub const TOMBSTONE_SHOWN_DAYS: i64 = 7;
/// Days after which such a tombstone is deleted.
pub const TOMBSTONE_KEPT_DAYS: i64 = 30;

/// What the desktop list shows: never the endpoint or keys.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    pub created_at: String,
    pub last_ok_at: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
    pub removed_reason: Option<String>,
    pub removed_at: Option<String>,
}

impl From<&Subscription> for DeviceInfo {
    fn from(s: &Subscription) -> Self {
        DeviceInfo {
            id: s.id.clone(),
            label: s.label.clone(),
            created_at: s.created_at.clone(),
            last_ok_at: s.last_ok_at.clone(),
            last_error: s.last_error.clone(),
            last_error_at: s.last_error_at.clone(),
            removed_reason: s.removed_reason.clone(),
            removed_at: s.removed_at.clone(),
        }
    }
}

const COLUMNS: &str =
    "id, endpoint, p256dh, auth, label, events, created_at, last_ok_at, vapid_key, session_tag, removed_at, auth_failures, \
     last_error, last_error_at, removed_reason";

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Subscription {
    let removed_at: Option<String> = r.get("removed_at");
    Subscription {
        id: r.get("id"),
        endpoint: r.get("endpoint"),
        p256dh: r.get("p256dh"),
        auth: r.get("auth"),
        label: r.get("label"),
        events: PushEvents::from_list(&r.get::<String, _>("events")),
        created_at: r.get("created_at"),
        last_ok_at: r.get("last_ok_at"),
        vapid_key: r.get("vapid_key"),
        session_tag: r.get("session_tag"),
        removed: removed_at.is_some(),
        auth_failures: r.get("auth_failures"),
        last_error: r.get("last_error"),
        last_error_at: r.get("last_error_at"),
        removed_reason: r.get("removed_reason"),
        removed_at,
    }
}

/// Active subscriptions (not removed on the desktop or by the Host).
pub async fn list(db: &Db) -> Result<Vec<Subscription>, String> {
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM remote_push_subscriptions WHERE removed_at IS NULL ORDER BY created_at"
    ))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(from_row).collect())
}

pub async fn by_endpoint(db: &Db, endpoint: &str) -> Option<Subscription> {
    sqlx::query(&format!("SELECT {COLUMNS} FROM remote_push_subscriptions WHERE endpoint = ?"))
        .bind(endpoint)
        .fetch_optional(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "by_endpoint", error = %e))
        .ok()
        .flatten()
        .map(|r| from_row(&r))
}

pub async fn by_id(db: &Db, id: &str) -> Option<Subscription> {
    sqlx::query(&format!("SELECT {COLUMNS} FROM remote_push_subscriptions WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "by_id", id = %id, error = %e))
        .ok()
        .flatten()
        .map(|r| from_row(&r))
}

/// Why a subscribe was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum UpsertError {
    TooMany,
    /// An automatic re-subscribe of a device removed on the desktop, or a row deleted
    /// (session end, purge, new Host key) while this subscribe ran: the delete wins and
    /// the phone retries on its next load or tap.
    Removed,
    Db(String),
}

/// A subscribe as the Host stores it.
#[derive(Debug, Clone, Copy)]
pub struct NewRow<'a> {
    pub endpoint: &'a str,
    pub p256dh: &'a str,
    pub auth: &'a str,
    pub label: &'a str,
    pub vapid_key: &'a str,
    pub session_tag: &'a str,
    /// The phone re-subscribed on its own (not the user tapping "turn on"):
    /// a desktop removal stands.
    pub automatic: bool,
}

/// Add a subscription, or refresh a known endpoint (a browser re-subscribing).
/// Returns its id. Reviving a removed row restarts its `created_at`, so the answer
/// to a send begun before the revive matches no row (see [`tombstone`]).
pub async fn upsert(db: &Db, row: NewRow<'_>, now: &str) -> Result<String, UpsertError> {
    if let Some(existing) = by_endpoint(db, row.endpoint).await {
        // Only the user's own removal stands: a device the Host removed on its own
        // (push service said gone / refused) comes back on any re-subscribe, as it did
        // when such rows were deleted.
        // Both that rule and the revive test are in SQL (SET and WHERE see the row
        // before the update), not on `existing`: a Remove or a tombstone may land
        // between the read above and this write.
        let changed = sqlx::query(
            "UPDATE remote_push_subscriptions SET p256dh = ?, auth = ?, label = ?, vapid_key = ?, \
             session_tag = ?, created_at = CASE WHEN removed_at IS NOT NULL THEN ? ELSE created_at END, \
             removed_at = NULL, removed_reason = NULL, auth_failures = 0, \
             last_error = NULL, last_error_at = NULL \
             WHERE id = ? AND NOT (? AND removed_at IS NOT NULL AND removed_reason IS NULL)",
        )
        .bind(row.p256dh)
        .bind(row.auth)
        .bind(row.label)
        .bind(row.vapid_key)
        .bind(row.session_tag)
        .bind(now)
        .bind(&existing.id)
        .bind(row.automatic)
        .execute(db)
        .await
        .map_err(|e| UpsertError::Db(e.to_string()))?;
        if changed.rows_affected() == 0 {
            // See [`UpsertError::Removed`]: falling through to an insert would undo the delete.
            return Err(UpsertError::Removed);
        }
        return Ok(existing.id);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remote_push_subscriptions WHERE removed_at IS NULL")
        .fetch_one(db)
        .await
        .map_err(|e| UpsertError::Db(e.to_string()))?;
    if count >= MAX_SUBSCRIPTIONS {
        return Err(UpsertError::TooMany);
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO remote_push_subscriptions \
         (id, endpoint, p256dh, auth, label, events, vapid_key, session_tag, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(row.endpoint)
    .bind(row.p256dh)
    .bind(row.auth)
    .bind(row.label)
    .bind(PushEvents::default().to_list())
    .bind(row.vapid_key)
    .bind(row.session_tag)
    .bind(now)
    .execute(db)
    .await
    .map_err(|e| UpsertError::Db(e.to_string()))?;
    Ok(id)
}

/// Remove by endpoint; whether a row went.
pub async fn remove_endpoint(db: &Db, endpoint: &str) -> bool {
    sqlx::query("DELETE FROM remote_push_subscriptions WHERE endpoint = ?")
        .bind(endpoint)
        .execute(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "remove_endpoint", error = %e))
        .map(|r| r.rows_affected() > 0)
        .unwrap_or(false)
}

/// Removed on the desktop: stop sending, keep a tombstone (see the migration).
pub async fn mark_removed(db: &Db, id: &str, now: &str) -> bool {
    sqlx::query("UPDATE remote_push_subscriptions SET removed_at = ? WHERE id = ? AND removed_at IS NULL")
        .bind(now)
        .bind(id)
        .execute(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "mark_removed", id = %id, error = %e))
        .map(|r| r.rows_affected() > 0)
        .unwrap_or(false)
}

/// Drop every device a remote session subscribed (it was ended or kicked).
pub async fn remove_session(db: &Db, session_tag: &str) -> u64 {
    if session_tag.is_empty() {
        return 0;
    }
    sqlx::query("DELETE FROM remote_push_subscriptions WHERE session_tag = ?")
        .bind(session_tag)
        .execute(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "remove_session", error = %e))
        .map(|r| r.rows_affected())
        .unwrap_or(0)
}

/// Drop rows subscribed with another Host key: no push to them can verify.
pub async fn remove_other_keys(db: &Db, vapid_key: &str) -> u64 {
    sqlx::query("DELETE FROM remote_push_subscriptions WHERE vapid_key <> ?")
        .bind(vapid_key)
        .execute(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "remove_other_keys", error = %e))
        .map(|r| r.rows_affected())
        .unwrap_or(0)
}

/// Count one more 401/403; true when that makes the subscription gone.
/// `created_at` is the snapshot the send used, as for [`tombstone`].
pub async fn note_auth_failure(db: &Db, id: &str, created_at: &str) -> bool {
    let n: Option<i64> = sqlx::query_scalar(
        "UPDATE remote_push_subscriptions SET auth_failures = auth_failures + 1 WHERE id = ? AND created_at = ? \
         RETURNING auth_failures",
    )
    .bind(id)
    .bind(created_at)
    .fetch_optional(db)
    .await
    .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "note_auth_failure", id = %id, error = %e))
    .ok()
    .flatten();
    n.is_some_and(|n| n >= MAX_AUTH_FAILURES)
}

/// Removed by the Host on its own: stop sending, keep a tombstone with the reason
/// so the desktop can say why the device went (see the migration). Whether a row
/// changed. `created_at` is the snapshot the send used: a revive since then
/// restarted it, so a late answer for the old registration is a no-op.
pub async fn tombstone(db: &Db, id: &str, created_at: &str, reason: &str, now: &str) -> bool {
    sqlx::query(
        "UPDATE remote_push_subscriptions SET removed_at = ?, removed_reason = ? \
         WHERE id = ? AND created_at = ? AND removed_at IS NULL",
    )
    .bind(now)
    .bind(reason)
    .bind(id)
    .bind(created_at)
    .execute(db)
    .await
    .inspect_err(|e| tracing::warn!(event = "remote_push_store_failed", op = "tombstone", id = %id, error = %e))
    .is_ok_and(|r| r.rows_affected() > 0)
}

/// Record a failed send; `error` must already be short and endpoint-free.
/// `created_at` is the snapshot the send used, as for [`tombstone`].
pub async fn note_failure(db: &Db, id: &str, created_at: &str, error: &str, now: &str) {
    let res = sqlx::query(
        "UPDATE remote_push_subscriptions SET last_error = ?, last_error_at = ? WHERE id = ? AND created_at = ?",
    )
    .bind(error)
    .bind(now)
    .bind(id)
    .bind(created_at)
    .execute(db)
    .await;
    if let Err(e) = res {
        tracing::warn!(event = "remote_push_store_failed", op = "note_failure", id = %id, error = %e);
    }
}

pub async fn mark_ok(db: &Db, id: &str, now: &str) {
    let res = sqlx::query(
        "UPDATE remote_push_subscriptions SET last_ok_at = ?, auth_failures = 0, last_error = NULL, \
         last_error_at = NULL WHERE id = ?",
    )
    .bind(now)
    .bind(id)
    .execute(db)
    .await;
    if let Err(e) = res {
        tracing::warn!(event = "remote_push_store_failed", op = "mark_ok", id = %id, error = %e);
    }
}

/// The desktop list: active devices plus those the Host removed on its own in the
/// last [`TOMBSTONE_SHOWN_DAYS`]. Deletes such tombstones older than
/// [`TOMBSTONE_KEPT_DAYS`] first. Desktop removals are neither listed nor deleted:
/// their tombstone is what keeps the phone's automatic re-subscribe out.
pub async fn overview_devices(db: &Db, now: &str) -> Result<Vec<Subscription>, String> {
    // `julianday`, not text order: stored times differ in offset and fraction digits.
    let purge = sqlx::query(
        "DELETE FROM remote_push_subscriptions WHERE removed_reason IS NOT NULL \
         AND julianday(removed_at) < julianday(?, ?)",
    )
    .bind(now)
    .bind(format!("-{TOMBSTONE_KEPT_DAYS} days"))
    .execute(db)
    .await;
    if let Err(e) = purge {
        tracing::warn!(event = "remote_push_store_failed", op = "purge_tombstones", error = %e);
    }
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM remote_push_subscriptions WHERE removed_at IS NULL \
         OR (removed_reason IS NOT NULL AND julianday(removed_at) >= julianday(?, ?)) ORDER BY created_at"
    ))
    .bind(now)
    .bind(format!("-{TOMBSTONE_SHOWN_DAYS} days"))
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(from_row).collect())
}

/// The desktop's per-kind switches (all on until changed).
pub async fn events(db: &Db) -> PushEvents {
    crate::remote::get_setting(db, KEY_PUSH_EVENTS)
        .await
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

pub async fn set_events(db: &Db, events: PushEvents) -> Result<(), String> {
    let json = serde_json::to_string(&events).map_err(|e| e.to_string())?;
    crate::remote::set_setting(db, KEY_PUSH_EVENTS, &json).await
}

/// "Only notify when I'm away" (on until switched off).
pub async fn away_only(db: &Db) -> bool {
    crate::remote::get_setting(db, KEY_PUSH_AWAY_ONLY).await.as_deref() != Some("false")
}

pub async fn set_away_only(db: &Db, on: bool) -> Result<(), String> {
    crate::remote::set_setting(db, KEY_PUSH_AWAY_ONLY, if on { "true" } else { "false" }).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) async fn mem_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    pub(crate) fn row(endpoint: &str) -> NewRow<'_> {
        NewRow {
            endpoint,
            p256dh: "k",
            auth: "a",
            label: "",
            vapid_key: "V1",
            session_tag: "S1",
            automatic: false,
        }
    }

    #[tokio::test]
    async fn resubscribing_refreshes_instead_of_duplicating() {
        let db = mem_db().await;
        let e = "https://fcm.googleapis.com/x";
        let a = upsert(&db, NewRow { p256dh: "k1", label: "Phone", ..row(e) }, "t0").await.unwrap();
        let b = upsert(&db, NewRow { p256dh: "k2", label: "Phone 2", ..row(e) }, "t1").await.unwrap();
        assert_eq!(a, b);
        let all = list(&db).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].p256dh.as_str(), all[0].label.as_str()), ("k2", "Phone 2"));
        assert_eq!(all[0].created_at, "t0");
        assert_eq!(all[0].events, PushEvents::default());
    }

    #[tokio::test]
    async fn the_device_count_is_capped() {
        let db = mem_db().await;
        for i in 0..MAX_SUBSCRIPTIONS {
            upsert(&db, row(&format!("https://fcm.googleapis.com/{i}")), "t").await.unwrap();
        }
        assert_eq!(upsert(&db, row("https://fcm.googleapis.com/new"), "t").await, Err(UpsertError::TooMany));
        // A known endpoint can still refresh.
        assert!(upsert(&db, row("https://fcm.googleapis.com/0"), "t").await.is_ok());
    }

    #[tokio::test]
    async fn a_desktop_removal_survives_automatic_resubscribes_only() {
        let db = mem_db().await;
        let e = "https://fcm.googleapis.com/x";
        let id = upsert(&db, row(e), "t").await.unwrap();
        assert!(mark_removed(&db, &id, "t1").await);
        assert!(list(&db).await.unwrap().is_empty(), "no longer sent to");
        // The refusal is in the UPDATE itself, so a Remove landing between upsert's read
        // and its write also stands; that gap cannot be forced in a single-threaded test.
        let again = NewRow { p256dh: "k2", automatic: true, ..row(e) };
        assert_eq!(upsert(&db, again, "t2").await, Err(UpsertError::Removed));
        let s = by_id(&db, &id).await.unwrap();
        assert_eq!((s.p256dh.as_str(), s.created_at.as_str(), s.removed_at.as_deref()), ("k", "t", Some("t1")), "unchanged");
        // The user turning it on again on the phone wins.
        assert_eq!(upsert(&db, row(e), "t3").await.unwrap(), id);
        assert_eq!(list(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_migration_keeps_old_rows_and_their_meaning() {
        let db = crate::db::test_support::db_before("0088").await;
        sqlx::query(
            "INSERT INTO remote_push_subscriptions (id, endpoint, p256dh, auth, created_at, removed_at) VALUES \
             ('live', 'https://fcm.googleapis.com/live', 'k', 'a', 't0', NULL), \
             ('cut', 'https://fcm.googleapis.com/cut', 'k', 'a', 't0', '2026-01-01T00:00:00Z')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();

        let live = by_id(&db, "live").await.unwrap();
        assert_eq!((live.last_error, live.last_error_at, live.removed_reason), (None, None, None));
        assert_eq!(list(&db).await.unwrap().len(), 1);
        // A device removed on the desktop before stays removed against automatic re-subscribes.
        let cut = by_id(&db, "cut").await.unwrap();
        assert!(cut.removed && cut.removed_reason.is_none());
        let again = NewRow { automatic: true, ..row("https://fcm.googleapis.com/cut") };
        assert_eq!(upsert(&db, again, "t1").await, Err(UpsertError::Removed));
        // Only the two known reasons are stored.
        let bad = sqlx::query("UPDATE remote_push_subscriptions SET removed_reason = 'other' WHERE id = 'live'")
            .execute(&db)
            .await;
        assert!(bad.is_err(), "the CHECK refuses an unknown reason");
    }

    #[tokio::test]
    async fn a_host_removal_revives_on_any_resubscribe_and_starts_clean() {
        let db = mem_db().await;
        for (i, (reason, automatic)) in
            [(REMOVED_GONE, true), (REMOVED_UNAUTHORIZED, true), (REMOVED_GONE, false)].into_iter().enumerate()
        {
            let e = format!("https://fcm.googleapis.com/{i}");
            let id = upsert(&db, row(&e), "t").await.unwrap();
            note_failure(&db, &id, "t", "http 500", "t1").await;
            note_auth_failure(&db, &id, "t").await;
            assert!(tombstone(&db, &id, "t", reason, "t2").await);
            assert!(list(&db).await.unwrap().iter().all(|s| s.id != id));
            assert_eq!(upsert(&db, NewRow { automatic, ..row(&e) }, "t3").await.unwrap(), id);
            let back = by_id(&db, &id).await.unwrap();
            assert!(!back.removed && back.auth_failures == 0, "{reason} automatic={automatic}");
            assert_eq!(
                (back.removed_at, back.removed_reason, back.last_error, back.last_error_at),
                (None, None, None, None)
            );
            assert_eq!(back.created_at, "t3", "a revive restarts the registration");
        }
        assert_eq!(list(&db).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_tombstone_keeps_its_first_reason_and_time() {
        let db = mem_db().await;
        let id = upsert(&db, row("https://fcm.googleapis.com/x"), "t").await.unwrap();
        assert!(tombstone(&db, &id, "t", REMOVED_UNAUTHORIZED, "t1").await);
        assert!(!tombstone(&db, &id, "t", REMOVED_GONE, "t2").await, "already removed");
        // A desktop remove on it changes nothing (it would restart the 7 days).
        assert!(!mark_removed(&db, &id, "t3").await);
        let s = by_id(&db, &id).await.unwrap();
        assert_eq!((s.removed_reason.as_deref(), s.removed_at.as_deref()), (Some(REMOVED_UNAUTHORIZED), Some("t1")));
        // An unknown id is a no-op, not an error.
        assert!(!tombstone(&db, "nope", "t", REMOVED_GONE, "t4").await);
        note_failure(&db, "nope", "t", "network", "t4").await;
    }

    #[tokio::test]
    async fn the_overview_shows_host_removals_for_a_week_and_purges_after_thirty_days() {
        let db = mem_db().await;
        let now = "2026-12-31T12:00:00+00:00";
        let names = ["live", "d2", "d7", "d7s", "d10", "d30", "d30s", "desk"];
        let mut ids = Vec::new();
        for (i, name) in names.iter().enumerate() {
            ids.push(upsert(&db, row(&format!("https://fcm.googleapis.com/{name}")), &format!("t{i}")).await.unwrap());
        }
        // Mixed offsets and fraction digits, as stored times come; "s" = one second past the cut.
        tombstone(&db, &ids[1], "t1", REMOVED_GONE, "2026-12-29T12:00:00Z").await;
        tombstone(&db, &ids[2], "t2", REMOVED_UNAUTHORIZED, "2026-12-24T19:00:00+07:00").await;
        tombstone(&db, &ids[3], "t3", REMOVED_GONE, "2026-12-24T11:59:59Z").await;
        tombstone(&db, &ids[4], "t4", REMOVED_GONE, "2026-12-21T12:00:00.123456789+00:00").await;
        tombstone(&db, &ids[5], "t5", REMOVED_GONE, "2026-12-01T12:00:00Z").await;
        tombstone(&db, &ids[6], "t6", REMOVED_GONE, "2026-12-01T11:59:59Z").await;
        assert!(mark_removed(&db, &ids[7], "2025-11-21T12:00:00Z").await);

        let shown = overview_devices(&db, now).await.unwrap();
        let shown_ids: Vec<&str> = shown.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(shown_ids, [ids[0].as_str(), ids[1].as_str(), ids[2].as_str()], "active, 2 days, exactly 7 days");
        assert_eq!(shown[2].removed_reason.as_deref(), Some(REMOVED_UNAUTHORIZED));
        for kept in [3, 4, 5] {
            assert!(by_id(&db, &ids[kept]).await.is_some(), "{}: hidden after 7 days, kept until 30", names[kept]);
        }
        assert!(by_id(&db, &ids[6]).await.is_none(), "deleted after 30 days");
        // A desktop removal is never listed and never purged: it keeps the phone's
        // automatic re-subscribe out.
        assert!(by_id(&db, &ids[7]).await.is_some_and(|s| s.removed && s.removed_reason.is_none()));
        let again = NewRow { automatic: true, ..row("https://fcm.googleapis.com/desk") };
        assert_eq!(upsert(&db, again, "t9").await, Err(UpsertError::Removed));
        // Only active devices are sent to.
        assert_eq!(list(&db).await.unwrap().len(), 1);
    }

    /// The desktop list never carries the endpoint or keys, and the new fields are
    /// `null` (not missing) on a device with nothing to report.
    #[tokio::test]
    async fn device_info_has_the_status_fields_and_no_secrets() {
        let db = mem_db().await;
        upsert(&db, row("https://fcm.googleapis.com/x"), "t").await.unwrap();
        let s = &overview_devices(&db, "2026-12-31T12:00:00Z").await.unwrap()[0];
        let json = serde_json::to_value(DeviceInfo::from(s)).unwrap();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["created_at", "id", "label", "last_error", "last_error_at", "last_ok_at", "removed_at", "removed_reason"]
        );
        for k in ["last_error", "last_error_at", "removed_at", "removed_reason"] {
            assert!(json[k].is_null(), "{k}");
        }
    }

    #[tokio::test]
    async fn tombstones_do_not_count_toward_the_cap() {
        let db = mem_db().await;
        for i in 0..MAX_SUBSCRIPTIONS {
            upsert(&db, row(&format!("https://fcm.googleapis.com/{i}")), "t").await.unwrap();
        }
        let first = by_endpoint(&db, "https://fcm.googleapis.com/0").await.unwrap();
        tombstone(&db, &first.id, &first.created_at, REMOVED_GONE, "t1").await;
        assert!(upsert(&db, row("https://fcm.googleapis.com/new"), "t").await.is_ok());
    }

    #[tokio::test]
    async fn ending_a_session_drops_its_devices() {
        let db = mem_db().await;
        upsert(&db, row("https://fcm.googleapis.com/a"), "t").await.unwrap();
        upsert(&db, NewRow { session_tag: "S2", ..row("https://fcm.googleapis.com/b") }, "t").await.unwrap();
        assert_eq!(remove_session(&db, "S1").await, 1);
        assert_eq!(remove_session(&db, "").await, 0, "an empty tag never matches");
        let left = list(&db).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].session_tag, "S2");
    }

    #[tokio::test]
    async fn rows_for_another_host_key_are_dropped() {
        let db = mem_db().await;
        upsert(&db, row("https://fcm.googleapis.com/a"), "t").await.unwrap();
        upsert(&db, NewRow { vapid_key: "OLD", ..row("https://fcm.googleapis.com/b") }, "t").await.unwrap();
        assert_eq!(remove_other_keys(&db, "V1").await, 1);
        assert_eq!(list(&db).await.unwrap()[0].vapid_key, "V1");
    }

    #[tokio::test]
    async fn event_switches_default_on_and_persist() {
        let db = mem_db().await;
        assert_eq!(events(&db).await, PushEvents::default());
        let off = PushEvents { pending: true, done: false, failed: true, stuck: false };
        set_events(&db, off).await.unwrap();
        assert_eq!(events(&db).await, off);
    }

    /// Switches saved before `stuck` existed must not read as "all on": that
    /// would turn back on what the user switched off.
    #[tokio::test]
    async fn switches_saved_before_stuck_keep_what_was_off() {
        let db = mem_db().await;
        crate::remote::set_setting(&db, KEY_PUSH_EVENTS, r#"{"pending":false,"done":true,"failed":false}"#)
            .await
            .unwrap();
        assert_eq!(events(&db).await, PushEvents { pending: false, done: true, failed: false, stuck: true });
    }

    #[tokio::test]
    async fn a_new_device_gets_stuck() {
        let db = mem_db().await;
        upsert(&db, row("https://fcm.googleapis.com/x"), "t").await.unwrap();
        assert!(list(&db).await.unwrap()[0].events.stuck);
    }

    #[tokio::test]
    async fn away_only_defaults_on_and_persists() {
        let db = mem_db().await;
        assert!(away_only(&db).await, "no row");
        set_away_only(&db, false).await.unwrap();
        assert!(!away_only(&db).await);
        set_away_only(&db, true).await.unwrap();
        assert!(away_only(&db).await);
        // Machine-local: never carried by a settings backup.
        assert!(!crate::commands::settings::is_portable_setting(KEY_PUSH_AWAY_ONLY));
    }
}
