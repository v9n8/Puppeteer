//! The routing table as the user sees and edits it (Settings › Routing): read
//! it with the choices that are on now, save an edited one, or go back to the
//! app's own. The backend is the last gate: a table is checked here whatever
//! the UI already allowed.
//!
//! A saved table is a `manual` version and turns automatic updates off, like
//! "Go back to this version": the next recompute must not undo the user's
//! edit. Going back to the app's table is a `reset` version (when it differs)
//! and turns them on again.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::Serialize;

use super::{Change, AUTO_SETTING, PROPOSAL_SETTING};
use crate::conductor::defaults::TASK_KINDS;
use crate::db::Db;
use crate::runs::routing::active::{self, ActiveModels};
use crate::runs::routing::app_version::{app_floor, FLOOR_KINDS};
use crate::runs::routing::codex_ladder::{self, Rung};
use crate::runs::routing::policy::{self, CodexTier, KindRule};
use crate::runs::routing::tier::{Effort, Model, Tier};

/// The choices an edit may pick now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableOptions {
    /// Claude families on, ladder order.
    pub claude: Vec<Model>,
    pub claude_efforts: Vec<Effort>,
    /// Codex slugs on, live-list order, each with the efforts it takes.
    pub codex: Vec<Rung>,
}

/// The current version's table, and what the UI needs to edit it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoutingTable {
    pub version: i64,
    pub source: String,
    pub created_at: String,
    /// Stored row order.
    pub table: Vec<KindRule>,
    pub auto_update: bool,
    pub options: TableOptions,
    /// The app's floor per kind, as the app means it (even with Opus off), so
    /// the UI can warn about a tier below it; not a rule the save enforces.
    pub app_floor: BTreeMap<String, Tier>,
    /// The app's Codex floor among the slugs on, for the same warning (each
    /// row's own Codex floor is in `table`).
    pub codex_floor: Option<CodexTier>,
    /// The newest version the app made (`default` / `app` / `auto`): what a reset starts from.
    pub base: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Saved {
    /// The new version, or the current one when nothing changed.
    pub version: i64,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reset {
    pub version: i64,
    pub created: bool,
    /// What moved the app's table off models that are off now.
    pub adjusted: Vec<Change>,
}

pub async fn get(db: &Db) -> Result<RoutingTable, String> {
    get_with(db, &ActiveModels::load(db).await).await
}

async fn get_with(db: &Db, active: &ActiveModels) -> Result<RoutingTable, String> {
    policy::ensure_seeded(db).await?;
    let (version, source, created_at, json): (i64, String, String, String) =
        sqlx::query_as("SELECT version, source, created_at, table_json FROM routing_policies ORDER BY version DESC LIMIT 1")
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(RoutingTable {
        version,
        source,
        created_at,
        table: super::parse_table(&json)?,
        auto_update: super::setting(db, AUTO_SETTING).await.as_deref().map(str::trim) != Some("false"),
        options: TableOptions { claude: active.claude.clone(), claude_efforts: Effort::ALL.to_vec(), codex: active.codex.clone() },
        app_floor: FLOOR_KINDS.iter().map(|kind| (kind.to_string(), app_floor())).collect(),
        codex_floor: codex_ladder::floor(&active.codex).map(|(model, effort)| CodexTier { model: Some(model), effort }),
        base: newest_app_made(db).await?.map(|(version, _)| version),
    })
}

/// The newest version the app made itself (`default`, `app`, `auto`) and its table JSON.
async fn newest_app_made(db: &Db) -> Result<Option<(i64, String)>, String> {
    sqlx::query_as(
        "SELECT version, table_json FROM routing_policies WHERE source IN ('default', 'app', 'auto') \
         ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())
}

/// Save the user's table (`table` as the UI sent it, checked here).
pub async fn save(db: &Db, table: serde_json::Value) -> Result<Saved, String> {
    let submitted = parse_submitted(table)?;
    let _one_at_a_time = super::LOCK.lock().await;
    // Read under the lock: a model list save that takes it too cannot turn a
    // model off between this check and the write.
    save_locked(db, submitted, &ActiveModels::load(db).await).await
}

fn parse_submitted(table: serde_json::Value) -> Result<Vec<KindRule>, String> {
    serde_json::from_value(table).map_err(|e| format!("routing_table_invalid: The table is not a list of task kind rows: {e}"))
}

/// The caller holds [`super::LOCK`].
async fn save_locked(db: &Db, submitted: Vec<KindRule>, active: &ActiveModels) -> Result<Saved, String> {
    let (version, current) = super::current_table(db).await?;
    let table = validate(submitted, &current, active)?;
    if table == current {
        return Ok(Saved { version, created: false });
    }
    let created = super::create_version(db, "manual", &table, &super::diff(&current, &table)).await?;
    super::set(db, AUTO_SETTING, "false").await?;
    super::unset(db, PROPOSAL_SETTING).await?;
    Ok(Saved { version: created, created: true })
}

/// Go back to the newest table the app made, moved off the models that are off.
pub async fn reset(db: &Db) -> Result<Reset, String> {
    let _one_at_a_time = super::LOCK.lock().await;
    // Under the lock, as for a save.
    reset_locked(db, &ActiveModels::load(db).await).await
}

/// The caller holds [`super::LOCK`].
async fn reset_locked(db: &Db, active: &ActiveModels) -> Result<Reset, String> {
    let (version, current) = super::current_table(db).await?;
    let (_, json) = newest_app_made(db)
        .await?
        .ok_or_else(|| "routing_base_missing: There is no table made by the app to go back to.".to_string())?;
    let (table, adjusted) = active::reconcile(&super::parse_table(&json)?, active);
    let (version, created) = if table == current {
        (version, false)
    } else {
        (super::create_version(db, "reset", &table, &super::diff(&current, &table)).await?, true)
    };
    // Back to the app's table is back to its updates too, even when the table already was its own.
    super::set(db, AUTO_SETTING, "true").await?;
    super::unset(db, PROPOSAL_SETTING).await?;
    Ok(Reset { version, created, adjusted })
}

/// The checks a saved table must pass, first failure wins, as
/// `"<code>:<kind>: <English>"` (the UI translates by the code). Returns the
/// rows in the current table's order (kinds it lacks last, in [`TASK_KINDS`]
/// order): the order is not an edit, and the policy text lists rows in it.
/// Below the app floor or the app's Codex floor is allowed (the UI warns), and
/// a Codex tier on any kind; below the row's own Codex floor is not.
pub fn validate(mut submitted: Vec<KindRule>, current: &[KindRule], active: &ActiveModels) -> Result<Vec<KindRule>, String> {
    for (i, rule) in submitted.iter().enumerate() {
        let k = &rule.kind;
        if !TASK_KINDS.contains(&k.as_str()) {
            return Err(format!("routing_kind_unknown:{k}: Task kind {k} is not one routing knows."));
        }
        if submitted[..i].iter().any(|r| r.kind == *k) {
            return Err(format!("routing_kind_duplicate:{k}: Task kind {k} has more than one row."));
        }
    }
    if let Some(k) = TASK_KINDS.iter().find(|k| !submitted.iter().any(|r| r.kind == **k)) {
        return Err(format!("routing_kind_missing:{k}: Task kind {k} has no row."));
    }
    // The UI sends a row back whole, so a cleared Codex cell may leave its
    // floor behind: the floor goes with the cell. So does the floor of an
    // effort-only cell (no slug to hold one on), and a floor naming no slug.
    let names_a_model = |t: &Option<CodexTier>| t.as_ref().is_some_and(|t| t.model.is_some());
    for rule in submitted.iter_mut().filter(|r| !names_a_model(&r.codex) || !names_a_model(&r.codex_floor)) {
        rule.codex_floor = None;
    }
    for rule in &submitted {
        check_row(rule, current, active)?;
    }
    let position = |kind: &str| {
        let in_current = current.iter().position(|r| r.kind == kind);
        in_current.unwrap_or_else(|| current.len() + TASK_KINDS.iter().position(|k| *k == kind).unwrap_or(0))
    };
    let mut rows = submitted;
    rows.sort_by_key(|r| position(&r.kind));
    Ok(rows)
}

/// One row: its Claude families on, its tier at or above its floor, its Codex
/// cell and Codex floor on, the cell at or above the floor.
fn check_row(rule: &KindRule, current: &[KindRule], active: &ActiveModels) -> Result<(), String> {
    let k = &rule.kind;
    if rule.tier.into_iter().chain(rule.floor).any(|t| !active.tier_on(t)) {
        return Err(format!("routing_model_off:{k}: The {k} row uses a Claude model that is turned off in Settings › Model."));
    }
    if let (Some(tier), Some(floor)) = (rule.tier, rule.floor) {
        if !super::at_or_above(tier, Some(floor)) {
            return Err(format!("routing_below_floor:{k}: The {k} row's tier {tier} is below its floor {floor}."));
        }
    }
    let Some(cell) = &rule.codex else { return Ok(()) };
    // Effort only names no model, so nothing can be off: only the level is checked.
    if cell.model.is_none() {
        let e = &cell.effort;
        if codex_ladder::LEVELS.contains(&e.as_str()) {
            return Ok(());
        }
        return Err(format!("routing_codex_effort:{k}: The {k} row's Codex effort {e} is not one a Codex run takes."));
    }
    let stored = current.iter().find(|r| r.kind == *k);
    if !codex_slug_ok(cell, stored.and_then(|r| r.codex.as_ref()), active) {
        let m = cell.model.as_deref().unwrap_or_default();
        return Err(format!("routing_codex_off:{k}: The {k} row's Codex model {m} is turned off in Settings › Model or not listed."));
    }
    if active.codex_known() && !active.codex_on(cell) {
        let (m, e) = (cell.model.as_deref().unwrap_or_default(), &cell.effort);
        return Err(format!("routing_codex_effort:{k}: The {k} row's Codex model {m} does not take effort {e}."));
    }
    let Some(floor) = &rule.codex_floor else { return Ok(()) };
    if !codex_slug_ok(floor, stored.and_then(|r| r.codex_floor.as_ref()), active) {
        let m = floor.model.as_deref().unwrap_or_default();
        return Err(format!("routing_codex_off:{k}: The {k} row's Codex floor model {m} is turned off in Settings › Model or not listed."));
    }
    if active.codex_known() && !active.codex_on(floor) {
        let (m, e) = (floor.model.as_deref().unwrap_or_default(), &floor.effort);
        return Err(format!("routing_codex_effort:{k}: The {k} row's Codex floor model {m} does not take effort {e}."));
    }
    // Not comparable (a slug off the list, or never listed) is accepted: no refusal on a guess.
    if codex_ladder::compare_tiers(cell, floor, &active.codex) == Some(Ordering::Less) {
        return Err(format!("routing_codex_below_floor:{k}: The {k} row's Codex tier {cell} is below its Codex floor {floor}."));
    }
    Ok(())
}

/// A Codex tier's slug is on. An unknown live list (never scanned) is not
/// "all off": a value the row already had (`stored`) stays, a new one cannot
/// be checked.
fn codex_slug_ok(tier: &CodexTier, stored: Option<&CodexTier>, active: &ActiveModels) -> bool {
    if active.codex_known() {
        active.codex.iter().any(|r| tier.model.as_deref() == Some(r.slug.as_str()))
    } else {
        stored == Some(tier)
    }
}

#[cfg(test)]
#[path = "manual_tests.rs"]
mod tests;
