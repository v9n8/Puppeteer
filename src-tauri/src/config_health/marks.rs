//! The seen / dismissed issue ids: plain `settings` rows holding a JSON string
//! array each, plus the one-time seed flag `config_health_seen_seeded`.
//! Machine-local: none of the three keys is in `PORTABLE_SETTING_KEYS`, so a
//! backup leaves them out. Callers hold `SCAN_LOCK` around every write.

use std::collections::BTreeSet;

use super::{HealthIssue, Severity, DISMISSED_KEY, SEEDED_KEY, SEEN_KEY};
use crate::db::Db;

/// `config_health_mark_seen` takes at most this many ids per call…
const MAX_IDS: usize = 500;
/// …each at most this long (ids are a check name and one or two UUIDs).
const MAX_ID_LEN: usize = 300;

pub(super) struct Marks {
    pub seen: BTreeSet<String>,
    pub dismissed: BTreeSet<String>,
}

/// An unreadable value reads as empty: at worst an issue shows as new again.
async fn load(db: &Db, key: &str) -> BTreeSet<String> {
    let raw = match sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
    {
        Ok(raw) => raw,
        Err(error) => {
            tracing::warn!(event = "config_health_marks_unreadable", key, %error);
            return BTreeSet::new();
        }
    };
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return BTreeSet::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).map(BTreeSet::from_iter).unwrap_or_else(|error| {
        tracing::warn!(event = "config_health_marks_unreadable", key, %error);
        BTreeSet::new()
    })
}

async fn save(db: &Db, key: &str, ids: &BTreeSet<String>) -> Result<(), String> {
    let value = serde_json::to_string(ids).map_err(|e| e.to_string())?;
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Both lists, keeping only ids this scan still reports. Ids of a check that
/// failed this time are kept too: its issues are unknown, not gone.
pub(super) async fn prune(db: &Db, present: &BTreeSet<String>, failed: &[&str]) -> Marks {
    let keep = |id: &String| present.contains(id) || failed.iter().any(|check| id.starts_with(&format!("{check}:")));
    let mut out = Vec::with_capacity(2);
    for key in [SEEN_KEY, DISMISSED_KEY] {
        let mut ids = load(db, key).await;
        let before = ids.len();
        ids.retain(|id| keep(id));
        if ids.len() != before {
            if let Err(error) = save(db, key, &ids).await {
                tracing::warn!(event = "config_health_marks_save_failed", key, %error);
            }
        }
        out.push(ids);
    }
    let dismissed = out.pop().unwrap_or_default();
    let seen = out.pop().unwrap_or_default();
    Marks { seen, dismissed }
}

pub(super) async fn add(db: &Db, key: &str, ids: &[String]) -> Result<(), String> {
    let mut all = load(db, key).await;
    let before = all.len();
    all.extend(ids.iter().cloned());
    if all.len() == before {
        return Ok(());
    }
    save(db, key, &all).await
}

/// First scan without [`SEEDED_KEY`]: the warn / info issues already reported
/// join `seen`, so only errors pop up. `seen` gains them in memory even when the
/// save fails; the flag is written only after `seen` is saved, otherwise the
/// next scan tries again.
pub(super) async fn seed(db: &Db, seen: &mut BTreeSet<String>, issues: &[HealthIssue]) {
    // Any stored value counts: re-seeding on every scan would hide every new warn.
    match sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SEEDED_KEY)
        .fetch_optional(db)
        .await
    {
        Ok(Some(_)) => return,
        Ok(None) => {}
        Err(error) => {
            // Seeding blind could hide a warn that is really new; skipping at worst shows old ones once.
            tracing::warn!(event = "config_health_seed_unreadable", key = SEEDED_KEY, %error);
            return;
        }
    }
    let before = seen.len();
    seen.extend(issues.iter().filter(|i| i.severity != Severity::Error).map(|i| i.id.clone()));
    if seen.len() != before {
        if let Err(error) = save(db, SEEN_KEY, seen).await {
            tracing::warn!(event = "config_health_seed_failed", key = SEEN_KEY, %error);
            return;
        }
    }
    if let Err(error) = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, '1')")
        .bind(SEEDED_KEY)
        .execute(db)
        .await
    {
        tracing::warn!(event = "config_health_seed_failed", key = SEEDED_KEY, %error);
    }
}

/// The UI sends these ids; the backend bounds what it stores.
pub(super) fn validate_ids(ids: &[String]) -> Result<(), String> {
    if ids.len() > MAX_IDS {
        return Err(format!("health_ids_invalid: at most {MAX_IDS} ids per call"));
    }
    if ids.iter().any(|id| id.trim().is_empty() || id.len() > MAX_ID_LEN) {
        return Err(format!("health_ids_invalid: each id must be 1-{MAX_ID_LEN} characters"));
    }
    Ok(())
}
