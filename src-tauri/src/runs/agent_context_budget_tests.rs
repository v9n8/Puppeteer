//! Byte budget for what goes into every request: the Claude system-prompt
//! append, the Codex developer instructions and the Conductor tool schemas.
//!
//! Each byte here is paid on every request of every session, so a change that
//! grows one of them has to raise the number in `agent_context_budget.json`,
//! where a reviewer sees it. The number is what the code measures when it is
//! committed; the test is red only when the measure is above it. The fourth
//! key, `puppeteer_mcp_tools_bytes`, is checked by
//! `sidecar-mcp/test-context-budget.mjs` and ignored here.

use serde_json::Value;

use crate::conductor::{conductor_framing, mcp_http, DEFAULT_MAX_WORKERS};
use crate::db::Db;
use crate::runs::{claude_prompt, prompt_blocks};

const BUDGET_PATH: &str = "src-tauri/src/runs/agent_context_budget.json";
const BUDGET: &str = include_str!("agent_context_budget.json");

/// One GitHub account in the shape `build_account_context` writes it, so the
/// measured append has an account block of a typical size.
const ACCOUNT_SAMPLE: &str = "This project is configured with pre-attached credentials managed by Puppeteer:\n\
- GitHub: account \"main\" (@author) on github.com\n\n\
Use gh / glab / git / aws / az / terraform as normal — the correct project account is already wired, \
you do NOT need to login or provide a token/credential. Some credential-touching \
commands are blocked by policy (e.g. `gh auth token`, `gh auth login`, `aws configure`, \
`az login`, `az account get-access-token`). \
This machine should not rely on global credentials for these tools; outside this wiring \
calls may fail (fail-closed).";

fn budget(key: &str) -> u64 {
    let json: Value = serde_json::from_str(BUDGET).expect("agent_context_budget.json is not valid JSON");
    json.get(key)
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .unwrap_or_else(|| panic!("{key}: missing or not a positive integer in {BUDGET_PATH}"))
}

/// Bytes as the model gets them: LF line endings (a Windows checkout may hold CRLF).
fn bytes(text: &str) -> usize {
    text.replace("\r\n", "\n").len()
}

fn assert_within(key: &str, measured: usize) {
    let budget = budget(key);
    assert!(
        measured as u64 <= budget,
        "{key}: measured {measured} B > budget {budget} B — lower the prompt or raise the number in {BUDGET_PATH}"
    );
}

async fn db() -> Db {
    let db = crate::commands::response_styles::tests::test_db().await;
    sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'claude', 'c')")
        .execute(&db)
        .await
        .unwrap();
    db
}

#[tokio::test]
async fn claude_append_stays_within_budget() {
    let db = db().await;
    let framing = conductor_framing(DEFAULT_MAX_WORKERS);
    let append = claude_prompt::compose_and_record(&db, "r1", Some(ACCOUNT_SAMPLE), Some(&framing), None)
        .await
        .expect("a conductor run has an append");
    assert_within("claude_append_bytes", bytes(&append));
}

#[tokio::test]
async fn codex_instructions_stay_within_budget() {
    let db = db().await;
    let framing = conductor_framing(DEFAULT_MAX_WORKERS);
    let env = prompt_blocks::codex_env(&db, "p1", "r1", true, Some(&framing), None).await;
    let text = env
        .iter()
        .find(|(k, _)| *k == prompt_blocks::CODEX_INSTRUCTIONS_ENV)
        .map(|(_, v)| v.as_str())
        .expect("a conductor run has developer instructions");
    assert_within("codex_instructions_bytes", bytes(text));
}

#[test]
fn conductor_tool_specs_stay_within_budget() {
    let specs = serde_json::to_string(&mcp_http::tool_specs()).unwrap();
    assert_within("conductor_tool_specs_bytes", bytes(&specs));
}

/// One GitHub line of `ACCOUNT_SAMPLE`; the template has `{}` there.
const ACCOUNT_SAMPLE_LINE: &str = "- GitHub: account \"main\" (@author) on github.com";

/// `ACCOUNT_SAMPLE` is a copy of the `build_account_context` template; any edit
/// of that template must turn this red, or the budget keeps measuring a stale copy.
#[test]
fn account_sample_matches_the_broker_template() {
    // Undo Rust's `\` line continuations so the template literal is on one line.
    let mut source = String::new();
    for line in include_str!("broker/token.rs").lines() {
        let line = if source.ends_with('\\') {
            source.pop();
            line.trim_start()
        } else {
            source.push('\n');
            line
        };
        source.push_str(line);
    }
    let (head, tail) = ACCOUNT_SAMPLE.split_once(ACCOUNT_SAMPLE_LINE).expect("sample has the account line");
    let escape = |s: &str| s.replace('\n', "\\n");
    let template = format!("\"{}{{}}{}\"", escape(head), escape(tail));
    assert!(
        source.contains(&template),
        "build_account_context in broker/token.rs no longer matches ACCOUNT_SAMPLE; update the sample"
    );
}

#[test]
fn budget_file_holds_every_key_as_a_positive_integer() {
    for key in ["claude_append_bytes", "codex_instructions_bytes", "conductor_tool_specs_bytes"] {
        budget(key);
    }
}

#[test]
fn a_measure_above_the_budget_names_the_key_the_numbers_and_the_file() {
    let budget = budget("claude_append_bytes");
    let message = std::panic::catch_unwind(|| assert_within("claude_append_bytes", budget as usize + 1))
        .expect_err("one byte over the budget must fail")
        .downcast::<String>()
        .expect("assert! with a format message panics with a String");
    let expected = format!(
        "claude_append_bytes: measured {} B > budget {budget} B — lower the prompt or raise the number in {BUDGET_PATH}",
        budget + 1
    );
    assert_eq!(*message, expected);
}
