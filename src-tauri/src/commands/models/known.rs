//! The ids of each managed account's last completed scan, kept apart from the catalog: a
//! sign-out or reconcile drops the account's entry (`invalidate`, `reserve`), and a model list
//! saved meanwhile from another account's view must still keep these models as saved.
//! Only `get_model_caches` returns them; nothing offers or selects them.

use super::catalog::{write_map, LOCK};
use super::*;

/// Account id → the ids of its last completed scan.
type Known = HashMap<String, Vec<String>>;

fn key(engine: &str) -> String {
    format!("{engine}_models_known_by_account")
}

/// Read from the settings store on every call (no in-memory copy), so a restart reads the
/// same record. Malformed or missing decodes to empty, like `parse_cache_map`.
async fn read(db: &Db, engine: &str) -> Result<Known, String> {
    Ok(read_setting(db, &key(engine))
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Replace the account's record with a completed scan's ids. Caller holds `LOCK` (`complete`).
pub(super) async fn record(db: &Db, engine: &str, id: &str, ids: Vec<String>) -> Result<(), String> {
    let mut known = read(db, engine).await?;
    if known.get(id) == Some(&ids) {
        return Ok(());
    }
    known.insert(id.to_owned(), ids);
    write_map(db, &key(engine), &known).await
}

/// Record the verified scans that have no record yet: a scan saved before the record existed
/// is not redone on its own, and its account may sign out before any new scan. Never
/// overwrites a record. Caller holds `LOCK` (`pass`, through `backfill_known`).
pub(super) async fn backfill(db: &Db, engine: &str, scanned: Vec<(String, Vec<String>)>) -> Result<(), String> {
    if scanned.is_empty() {
        return Ok(());
    }
    let mut known = read(db, engine).await?;
    let before = known.len();
    for (id, ids) in scanned {
        known.entry(id).or_insert(ids);
    }
    if known.len() == before {
        return Ok(());
    }
    write_map(db, &key(engine), &known).await
}

/// Drop a deleted account's record.
pub(crate) async fn forget(db: &Db, engine: &str, id: &str) -> Result<(), String> {
    let _guard = LOCK.lock().await;
    let mut known = read(db, engine).await?;
    if known.remove(id).is_some() {
        write_map(db, &key(engine), &known).await?;
    }
    Ok(())
}

/// The records of existing managed accounts without a completed scan in `current`. The row
/// check also hides a deleted account whose record could not be dropped.
async fn exposed(db: &Db, engine: &str, current: &HashMap<String, ModelCacheEntry>) -> Result<Known, String> {
    let sql = if engine == "codex" { "SELECT id FROM codex_accounts" } else { "SELECT id FROM claude_accounts" };
    let rows: Vec<String> = sqlx::query_scalar(sql).fetch_all(db).await.map_err(|e| e.to_string())?;
    let mut known = read(db, engine).await?;
    known.retain(|id, ids| {
        !ids.is_empty() && rows.contains(id) && current.get(id).is_none_or(|e| e.refreshed_at.is_none())
    });
    Ok(known)
}

/// `snapshot` plus the known ids, for the UI's keep-on-save (`get_model_caches`).
pub(super) async fn for_ui(db: &Db) -> Result<ModelCaches, String> {
    let mut caches = snapshot(db).await?;
    caches.claude_known = exposed(db, "claude", &caches.claude).await?;
    caches.codex_known = exposed(db, "codex", &caches.codex).await?;
    Ok(caches)
}
