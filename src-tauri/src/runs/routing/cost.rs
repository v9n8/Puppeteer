//! QO-08 cost (QO-FR08-16): what an accepted result costs, and the cost test
//! a Claude step down must pass on top of the quality rules of [`update`].
//!
//! A row redoing earlier work links to it (`rework_of`: a `[kind] rework:`
//! call, an escalation, a worker rework round). Rows sharing a first row (the
//! root) form a chain; its last row decides it: accepted, failed, or not
//! resolved yet, then left out of cost and count. A chain belongs to its
//! root's tier, so a cheap tier pays for the rework it caused even when the
//! rework ran one tier up, plus the checks that judged rounds 2 … n (λ = 1).
//! Codex tiers only move up ([`update`]'s Codex part), so the gate is
//! Claude-only and Codex figures are display only.

use std::collections::HashMap;
use std::hash::Hash;

use serde::{Deserialize, Serialize};

use super::report::{self, DecisionRow, Outcome, TierKey};
use super::update::{self, Change, Moves};
use crate::db::Db;

/// A step down needs this many resolved chains on both tiers …
pub const MIN_RESOLVED_CHAINS: u32 = 10;
/// … with at least this share of their rows' cost measured (percent).
pub const MIN_COVERAGE_PCT: u32 = 90;
/// Held: the tier below is not cheaper per accepted result.
pub const HELD_COST_NOT_LOWER: &str = "cost_not_lower";
/// Held: too few resolved chains, or too little of their cost measured.
pub const HELD_COST_DATA_MISSING: &str = "cost_data_missing";
/// The `cost_source` values whose `cost_usd` was measured; `tokens` (a token
/// count only) and NULL are not.
const MEASURED: [&str; 3] = ["ledger", "transcript", "thread_usage"];

/// A routing row with its cost and links (migration 0058).
#[derive(Debug, Clone, Default, PartialEq, sqlx::FromRow)]
pub struct CostRow {
    #[sqlx(flatten)]
    pub row: DecisionRow,
    pub id: String,
    /// `rowid`: the order of a chain's rounds.
    pub seq: i64,
    pub rework_of: Option<String>,
    pub judged_by: Option<String>,
    pub cost_usd: Option<f64>,
    pub cost_source: Option<String>,
}

impl CostRow {
    /// The row's cost when it was measured.
    fn measured_cost(&self) -> Option<f64> {
        self.cost_source.as_deref().filter(|s| MEASURED.contains(s)).and(self.cost_usd)
    }
}

/// One piece of work and its rework rounds; indexes into the rows given to
/// [`chains`]. `rows` are in round order (the root first); `rechecks` are the
/// checks that judged rounds 2 … n.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub root: usize,
    pub rows: Vec<usize>,
    pub rechecks: Vec<usize>,
    pub outcome: Outcome,
}

/// The first row of `i`'s chain: `rework_of` followed back until an id that
/// is not loaded. A cycle (never written) ends at its earliest row, the same
/// for every member.
fn root(rows: &[CostRow], at: &HashMap<&str, usize>, mut i: usize) -> usize {
    let mut path = vec![i];
    while let Some(next) = rows[i].rework_of.as_deref().and_then(|id| at.get(id)).copied() {
        if let Some(start) = path.iter().position(|p| *p == next) {
            return path[start..].iter().copied().min_by_key(|p| rows[*p].seq).unwrap_or(next);
        }
        path.push(next);
        i = next;
    }
    i
}

/// Pure (QO-AC96): the chains of `rows`, by their root's order.
pub fn chains(rows: &[CostRow]) -> Vec<Chain> {
    let at: HashMap<&str, usize> = rows.iter().enumerate().map(|(i, r)| (r.id.as_str(), i)).collect();
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..rows.len() {
        by_root.entry(root(rows, &at, i)).or_default().push(i);
    }
    let mut out: Vec<Chain> = by_root
        .into_iter()
        .map(|(root, mut members)| {
            members.sort_by_key(|i| rows[*i].seq);
            let mut rechecks: Vec<usize> = Vec::new();
            for i in members.iter().skip(1) {
                let check = rows[*i].judged_by.as_deref().and_then(|id| at.get(id)).copied();
                if let Some(c) = check.filter(|c| !members.contains(c) && !rechecks.contains(c)) {
                    rechecks.push(c);
                }
            }
            let last = *members.last().unwrap_or(&root);
            Chain { root, outcome: report::outcome(&rows[last].row), rows: members, rechecks }
        })
        .collect();
    out.sort_by_key(|c| rows[c.root].seq);
    out
}

/// The chains of one group (a task kind on a tier, or a report line).
/// `chains` counts every chain; the rest only the resolved ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct TierCost {
    pub chains: u32,
    pub resolved: u32,
    pub accepted: u32,
    /// Rounds of the resolved chains.
    pub rows: u32,
    /// Checks of rounds 2 … n added to the cost.
    pub rechecks: u32,
    /// Measured cost of `rows` and `rechecks`, in USD at list price.
    pub cost_usd: f64,
    /// Rows and rechecks whose cost was measured.
    pub covered_rows: u32,
}

impl TierCost {
    /// Cost per accepted result; `None` before any.
    pub fn cost_per_accepted(&self) -> Option<f64> {
        (self.accepted > 0).then(|| self.cost_usd / f64::from(self.accepted))
    }

    /// Share of the rows (and rechecks) whose cost was measured, in whole
    /// percent rounded down; 0 with no row.
    pub fn coverage_pct(&self) -> u32 {
        let all = self.rows + self.rechecks;
        if all == 0 {
            return 0;
        }
        (u64::from(self.covered_rows) * 100 / u64::from(all)) as u32
    }
}

/// Pure: the chains of `rows` summed per `key` of their root (no key → left
/// out). An unresolved chain only counts in `chains` (QO-AC96).
pub fn totals<K: Eq + Hash>(rows: &[CostRow], chains: &[Chain], key: impl Fn(&CostRow) -> Option<K>) -> HashMap<K, TierCost> {
    let mut out: HashMap<K, TierCost> = HashMap::new();
    for chain in chains {
        let Some(k) = key(&rows[chain.root]) else { continue };
        let total = out.entry(k).or_default();
        total.chains += 1;
        if chain.outcome == Outcome::NotCounted {
            continue;
        }
        total.resolved += 1;
        total.accepted += u32::from(matches!(chain.outcome, Outcome::Success { .. }));
        total.rows += chain.rows.len() as u32;
        total.rechecks += chain.rechecks.len() as u32;
        for i in chain.rows.iter().chain(&chain.rechecks) {
            if let Some(cost) = rows[*i].measured_cost() {
                total.cost_usd += cost;
                total.covered_rows += 1;
            }
        }
    }
    out
}

/// Per (task kind, tier of the root) — what the gate reads.
pub type TierCosts = HashMap<(String, TierKey), TierCost>;

pub fn tier_costs(rows: &[CostRow]) -> TierCosts {
    totals(rows, &chains(rows), |r| Some((r.row.task_kind.clone(), report::row_tier(&r.row)?)))
}

/// Per report line (engine, task kind, [`report::model_label`], effort), the
/// key of `report::Group`.
#[allow(dead_code)] // read by the cost report command (QO-T35)
pub fn group_costs(rows: &[CostRow]) -> HashMap<(String, String, String, String), TierCost> {
    totals(rows, &chains(rows), |r| {
        let effort = r.row.requested_effort.as_deref().map(str::trim).unwrap_or_default().to_string();
        Some((r.row.engine.clone(), r.row.task_kind.clone(), report::model_label(&r.row), effort))
    })
}

/// The cost figures a Claude step down was judged on, kept on its `Change`.
/// Integers, so `Change` stays `Eq`: CPA in millionths of a USD.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostCompare {
    pub from_cpa_micros: Option<u64>,
    pub to_cpa_micros: Option<u64>,
    /// Resolved chains.
    pub from_chains: u32,
    pub to_chains: u32,
    pub from_coverage_pct: u32,
    pub to_coverage_pct: u32,
}

fn micros(usd: Option<f64>) -> Option<u64> {
    usd.map(|v| (v * 1_000_000.0).round().max(0.0) as u64)
}

fn enough(t: &TierCost) -> bool {
    t.resolved >= MIN_RESOLVED_CHAINS && t.coverage_pct() >= MIN_COVERAGE_PCT
}

/// The pessimistic test: even with one fewer accepted result, the tier below
/// costs less per accepted result than the current one (no current accepted
/// result: any cost is lower).
fn costs_less(from: &TierCost, to: &TierCost) -> bool {
    if to.accepted < 2 {
        return false;
    }
    let to_bound = to.cost_usd / f64::from(to.accepted - 1);
    from.cost_per_accepted().is_none_or(|cpa| to_bound < cpa)
}

/// `None`: not a Claude step down, left alone. Else the figures and the
/// reason to hold it, if any.
fn judge(change: &Change, costs: &TierCosts) -> Option<(CostCompare, Option<&'static str>)> {
    let (Some(from), Some(to), None) = (change.from, change.to, &change.codex) else { return None };
    if update::at_or_above(to, Some(from)) {
        return None;
    }
    let of = |t| costs.get(&(change.kind.clone(), TierKey::Claude(t))).copied().unwrap_or_default();
    let (from, to) = (of(from), of(to));
    let compare = CostCompare {
        from_cpa_micros: micros(from.cost_per_accepted()),
        to_cpa_micros: micros(to.cost_per_accepted()),
        from_chains: from.resolved,
        to_chains: to.resolved,
        from_coverage_pct: from.coverage_pct(),
        to_coverage_pct: to.coverage_pct(),
    };
    let held = if !enough(&from) || !enough(&to) {
        Some(HELD_COST_DATA_MISSING)
    } else if !costs_less(&from, &to) {
        Some(HELD_COST_NOT_LOWER)
    } else {
        None
    };
    Some((compare, held))
}

/// Pure (QO-AC94, QO-AC95): every Claude step down, applicable or proposed,
/// gets its cost figures; one failing the cost test moves to `held` with its
/// reason. Step ups and Codex moves are left as they are.
pub fn gate(moves: &mut Moves, costs: &TierCosts) {
    let Moves { apply, propose, held } = moves;
    for list in [apply, propose] {
        list.retain_mut(|change| {
            let Some((compare, reason)) = judge(change, costs) else { return true };
            change.cost = Some(compare);
            let Some(reason) = reason else { return true };
            held.push(Change { held: Some(reason.to_string()), ..change.clone() });
            false
        });
    }
}

/// The rows made since `since` (RFC 3339), open ones too: an open last round
/// leaves its chain unresolved. A link to a row made earlier ends the chain
/// there.
pub async fn load(db: &Db, since: &str) -> Result<Vec<CostRow>, String> {
    sqlx::query_as(&format!(
        "SELECT {}, id, rowid AS seq, rework_of, judged_by, cost_usd, cost_source \
         FROM routing_decisions WHERE created_at >= ?",
        report::ROW_COLUMNS
    ))
    .bind(since)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "cost_tests.rs"]
mod tests;
