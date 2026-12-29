//! Layer 3a, read side: the routing report of Settings › Routing
//! and the success / failure of a recorded decision, which
//! the policy update counts as well. Built in Rust from the rows of a period
//! (a few thousand a month at most), so the rules stay pure and tested; no
//! model is called.

use serde::Serialize;

use super::codex_ladder;
use super::tier::{Effort, Model, Tier};
use crate::conductor::defaults::TASK_KINDS;
use crate::db::Db;

/// The columns of `routing_decisions` the report and the update read.
#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct DecisionRow {
    pub kind: String,
    pub decided_by: String,
    pub task_kind: String,
    pub requested_model: Option<String>,
    pub resolved_model: Option<String>,
    pub requested_effort: Option<String>,
    pub status: Option<String>,
    pub verification: Option<String>,
    pub total_tokens: Option<i64>,
    pub escalated: i64,
    pub policy_version: Option<i64>,
    /// A later check's verdict on this work, `'pass'` | `'fail'`.
    pub judged: Option<String>,
    /// 1 once the work was sent back for a rework.
    pub reworked: i64,
    /// The user's rating, -1 | 1.
    pub feedback: Option<i64>,
    /// The engine the work ran on, `claude` | `codex` (see [`ROW_COLUMNS`]).
    pub engine: String,
}

/// `engine` is not stored on the row: a worker row's `run_id` is its conductor,
/// which may run on the other engine, so a worker takes its own run's engine
/// and anything else its run's. A run no longer there counts as Claude.
pub const ROW_COLUMNS: &str = "kind, decided_by, task_kind, requested_model, resolved_model, requested_effort, \
     status, verification, total_tokens, escalated, policy_version, judged, reworked, feedback, \
     COALESCE((SELECT runs.engine FROM runs WHERE runs.id = CASE WHEN routing_decisions.kind = 'worker' \
     THEN routing_decisions.worker_run_id ELSE routing_decisions.run_id END), 'claude') AS engine";

/// How a row counts. Only a strong signal counts; `objective`
/// says the success was confirmed by someone other than the work itself (a
/// worker grading its own check is not), which a step down needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success { objective: bool },
    Failure,
    NotCounted,
}

/// How a row's outcome is read, in this order. The user's rating decides over
/// everything. Sent back for a rework, judged FAIL by a later
/// check, or retried one tier up → failure; judged PASS → objective success. A
/// worker: its own check passed → success (self-graded, not objective); it
/// failed → failure; no check said, or the user stopped it → not counted. A
/// sub-agent that only finished, failed or stopped says nothing about the
/// quality of its work → not counted.
pub fn outcome(row: &DecisionRow) -> Outcome {
    match row.feedback {
        Some(1) => return Outcome::Success { objective: true },
        Some(-1) => return Outcome::Failure,
        _ => {}
    }
    if row.reworked != 0 || row.judged.as_deref() == Some("fail") || row.escalated != 0 {
        return Outcome::Failure;
    }
    if row.judged.as_deref() == Some("pass") {
        return Outcome::Success { objective: true };
    }
    if row.kind != "worker" || row.status.as_deref() == Some("stopped") {
        return Outcome::NotCounted;
    }
    match row.verification.as_deref() {
        Some("pass") => Outcome::Success { objective: false },
        Some("fail") => Outcome::Failure,
        _ => Outcome::NotCounted,
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// The model a row ran on, as a family: the model that ran, else the one asked
/// for. A model of no Claude family (a Codex worker) is shown as stored; `""`
/// when neither is known (the engine picked).
pub fn model_label(row: &DecisionRow) -> String {
    let named = non_empty(row.resolved_model.as_deref()).or(non_empty(row.requested_model.as_deref()));
    match named {
        Some(m) => Model::family(m).map_or_else(|| m.to_string(), |f| f.as_str().to_string()),
        None => String::new(),
    }
}

/// A tier on one engine's ladder: a Claude family and effort, or a Codex model
/// slug and an effort of [`codex_ladder::LEVELS`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TierKey {
    Claude(Tier),
    Codex { model: String, effort: String },
}

/// The row's tier on its engine's ladder, when both parts are known. Claude:
/// the model family and a routed effort. Codex: the model that ran (else the
/// one asked for) as stored, and an effort a Codex run takes.
pub fn row_tier(row: &DecisionRow) -> Option<TierKey> {
    let effort = non_empty(row.requested_effort.as_deref())?;
    if row.engine == "codex" {
        let model = non_empty(row.resolved_model.as_deref()).or(non_empty(row.requested_model.as_deref()))?;
        let effort = codex_ladder::LEVELS.iter().find(|l| **l == effort)?;
        return Some(TierKey::Codex { model: model.to_string(), effort: effort.to_string() });
    }
    let model = Model::family(&model_label(row))?;
    Some(TierKey::Claude(Tier::new(model, Effort::parse(effort)?)))
}

/// One line of the report: a task kind on one tier of one engine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Group {
    /// `claude` | `codex`.
    pub engine: String,
    pub task_kind: String,
    /// Model family (or id); `""` = not known.
    pub model: String,
    /// `""` = not set.
    pub effort: String,
    pub runs: u32,
    /// Runs with a strong signal, a success or a failure (the base of the
    /// success rate; the "Strong signal" column).
    pub counted: u32,
    pub successes: u32,
    /// Mean of the runs that recorded tokens; `None` when none did.
    pub avg_tokens: Option<u64>,
    /// Runs retried one tier up.
    pub retried: u32,
    /// Runs whose model or effort the agent chose.
    pub by_agent: u32,
}

/// The `Agent` calls of sessions that had a policy, and how many
/// named a model, an effort, both. Claude rows only: a Codex v2
/// spawn never says what was asked for, and a v1 spawn may show Codex's
/// `medium` default as asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Adoption {
    pub calls: u32,
    pub with_model: u32,
    pub with_effort: u32,
    pub with_both: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub days: u32,
    pub groups: Vec<Group>,
    pub adoption: Adoption,
}

/// Claude first, then Codex, then any other engine by name.
fn engine_rank(engine: &str) -> u8 {
    match engine {
        "claude" => 0,
        "codex" => 1,
        _ => 2,
    }
}

fn kind_rank(kind: &str) -> usize {
    TASK_KINDS.iter().position(|k| *k == kind).unwrap_or(TASK_KINDS.len())
}

fn model_rank(model: &str) -> u8 {
    match Model::family(model) {
        Some(Model::Haiku) => 0,
        Some(Model::Sonnet) => 1,
        Some(Model::Opus) => 2,
        None if model.is_empty() => 4,
        None => 3,
    }
}

fn effort_rank(effort: &str) -> u8 {
    Effort::parse(effort).map_or(if effort.is_empty() { 4 } else { 3 }, |e| e as u8)
}

/// Pure: the report of `rows` (already cut to the period). Groups go by
/// engine (Claude first), then in the task kinds' order, then the tier from
/// cheapest; unknown parts last.
pub fn build(rows: &[DecisionRow], days: u32) -> Report {
    let mut groups: Vec<Group> = Vec::new();
    let mut tokens: Vec<(u64, u64)> = Vec::new();
    let mut adoption = Adoption::default();
    for row in rows {
        let model = model_label(row);
        let effort = non_empty(row.requested_effort.as_deref()).unwrap_or_default().to_string();
        let at = match groups
            .iter()
            .position(|g| g.engine == row.engine && g.task_kind == row.task_kind && g.model == model && g.effort == effort)
        {
            Some(i) => i,
            None => {
                let engine = row.engine.clone();
                groups.push(Group { engine, task_kind: row.task_kind.clone(), model, effort, ..Group::default() });
                tokens.push((0, 0));
                groups.len() - 1
            }
        };
        let group = &mut groups[at];
        group.runs += 1;
        match outcome(row) {
            Outcome::Success { .. } => {
                group.counted += 1;
                group.successes += 1;
            }
            Outcome::Failure => group.counted += 1,
            Outcome::NotCounted => {}
        }
        if row.escalated != 0 {
            group.retried += 1;
        }
        if row.decided_by == "agent" {
            group.by_agent += 1;
        }
        if let Some(t) = row.total_tokens.filter(|t| *t >= 0) {
            tokens[at].0 += t as u64;
            tokens[at].1 += 1;
        }
        if row.kind == "subagent" && row.engine == "claude" && row.policy_version.is_some_and(|v| v > 0) {
            let has_model = non_empty(row.requested_model.as_deref()).is_some();
            let has_effort = non_empty(row.requested_effort.as_deref()).is_some();
            adoption.calls += 1;
            adoption.with_model += u32::from(has_model);
            adoption.with_effort += u32::from(has_effort);
            adoption.with_both += u32::from(has_model && has_effort);
        }
    }
    for (group, (sum, n)) in groups.iter_mut().zip(tokens) {
        group.avg_tokens = (n > 0).then(|| (sum + n / 2) / n);
    }
    groups.sort_by(|a, b| {
        let engine = (engine_rank(&a.engine), &a.engine).cmp(&(engine_rank(&b.engine), &b.engine));
        engine.then((kind_rank(&a.task_kind), &a.task_kind, model_rank(&a.model), &a.model, effort_rank(&a.effort), &a.effort).cmp(&(
            kind_rank(&b.task_kind),
            &b.task_kind,
            model_rank(&b.model),
            &b.model,
            effort_rank(&b.effort),
            &b.effort,
        )))
    });
    Report { days, groups, adoption }
}

/// The periods Settings › Routing offers.
pub const PERIODS: [u32; 2] = [7, 30];

/// The report of the last `days` days (rows made since then).
pub async fn load(db: &Db, days: u32) -> Result<Report, String> {
    if !PERIODS.contains(&days) {
        return Err(format!("days must be one of {PERIODS:?}"));
    }
    let since = (chrono::Utc::now() - chrono::Duration::days(i64::from(days))).to_rfc3339();
    let rows: Vec<DecisionRow> =
        sqlx::query_as(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions WHERE created_at >= ? ORDER BY created_at"))
            .bind(since)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(build(&rows, days))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn row(kind: &str, task_kind: &str, model: Option<&str>, effort: Option<&str>) -> DecisionRow {
        DecisionRow {
            kind: kind.into(),
            decided_by: "agent".into(),
            task_kind: task_kind.into(),
            requested_model: model.map(Into::into),
            resolved_model: None,
            requested_effort: effort.map(Into::into),
            status: Some("completed".into()),
            verification: None,
            total_tokens: None,
            escalated: 0,
            policy_version: Some(1),
            judged: None,
            reworked: 0,
            feedback: None,
            engine: "claude".into(),
        }
    }

    /// A Codex worker's row: the slug that ran and its effort.
    pub(crate) fn codex_row(task_kind: &str, model: &str, effort: &str) -> DecisionRow {
        DecisionRow {
            engine: "codex".into(),
            resolved_model: Some(model.into()),
            ..row("worker", task_kind, None, Some(effort))
        }
    }

    /// Only a strong signal counts.
    #[test]
    fn success_and_failure_follow_the_kind_of_work() {
        let worker = |verification: Option<&str>, status: &str| DecisionRow {
            verification: verification.map(Into::into),
            status: Some(status.into()),
            ..row("worker", "test", None, None)
        };
        let self_graded = Outcome::Success { objective: false };
        assert_eq!(outcome(&worker(Some("pass"), "completed")), self_graded, "a worker's own check is not objective");
        assert_eq!(outcome(&worker(Some("fail"), "completed")), Outcome::Failure);
        assert_eq!(outcome(&worker(Some("pass"), "failed")), self_graded, "the check decides, not the turn");
        for none in [Some("none"), Some("missing"), None] {
            assert_eq!(outcome(&worker(none, "completed")), Outcome::NotCounted);
        }
        assert_eq!(outcome(&worker(Some("pass"), "stopped")), Outcome::NotCounted, "the user stopped it");
        assert_eq!(outcome(&DecisionRow { escalated: 1, ..worker(Some("fail"), "completed") }), Outcome::Failure);

        let call = |status: Option<&str>| DecisionRow { status: status.map(Into::into), ..row("subagent", "search", None, None) };
        assert_eq!(outcome(&call(Some("completed"))), Outcome::NotCounted, "only finished: a weak signal");
        assert_eq!(outcome(&call(Some("failed"))), Outcome::NotCounted, "a tool error says nothing about the work");
        assert_eq!(outcome(&call(Some("stopped"))), Outcome::NotCounted);
        assert_eq!(outcome(&call(None)), Outcome::NotCounted, "still open");
        assert_eq!(outcome(&DecisionRow { escalated: 1, ..call(Some("completed")) }), Outcome::Failure, "retried one tier up");
    }

    /// Precedence: the user's rating wins, then rework, a later
    /// check's verdict and a retry, then a worker's own check.
    #[test]
    fn the_strongest_signal_on_a_row_decides() {
        let objective = Outcome::Success { objective: true };
        let worker = DecisionRow { verification: Some("pass".into()), ..row("worker", "implement", None, None) };
        let call = row("subagent", "implement", None, None);
        let judged = |verdict: &str| DecisionRow { judged: Some(verdict.into()), ..call.clone() };

        assert_eq!(outcome(&judged("fail")), Outcome::Failure);
        assert_eq!(outcome(&judged("pass")), objective, "a later check confirmed it");
        assert_eq!(outcome(&DecisionRow { reworked: 1, ..call.clone() }), Outcome::Failure);

        let disliked = |r: &DecisionRow| DecisionRow { feedback: Some(-1), ..r.clone() };
        assert_eq!(outcome(&disliked(&judged("pass"))), Outcome::Failure, "beats a later check's PASS");
        assert_eq!(outcome(&disliked(&worker)), Outcome::Failure, "beats the worker's own PASS");
        let liked = |r: &DecisionRow| DecisionRow { feedback: Some(1), ..r.clone() };
        assert_eq!(outcome(&liked(&DecisionRow { escalated: 1, ..call.clone() })), objective, "beats a retry");
        assert_eq!(outcome(&liked(&judged("fail"))), objective);
        assert_eq!(outcome(&liked(&call)), objective, "a sub-agent the user rated counts");

        assert_eq!(outcome(&DecisionRow { reworked: 1, ..worker.clone() }), Outcome::Failure, "rework beats the own PASS");
        assert_eq!(outcome(&DecisionRow { reworked: 1, ..judged("pass") }), Outcome::Failure, "rework beats a PASS");
        assert_eq!(outcome(&DecisionRow { judged: Some("fail".into()), ..worker }), Outcome::Failure);
    }

    /// End to end: five reworked turns on the current tier are five
    /// failures, which step the kind up.
    #[test]
    fn reworked_turns_step_the_kind_up() {
        use crate::runs::routing::policy::KindRule;
        use crate::runs::routing::tier::Tier;
        use crate::runs::routing::update::{recompute, stats};
        let rows: Vec<DecisionRow> =
            (0..5).map(|_| DecisionRow { reworked: 1, ..row("subagent", "implement", Some("opus"), Some("medium")) }).collect();
        let s = stats(&rows);
        let basis = s[&("implement".to_string(), TierKey::Claude(Tier::new(Model::Opus, Effort::Medium)))];
        assert_eq!((basis.samples, basis.failures), (5, 5));
        let table = [KindRule {
            kind: "implement".into(),
            tier: Some(Tier::new(Model::Opus, Effort::Medium)),
            floor: Some(Tier::new(Model::Sonnet, Effort::Medium)),
            codex: None,
            codex_floor: None,
        }];
        let moves = recompute(&table, &s, &Model::ALL);
        assert_eq!(moves.apply.len(), 1);
        assert_eq!(moves.apply[0].to, Some(Tier::new(Model::Opus, Effort::High)));
    }

    /// A sub-agent of an effort-only Codex cell asks for no model: its row is
    /// keyed by the model the result says it ran on; with none known it still
    /// shows in the report, only outside the tier counts.
    #[test]
    fn an_effort_only_codex_sub_agent_row_counts_on_the_model_it_ran_on() {
        let ran = DecisionRow { engine: "codex".into(), resolved_model: Some("gpt-session".into()), ..row("subagent", "search", None, Some("low")) };
        assert_eq!(row_tier(&ran), Some(TierKey::Codex { model: "gpt-session".into(), effort: "low".into() }));
        let unknown = DecisionRow { resolved_model: None, ..ran.clone() };
        assert_eq!(row_tier(&unknown), None);
        let groups: Vec<_> = build(&[ran, unknown], 7).groups.into_iter().map(|g| (g.task_kind, g.model, g.effort, g.runs)).collect();
        assert_eq!(groups, [("search".into(), "gpt-session".into(), "low".into(), 1), ("search".into(), String::new(), "low".into(), 1)]);
    }

    #[test]
    fn the_model_is_the_one_that_ran_as_a_family() {
        let mut r = row("subagent", "search", Some("sonnet"), Some("low"));
        assert_eq!(model_label(&r), "sonnet");
        r.resolved_model = Some("claude-haiku-5-5".into());
        assert_eq!(model_label(&r), "haiku", "the model that ran wins");
        assert_eq!(row_tier(&r), Some(TierKey::Claude(Tier::new(Model::Haiku, Effort::Low))));
        // QO-08: a Codex row is no longer dropped; it is on the Codex ladder.
        let codex = codex_row("implement", "gpt-5-codex", "xhigh");
        assert_eq!(model_label(&codex), "gpt-5-codex");
        assert_eq!(row_tier(&codex), Some(TierKey::Codex { model: "gpt-5-codex".into(), effort: "xhigh".into() }));
        let asked = DecisionRow { resolved_model: None, requested_model: Some("gpt-5".into()), ..codex.clone() };
        assert_eq!(row_tier(&asked), Some(TierKey::Codex { model: "gpt-5".into(), effort: "xhigh".into() }), "the model asked for");
        assert_eq!(row_tier(&DecisionRow { resolved_model: None, ..codex.clone() }), None, "the engine picked the model");
        assert_eq!(row_tier(&codex_row("implement", "gpt-5", "minimal")), None, "an effort a Codex run does not take");
        let on_claude = DecisionRow { engine: "claude".into(), ..codex };
        assert_eq!(row_tier(&on_claude), None, "a Codex slug is no Claude family");
        assert_eq!(model_label(&row("subagent", "other", None, None)), "");
        assert_eq!(row_tier(&row("subagent", "docs", Some("opus"), Some("max"))), None, "an effort off the ladder");
    }

    /// A Codex worker on `gpt-x / high` with a strong result counts
    /// on its own engine's tier and has its own line in the report.
    #[test]
    fn a_codex_worker_counts_on_its_own_tier() {
        use crate::runs::routing::update::stats;
        let rows = vec![
            DecisionRow { reworked: 1, ..codex_row("implement", "gpt-x", "high") },
            DecisionRow { feedback: Some(1), ..codex_row("implement", "gpt-x", "high") },
            codex_row("implement", "gpt-x", "high"),
            DecisionRow { reworked: 1, ..row("subagent", "implement", Some("opus"), Some("high")) },
        ];
        let s = stats(&rows);
        let key = ("implement".to_string(), TierKey::Codex { model: "gpt-x".into(), effort: "high".into() });
        assert_eq!((s[&key].samples, s[&key].successes, s[&key].failures, s[&key].objective_successes), (2, 1, 1, 1));
        assert_eq!(s[&("implement".to_string(), TierKey::Claude(Tier::new(Model::Opus, Effort::High)))].failures, 1);

        let report = build(&rows, 7);
        let keys: Vec<(&str, &str, &str)> =
            report.groups.iter().map(|g| (g.engine.as_str(), g.model.as_str(), g.effort.as_str())).collect();
        assert_eq!(keys, vec![("claude", "opus", "high"), ("codex", "gpt-x", "high")], "Claude first");
        assert_eq!((report.groups[1].runs, report.groups[1].counted, report.groups[1].successes), (3, 2, 1));
    }

    /// Runs, success, average tokens, retries and the agent's choices
    /// per task kind × tier, from sample decisions; only strong signals are
    /// counted.
    #[test]
    fn the_report_groups_by_kind_and_tier() {
        let mut rows = Vec::new();
        // test on sonnet / medium: 3 completed (one retried), 1 failed, 1 stopped; tokens on 2.
        // Only the retried one has a strong signal (a failure).
        for (status, escalated, tokens, by) in [
            ("completed", 0, Some(1000), "agent"),
            ("completed", 0, Some(2001), "agent"),
            ("completed", 1, None, "default"),
            ("failed", 0, None, "agent"),
            ("stopped", 0, None, "default"),
        ] {
            rows.push(DecisionRow {
                status: Some(status.into()),
                escalated,
                total_tokens: tokens,
                decided_by: by.into(),
                ..row("subagent", "test", Some("sonnet"), Some("medium"))
            });
        }
        // Its retry on opus / medium, and a worker for review.
        rows.push(DecisionRow { decided_by: "escalation".into(), total_tokens: Some(500), ..row("subagent", "test", Some("opus"), Some("medium")) });
        rows.push(DecisionRow {
            verification: Some("pass".into()),
            resolved_model: Some("claude-opus-5-5".into()),
            ..row("worker", "review", None, Some("medium"))
        });
        // A call that named nothing, in a session with no policy.
        rows.push(DecisionRow { decided_by: "default".into(), policy_version: Some(0), ..row("subagent", "other", None, None) });
        // search comes before test in the kinds' order.
        rows.push(row("subagent", "search", Some("haiku"), Some("low")));

        let report = build(&rows, 7);
        assert_eq!(report.days, 7);
        let keys: Vec<(&str, &str, &str)> =
            report.groups.iter().map(|g| (g.task_kind.as_str(), g.model.as_str(), g.effort.as_str())).collect();
        assert_eq!(
            keys,
            vec![
                ("search", "haiku", "low"),
                ("review", "opus", "medium"),
                ("test", "sonnet", "medium"),
                ("test", "opus", "medium"),
                ("other", "", ""),
            ]
        );
        let test = &report.groups[2];
        assert_eq!(
            *test,
            Group {
                engine: "claude".into(),
                task_kind: "test".into(),
                model: "sonnet".into(),
                effort: "medium".into(),
                runs: 5,
                counted: 1,
                successes: 0,
                avg_tokens: Some(1501),
                retried: 1,
                by_agent: 3,
            }
        );
        assert_eq!((report.groups[1].counted, report.groups[1].successes), (1, 1));
        assert_eq!((report.groups[0].runs, report.groups[0].counted), (1, 0), "a sub-agent that only completed");
        assert_eq!(report.groups[3].by_agent, 0, "a retry is not the agent's own choice");
        assert_eq!(report.groups[4].avg_tokens, None);
    }

    /// Only the `Agent` calls of sessions bound to a policy count.
    #[test]
    fn adoption_counts_calls_of_sessions_with_a_policy() {
        let rows = vec![
            row("subagent", "search", Some("sonnet"), Some("low")),
            row("subagent", "search", Some("sonnet"), None),
            row("subagent", "search", None, Some("low")),
            row("subagent", "other", Some(" "), None),
            DecisionRow { policy_version: Some(0), ..row("subagent", "search", None, None) },
            DecisionRow { policy_version: None, ..row("subagent", "search", None, None) },
            row("worker", "implement", Some("opus"), Some("medium")),
        ];
        assert_eq!(build(&rows, 30).adoption, Adoption { calls: 4, with_model: 2, with_effort: 2, with_both: 1 });
        assert_eq!(build(&[], 30), Report { days: 30, ..Report::default() });
    }

    /// Codex sub-agent rows of a session with a policy are not
    /// counted, whatever they carry.
    #[test]
    fn adoption_counts_claude_rows_only() {
        let codex = |model: Option<&str>, effort: Option<&str>| DecisionRow { engine: "codex".into(), ..row("subagent", "review", model, effort) };
        let rows = vec![
            row("subagent", "search", Some("sonnet"), Some("low")),
            row("subagent", "search", None, None),
            codex(Some("gpt-5"), Some("medium")),
            codex(None, Some("high")),
            codex(None, None),
        ];
        assert_eq!(build(&rows, 30).adoption, Adoption { calls: 2, with_model: 1, with_effort: 1, with_both: 1 });
    }

    #[tokio::test]
    async fn the_report_reads_the_period_only() {
        let db = crate::runs::routing::policy::tests::db().await;
        let at = |days_ago: i64| (chrono::Utc::now() - chrono::Duration::days(days_ago)).to_rfc3339();
        for (id, created) in [("a", at(1)), ("b", at(10)), ("c", at(40))] {
            sqlx::query(
                "INSERT INTO routing_decisions (id, created_at, kind, decided_by, task_kind, requested_model, requested_effort, status) \
                 VALUES (?, ?, 'subagent', 'agent', 'docs', 'sonnet', 'medium', 'completed')",
            )
            .bind(id)
            .bind(created)
            .execute(&db)
            .await
            .unwrap();
        }
        assert_eq!(load(&db, 7).await.unwrap().groups[0].runs, 1);
        assert_eq!(load(&db, 30).await.unwrap().groups[0].runs, 2);
        assert!(load(&db, 365).await.is_err());
    }

    /// QO-08: a worker row's engine is its own run's, not its conductor's; any
    /// other row's is its run's; a run no longer there counts as Claude.
    #[tokio::test]
    async fn a_row_takes_the_engine_of_the_run_that_did_the_work() {
        let db = crate::commands::response_styles::tests::test_db().await;
        for (id, engine) in [("conductor", "claude"), ("cx-worker", "codex"), ("cx-session", "codex")] {
            sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES (?, 'p1', 'session', ?, 'c')")
                .bind(id)
                .bind(engine)
                .execute(&db)
                .await
                .unwrap();
        }
        for (id, kind, run_id, worker) in [
            ("a", "worker", "conductor", Some("cx-worker")),
            ("b", "subagent", "conductor", None),
            ("c", "subagent", "cx-session", None),
            ("d", "subagent", "gone", None),
        ] {
            sqlx::query(
                "INSERT INTO routing_decisions (id, run_id, created_at, kind, decided_by, task_kind, worker_run_id) \
                 VALUES (?, ?, 'c', ?, 'agent', 'implement', ?)",
            )
            .bind(id)
            .bind(run_id)
            .bind(kind)
            .bind(worker)
            .execute(&db)
            .await
            .unwrap();
        }
        let engines: Vec<String> = sqlx::query_as::<_, DecisionRow>(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions ORDER BY id"))
            .fetch_all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.engine)
            .collect();
        assert_eq!(engines, vec!["codex", "claude", "codex", "claude"]);
    }
}
