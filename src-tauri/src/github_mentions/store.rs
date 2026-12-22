//! Mentions state kept in settings rows (no migration): the muted list
//! (portable, travels in a backup), the run linked to each row and the mention
//! each row last opened (machine-local). Every list is capped by count and by
//! 64 KB of JSON, oldest dropped first; an unreadable value reads as empty.

use super::logic::is_muted;
use super::types::{MentionRow, MuteEntry};
use crate::db::Db;
use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// Muted threads and repos (`Vec<MuteEntry>`), oldest first.
pub const MUTED_KEY: &str = "github_mentions.muted";
/// `[[hash of the row key, run id], …]`, oldest first.
pub const RUNS_KEY: &str = "github_mentions.runs";
/// `[[hash of the row key, marker of the opened mention], …]`, oldest first.
pub const OPENED_KEY: &str = "github_mentions.opened";

const MAX_MUTED: usize = 500;
const MAX_RUNS: usize = 500;
const MAX_OPENED: usize = 1000;
pub(super) const MAX_BYTES: usize = 64 * 1024;

/// (hash of a row key, value), oldest first.
type Links = Vec<(String, String)>;

/// Held around every load → save: two commands (two quick "Open on GitHub", a
/// link and a prune) would otherwise both read the old list and one write
/// would be lost.
static WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Bumped by every save, so a round can tell a write landed while it decorated.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(super) fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// FNV-1a 64 of a row key, in hex: keeps the link lists small whatever the key length.
fn hash(row_key: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in row_key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

async fn load<T: DeserializeOwned>(db: &Db, key: &str) -> Vec<T> {
    let raw: Option<String> = match sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
    {
        Ok(raw) => raw,
        Err(error) => {
            tracing::warn!(event = "github_mentions_store_read_failed", key, %error);
            return Vec::new();
        }
    };
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else { return Vec::new() };
    serde_json::from_str(&raw).unwrap_or_else(|error| {
        tracing::warn!(event = "github_mentions_store_unreadable", key, %error);
        Vec::new()
    })
}

/// `list` cut to `max` entries and [`MAX_BYTES`] of JSON, oldest dropped, with its JSON.
pub(super) fn capped<T: Serialize>(mut list: Vec<T>, max: usize) -> (Vec<T>, String) {
    if list.len() > max {
        list.drain(..list.len() - max);
    }
    loop {
        let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string());
        if json.len() <= MAX_BYTES || list.is_empty() {
            return (list, json);
        }
        list.remove(0);
    }
}

async fn save<T: Serialize>(db: &Db, key: &str, list: Vec<T>, max: usize) -> Result<(), String> {
    let (_, json) = capped(list, max);
    crate::commands::settings::set_setting(db, key, &json).await?;
    GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

pub(super) async fn muted(db: &Db) -> Vec<MuteEntry> {
    load(db, MUTED_KEY).await
}

/// Add (or refresh) a mute; the newest is kept last.
pub(super) async fn mute(db: &Db, entry: MuteEntry) -> Result<(), String> {
    let _writing = WRITES.lock().await;
    let mut list = muted(db).await;
    list.retain(|m| !m.key.eq_ignore_ascii_case(&entry.key));
    list.push(entry);
    save(db, MUTED_KEY, list, MAX_MUTED).await
}

pub(super) async fn unmute(db: &Db, key: &str) -> Result<(), String> {
    let _writing = WRITES.lock().await;
    let mut list = muted(db).await;
    list.retain(|m| !m.key.eq_ignore_ascii_case(key));
    save(db, MUTED_KEY, list, MAX_MUTED).await
}

async fn put_link(db: &Db, key: &str, max: usize, row_key: &str, value: &str) -> Result<(), String> {
    let id = hash(row_key);
    let _writing = WRITES.lock().await;
    let mut links: Links = load(db, key).await;
    links.retain(|(h, _)| *h != id);
    links.push((id, value.to_string()));
    save(db, key, links, max).await
}

/// The row's current mention (its `marker`) was opened.
pub(super) async fn mark_opened(db: &Db, row_key: &str, marker: &str) -> Result<(), String> {
    put_link(db, OPENED_KEY, MAX_OPENED, row_key, marker).await
}

pub(super) async fn link_run(db: &Db, row_key: &str, run_id: &str) -> Result<(), String> {
    put_link(db, RUNS_KEY, MAX_RUNS, row_key, run_id).await
}

/// `(id, project_id)` of the live runs among `ids` (not deleted, not in the Trash).
async fn live_runs(db: &Db, ids: &[&str]) -> Result<HashMap<String, String>, String> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let sql = format!(
        "SELECT id, project_id FROM runs WHERE deleted_at IS NULL AND id IN ({})",
        vec!["?"; ids.len()].join(", ")
    );
    let mut query = sqlx::query_as::<_, (String, String)>(&sql);
    for id in ids {
        query = query.bind(*id);
    }
    Ok(query.fetch_all(db).await.map_err(|e| e.to_string())?.into_iter().collect())
}

/// Set `muted`, `opened`, `run_id` and `run_project_id` of every row from the
/// stored lists; a link to a run that is gone is dropped. Returns the muted list.
pub(super) async fn decorate(db: &Db, rows: &mut [MentionRow]) -> Result<Vec<MuteEntry>, String> {
    let muted = muted(db).await;
    let opened: HashMap<String, String> = load::<(String, String)>(db, OPENED_KEY).await.into_iter().collect();
    let links: Links = load(db, RUNS_KEY).await;
    let by_hash: HashMap<&str, &str> = links.iter().map(|(h, r)| (h.as_str(), r.as_str())).collect();
    let row_hashes: Vec<String> = rows.iter().map(|r| hash(&r.key)).collect();
    let linked: Vec<&str> = row_hashes.iter().filter_map(|h| by_hash.get(h.as_str()).copied()).collect();
    let live = live_runs(db, &linked).await?;
    let mut dangling = Vec::new();
    for (row, id) in rows.iter_mut().zip(&row_hashes) {
        row.muted = is_muted(row, &muted);
        row.opened = opened.get(id).is_some_and(|m| *m == row.marker);
        row.run_id = None;
        row.run_project_id = None;
        let Some(run) = by_hash.get(id.as_str()) else { continue };
        match live.get(*run) {
            Some(project) => {
                row.run_id = Some(run.to_string());
                row.run_project_id = Some(project.clone());
            }
            None => dangling.push((id.clone(), run.to_string())),
        }
    }
    if !dangling.is_empty() {
        // Read again under the lock: a link made since the read above stays.
        let _writing = WRITES.lock().await;
        let mut kept: Links = load(db, RUNS_KEY).await;
        kept.retain(|link| !dangling.contains(link));
        save(db, RUNS_KEY, kept, MAX_RUNS).await?;
    }
    Ok(muted)
}

#[cfg(test)]
#[path = "store_tests.rs"]
pub(crate) mod tests;
