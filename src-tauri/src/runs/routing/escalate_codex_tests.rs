//! A failed Codex worker is retried one tier up on the Codex ladder
//! ([`super::codex_ladder`]), under the same skip rules as a Claude worker.

use super::codex_ladder::{Rung, Step};
use super::escalate::*;
use crate::conductor::defaults::EffortSource;
use crate::db::Db;
use crate::runs::routing::record::Verification;

fn rung(slug: &str, efforts: &[&str]) -> Rung {
    Rung { slug: slug.into(), efforts: efforts.iter().map(|e| e.to_string()).collect() }
}

/// A Codex worker on `gpt-b` at `medium`; `gpt-a` heads the cached list.
fn facts() -> Facts {
    let all = ["low", "medium", "high", "xhigh"];
    Facts {
        verification: "fail".into(),
        run_status: "done".into(),
        engine: "codex".into(),
        enabled: true,
        retried: false,
        model: None,
        effort: None,
        ceiling: None,
        claude_on: vec![],
        running: 0,
        max_workers: 3,
        model_id: Some("gpt-b".into()),
        effort_id: Some("medium".into()),
        codex_models: vec![rung("gpt-a", &all), rung("gpt-b", &all), rung("gpt-b-mini", &all)],
    }
}

fn decide(change: fn(&mut Facts)) -> Decision {
    let mut f = facts();
    change(&mut f);
    decide_escalation(&f)
}

fn codex(model: Option<&str>, effort: &str) -> Decision {
    Decision::EscalateCodex(Step { model: model.map(str::to_string), effort: effort.into() })
}

#[test]
fn a_failed_codex_worker_steps_its_effort_then_its_model() {
    assert_eq!(decide_escalation(&facts()), codex(None, "high"));
    assert_eq!(decide(|f| f.effort_id = Some("high".into())), codex(None, "xhigh"));
    // At its top effort the model moves toward the head, never to the -mini.
    assert_eq!(decide(|f| f.effort_id = Some("xhigh".into())), codex(Some("gpt-a"), "xhigh"));
    // A failed run (an error ended the turn) that still said FAIL is retried.
    assert_eq!(decide(|f| f.run_status = "failed".into()), codex(None, "high"));
    // No list cached: the effort goes up on low, medium, high only.
    assert_eq!(decide(|f| f.codex_models.clear()), codex(None, "high"));
}

#[test]
fn a_codex_retry_skips_an_off_slug() {
    let all = ["low", "medium", "high", "xhigh"];
    let listed = vec![rung("a", &all), rung("b", &all), rung("c", &all)];
    let on = |ids: &[&str]| crate::model_policy::EnabledModels { codex: Some(ids.iter().map(|s| s.to_string()).collect()), ..Default::default() };
    // `c` at its top effort, `b` off: the retry goes to `a`, never to `b`.
    let rungs = super::runtime_guard::escalation_rungs(listed.clone(), Some("c"), &on(&["a", "c"]));
    let at_top = |f: &mut Facts| (f.model_id, f.effort_id) = (Some("c".into()), Some("xhigh".into()));
    let mut f = Facts { codex_models: rungs, ..facts() };
    at_top(&mut f);
    assert_eq!(decide_escalation(&f), codex(Some("a"), "xhigh"));
    // Only the worker's own slug left: its effort is already the top, so no retry.
    let mut f = Facts { codex_models: super::runtime_guard::escalation_rungs(listed, Some("c"), &on(&["c"])), ..facts() };
    at_top(&mut f);
    assert_eq!(decide_escalation(&f), Decision::Skip(Skip::TopTier));
}

#[test]
fn a_codex_worker_at_the_top_is_not_retried() {
    let top = Decision::Skip(Skip::TopTier);
    assert_eq!(decide(|f| (f.model_id, f.effort_id) = (Some("gpt-a".into()), Some("xhigh".into()))), top);
    assert_eq!(decide(|f| f.effort_id = None), top, "the engine picked the effort");
    assert_eq!(decide(|f| (f.codex_models, f.effort_id) = (vec![], Some("high".into()))), top);
}

#[test]
fn the_codex_skips_match_claudes() {
    assert_eq!(decide(|f| f.verification = "pass".into()), Decision::Skip(Skip::NotFailed));
    assert_eq!(decide(|f| f.run_status = "cancelled".into()), Decision::Skip(Skip::Cancelled));
    assert_eq!(decide(|f| f.enabled = false), Decision::Skip(Skip::Disabled));
    assert_eq!(decide(|f| f.retried = true), Decision::Skip(Skip::AlreadyRetried));
    assert_eq!(decide(|f| f.running = 3), Decision::Skip(Skip::CapReached));
}

#[test]
fn a_codex_override_survives_the_resume_effort_check() {
    for effort in super::codex_ladder::LEVELS {
        assert_eq!(crate::commands::runs::resolve_effort(Some(effort.into()), ""), Some(effort.to_string()));
    }
}

async fn db() -> Db {
    let db = crate::commands::response_styles::tests::test_db().await;
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, model, effort, status, created_at) \
         VALUES ('c', 'p1', 'session', 'claude', 'conductor', NULL, 'claude-opus-5-5', 'high', 'running', 'c'), \
                ('w', 'p1', 'session', 'codex', 'worker', 'c', 'gpt-b', 'xhigh', 'done', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO conductor_sessions (id, project_id, goal, status, max_workers, created_at) VALUES ('c', 'p1', '', 'running', 3, 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

#[tokio::test]
async fn a_codex_retry_gets_an_escalation_row() {
    let db = db().await;
    super::worker::spawned(&db, "c", "w", &serde_json::json!({"task_kind": "review"}), EffortSource::WorkerSetting).await;
    super::worker::verified(&db, "w", Verification::Fail).await;
    let closed = close_and_read(&db, "w").await.unwrap();
    assert_eq!(
        (closed.engine.as_deref(), closed.model.as_deref(), closed.effort.as_deref()),
        (Some("codex"), Some("gpt-b"), Some("xhigh"))
    );

    // The resume set the run's model; then the retry's row is written.
    sqlx::query("UPDATE runs SET model = 'gpt-a', status = 'running' WHERE id = 'w'").execute(&db).await.unwrap();
    record_retry(&db, &closed.row_id, Some("gpt-a")).await.unwrap();
    let rows: Vec<(String, Option<String>, Option<String>, i64)> =
        sqlx::query_as("SELECT decided_by, requested_model, requested_effort, escalated FROM routing_decisions ORDER BY rowid")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(rows[0].3, 1, "the failed row is marked");
    assert_eq!(rows[1], ("escalation".into(), Some("gpt-a".into()), Some("xhigh".into()), 0));
    assert_eq!(retried(&db, "w").await, Some(Retried { from: "gpt-b/xhigh".into(), to: "gpt-a/xhigh".into() }));
}

fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let body = &src[src.find(from).unwrap()..];
    &body[..body.find(to).unwrap()]
}

/// The hook needs a running app, so the source is checked: a Codex worker
/// reads only the cached model list, and its tier reaches the resume.
#[test]
fn the_hook_reads_the_cached_list_and_never_skips_codex() {
    let own = include_str!("escalate.rs").replace("\r\n", "\n");
    let code = &own[..own.find("#[cfg(test)]").unwrap()];
    assert!(!code.contains("Skip::Codex"));
    assert!(!code.contains("engine != \"claude\""));
    let hook = section(code, "async fn retry_if_failed(", "\n}\n");
    for banned in ["Command::new", "discover_codex_models", "refresh_codex_models"] {
        assert!(!hook.contains(banned), "{banned}");
    }
    let at = |s: &str| hook.find(s).unwrap_or_else(|| panic!("missing {s}"));
    assert!(at("active_discovered_models(&db)") < at("decide_escalation(&facts)"));
    assert!(at("Decision::EscalateCodex(Step { model, effort }) => (model, Some(effort))") < at("resume_run_with("));
    assert!(at("model_override.clone(),\n        effort_override.clone(),") > at("resume_run_with("));
    assert!(at("return skipped(format!(\"resume_failed: {e}\")).await;\n    }\n    let retry_row") > at("resume_run_with("));
    assert!(hook.contains("Decision::Skip(skip) => return skipped(skip.as_str().into()).await,"));
}
