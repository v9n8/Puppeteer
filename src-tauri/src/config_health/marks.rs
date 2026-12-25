//! The seen / dismissed issue ids: plain `settings` rows holding a JSON string
//! array each. Machine-local: neither key is in `PORTABLE_SETTING_KEYS`, so a
//! backup leaves them out. Callers hold `SCAN_LOCK` around every write.

use std::collections::BTreeSet;

use super::{DISMISSED_KEY, SEEN_KEY};
use crate::db::Db;

/// `config_health_mark_seen` takes at most this many ids per call…
const MAX_IDS: usize = 500;
/// …each at most this long (ids are a check name and one or two UUIDs).
const MAX_ID_LEN: usize = 300;

pub(super) struct Marks {
    pub seen: BTreeSet<String>,
    pub dismissed: BTreeSet<String>,
}

/// An unreadable value reads as empty: at worst an error shows as new again.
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
