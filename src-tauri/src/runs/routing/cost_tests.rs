use super::*;
use crate::runs::routing::policy::{self, CodexTier};
use crate::runs::routing::report::tests::row;
use crate::runs::routing::tier::{Effort::*, Model::*, Tier};
use crate::runs::routing::update::CodexMove;

/// Rows built in seq order, ids `r<seq>`.
#[derive(Default)]
struct Rows(Vec<CostRow>);

impl Rows {
    fn add(&mut self, row: DecisionRow, cost: Option<f64>, source: &str) -> String {
        let seq = self.0.len() as i64 + 1;
        let id = format!("r{seq}");
        let cost_source = (!source.is_empty()).then(|| source.to_string());
        self.0.push(CostRow { row, id: id.clone(), seq, cost_usd: cost, cost_source, ..CostRow::default() });
        id
    }

    fn get(&mut self, id: &str) -> &mut CostRow {
        self.0.iter_mut().find(|r| r.id == id).unwrap()
    }

    /// A sub-agent of `kind` on `tier` a check judged.
    fn judged(&mut self, kind: &str, tier: Tier, verdict: &str, cost: f64) -> String {
        let r = DecisionRow { judged: Some(verdict.into()), ..row("subagent", kind, Some(tier.model.as_str()), Some(tier.effort.as_str())) };
        self.add(r, Some(cost), "transcript")
    }

    fn check(&mut self, cost: f64) -> String {
        self.add(row("subagent", "review", Some("sonnet"), Some("medium")), Some(cost), "transcript")
    }

    /// `first` chains accepted first time at `cost`, and `reworked` chains
    /// sent back once (first pass + rework at `cost`, each judged by a check
    /// at `check`).
    fn tier(&mut self, kind: &str, tier: Tier, first: usize, reworked: usize, cost: f64, check: f64) {
        for _ in 0..first {
            self.judged(kind, tier, "pass", cost);
        }
        for _ in 0..reworked {
            let a = self.judged(kind, tier, "fail", cost);
            let c1 = self.check(check);
            let b = self.judged(kind, tier, "pass", cost);
            let c2 = self.check(check);
            let a_row = self.get(&a);
            a_row.row.reworked = 1;
            a_row.judged_by = Some(c1);
            let b_row = self.get(&b);
            b_row.rework_of = Some(a);
            b_row.judged_by = Some(c2);
        }
    }
}

const OPUS_LOW: Tier = Tier::new(Opus, Low);
const SONNET_HIGH: Tier = Tier::new(Sonnet, High);

fn step_down(kind: &str, from: Tier, to: Tier) -> Change {
    Change { kind: kind.into(), from: Some(from), to: Some(to), basis: None, floor: None, codex: None, cost: None, held: None }
}

fn key(kind: &str, tier: Tier) -> (String, TierKey) {
    (kind.to_string(), TierKey::Claude(tier))
}

/// QO-AC96: a chain follows `rework_of` to its first row and its last round
/// decides it; one whose last round says nothing is left out of cost and
/// count. Checks of rounds 2 … n add their cost, the first check does not.
#[test]
fn a_chain_is_decided_by_its_last_round() {
    let mut rows = Rows::default();
    rows.tier("implement", SONNET_HIGH, 1, 1, 0.4, 0.15);
    // Reworked, then a round no check judged yet: unresolved.
    let a = rows.judged("implement", SONNET_HIGH, "fail", 0.4);
    rows.get(&a).row.reworked = 1;
    let open = rows.add(row("subagent", "implement", Some("sonnet"), Some("high")), Some(9.0), "transcript");
    rows.get(&open).rework_of = Some(a.clone());
    // A link to a row not loaded starts a chain; a cycle is one chain.
    let lone = rows.judged("implement", SONNET_HIGH, "pass", 0.4);
    rows.get(&lone).rework_of = Some("gone".into());
    let (x, y) = (rows.judged("implement", SONNET_HIGH, "fail", 0.4), rows.judged("implement", SONNET_HIGH, "fail", 0.4));
    rows.get(&x).rework_of = Some(y.clone());
    rows.get(&y).rework_of = Some(x.clone());

    let all = chains(&rows.0);
    let of = |id: &str| all.iter().find(|c| c.rows.iter().any(|i| rows.0[*i].id == id)).unwrap();
    // r1 first time; r2 (+ check r3) reworked by r4 (judged by r5).
    assert_eq!(of("r1").rows, vec![0]);
    assert_eq!((of("r4").root, of("r4").rows.clone(), of("r4").rechecks.clone()), (1, vec![1, 3], vec![4]));
    assert_eq!(of("r4").outcome, Outcome::Success { objective: true });
    assert_eq!((of(&open).rows.len(), of(&open).outcome), (2, Outcome::NotCounted));
    assert_eq!(of(&lone).rows.len(), 1);
    assert_eq!((of(&x).root, of(&x).rows.len()), (of(&y).root, 2));

    let costs = tier_costs(&rows.0);
    let t = costs[&key("implement", SONNET_HIGH)];
    // Chains: r1, r2→r4, a→open, lone, x↔y; the unresolved one only in `chains`.
    assert_eq!((t.chains, t.resolved, t.accepted), (5, 4, 3));
    assert_eq!((t.rows, t.rechecks, t.covered_rows), (6, 1, 7));
    assert!((t.cost_usd - (0.4 * 6.0 + 0.15)).abs() < 1e-9, "{}", t.cost_usd);
    assert_eq!(t.coverage_pct(), 100);
    // The checks are rows of their own kind; none judged, so none resolved.
    assert_eq!(costs[&key("review", Tier::new(Sonnet, Medium))].resolved, 0);
    let groups = group_costs(&rows.0);
    let line = ("claude".to_string(), "implement".to_string(), "sonnet".to_string(), "high".to_string());
    assert_eq!(groups[&line], t);
}

/// QO-AC94 on the worked example of the design (plan-cost §3.3): `sonnet/high`
/// costs 0.565 per accepted result against 0.60 one tier up. With 10 chains
/// the pessimistic denominator (5.65 / 9 = 0.628) holds the step down; with
/// 20 chains (11.3 / 19 = 0.595) it passes.
#[test]
fn a_step_down_must_cost_less_per_accepted_result() {
    let gated = |first: usize, reworked: usize| {
        let mut rows = Rows::default();
        rows.tier("implement", OPUS_LOW, 10, 0, 0.6, 0.0);
        rows.tier("implement", SONNET_HIGH, first, reworked, 0.4, 0.15);
        let mut moves = Moves { apply: vec![step_down("implement", OPUS_LOW, SONNET_HIGH)], ..Moves::default() };
        gate(&mut moves, &tier_costs(&rows.0));
        moves
    };
    let held = gated(7, 3);
    assert!(held.apply.is_empty());
    let compare = CostCompare {
        from_cpa_micros: Some(600_000),
        to_cpa_micros: Some(565_000),
        from_chains: 10,
        to_chains: 10,
        from_coverage_pct: 100,
        to_coverage_pct: 100,
    };
    assert_eq!(
        held.held,
        vec![Change { cost: Some(compare), held: Some(HELD_COST_NOT_LOWER.into()), ..step_down("implement", OPUS_LOW, SONNET_HIGH) }]
    );

    let passed = gated(14, 6);
    assert!(passed.held.is_empty());
    let compare = CostCompare { to_chains: 20, ..compare };
    assert_eq!(passed.apply, vec![Change { cost: Some(compare), ..step_down("implement", OPUS_LOW, SONNET_HIGH) }]);
}

/// QO-AC95: fewer than 10 resolved chains, or under 90 % of the cost
/// measured, on either tier holds the step down, applicable or proposed.
/// Step ups and Codex moves are left alone.
#[test]
fn a_step_down_without_enough_cost_data_is_held() {
    let reason = |build: &dyn Fn(&mut Rows)| {
        let mut rows = Rows::default();
        build(&mut rows);
        let mut moves = Moves { propose: vec![step_down("test", OPUS_LOW, SONNET_HIGH)], ..Moves::default() };
        gate(&mut moves, &tier_costs(&rows.0));
        assert!(moves.propose.is_empty());
        moves.held[0].held.clone()
    };
    let missing = Some(HELD_COST_DATA_MISSING.to_string());
    assert_eq!(reason(&|_| {}), missing, "no data");
    assert_eq!(
        reason(&|r| {
            r.tier("test", OPUS_LOW, 10, 0, 0.6, 0.0);
            r.tier("test", SONNET_HIGH, 9, 0, 0.1, 0.0);
        }),
        missing,
        "9 chains below"
    );
    let unmeasured = |r: &mut Rows| {
        r.tier("test", OPUS_LOW, 10, 0, 0.6, 0.0);
        r.tier("test", SONNET_HIGH, 20, 0, 0.1, 0.0);
        for id in ["r11", "r12", "r13"] {
            let row = r.get(id);
            (row.cost_usd, row.cost_source) = (None, Some("tokens".into()));
        }
    };
    assert_eq!(reason(&unmeasured), missing, "17 of 20 rows measured");
    let mut rows = Rows::default();
    unmeasured(&mut rows);
    assert_eq!(tier_costs(&rows.0)[&key("test", SONNET_HIGH)].coverage_pct(), 85);

    let up = Change { from: Some(SONNET_HIGH), to: Some(OPUS_LOW), ..step_down("test", OPUS_LOW, SONNET_HIGH) };
    let codex_tier = |effort: &str| Some(CodexTier { model: "gpt".into(), effort: effort.into() });
    let codex = Change {
        from: None,
        to: None,
        codex: Some(CodexMove { from: codex_tier("high"), to: codex_tier("medium") }),
        ..step_down("test", OPUS_LOW, SONNET_HIGH)
    };
    let mut moves = Moves { apply: vec![up.clone(), codex.clone()], ..Moves::default() };
    gate(&mut moves, &TierCosts::new());
    assert_eq!(moves, Moves { apply: vec![up, codex], ..Moves::default() });
}

/// The gate in a recompute: a step down the quality rules allow, with no
/// cost data, makes no version; the proposal keeps it as held.
#[tokio::test]
async fn a_recompute_holds_a_step_down_without_cost_data() {
    let db = policy::tests::db().await;
    policy::ensure_seeded(&db).await.unwrap();
    // `test` is on sonnet/medium (floor sonnet/low): 20 confirmed passes on sonnet/low.
    let at = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    for _ in 0..20 {
        sqlx::query(
            "INSERT INTO routing_decisions (id, created_at, finished_at, kind, decided_by, task_kind, requested_model, requested_effort, status, verification, judged) \
             VALUES (?, ?, ?, 'worker', 'agent', 'test', 'sonnet', 'low', 'completed', 'pass', 'pass')",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&at)
        .bind(&at)
        .execute(&db)
        .await
        .unwrap();
    }
    assert_eq!(update::run(&db, true, chrono::Utc::now()).await.unwrap(), update::Recomputed::Unchanged);
    let listed = update::list(&db).await.unwrap();
    assert_eq!(listed.versions.len(), 1, "no new version");
    let proposal = listed.proposal.expect("held moves are kept");
    assert!(proposal.changes.is_empty());
    let held = &proposal.held[0];
    assert_eq!((held.kind.as_str(), held.to, held.held.as_deref()), ("test", Some(Tier::new(Sonnet, Low)), Some(HELD_COST_DATA_MISSING)));
    assert_eq!(held.cost.map(|c| (c.from_chains, c.to_chains)), Some((0, 20)));
}
