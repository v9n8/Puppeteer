//! An MCP server Puppeteer does not manage, blocked in a run. The sidecars
//! lock a run down to the servers Puppeteer passed (`sidecar/mcp-guard.mjs`)
//! and report each block as `_puppeteer_mcp_blocked {server, source, reason}`:
//! reason `call` (a tool call was denied), `no_provenance` (denied because the
//! Claude CLI did not say where the tool's server came from — an older CLI,
//! which gets every MCP tool denied, Puppeteer's own included) or `loaded` (the
//! engine still started a server that was not passed; its tools stay denied).
//!
//! The drain logs it (`mcp_unmanaged_blocked`) and tells the session view on
//! `run:mcp_blocked:{run_id}`. Only these three fields go on: the server name is
//! untrusted text from another tool's config, so it is capped and stripped of
//! control characters, and nothing else of the message (no config, no input)
//! reaches the log or the webview.
//!
//! The servers Puppeteer meant to pass but left out at start (reason `skipped`,
//! source `puppeteer`) go on `run:mcp_skipped:{run_id}`, as one list per start:
//! a claude.ai connector whose run key another server has or whose profile's
//! last probe did not report it, a server the engine cannot take, a stdio server
//! whose command is not on this machine or whose package failed to install. Each
//! was logged where it was skipped; the session shows the names and why
//! (`skip_reason`, plus the command or package in `detail`) so a missing tool is
//! not silent. Each start's list replaces the one before (a later start may
//! pass a server the last one left out), so it carries a start number the view
//! keeps the newest of. The start sends it before the sidecar runs, so a session
//! whose listener attaches later (a conductor worker, a schedule, a Remote
//! start), or that is opened only after its run ended or the window reloaded,
//! would miss it: the last start's list is kept per run until the run is deleted
//! or the app quits, for [`list_run_mcp_skipped`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};

/// Longest server name or source kept, in characters.
const MAX_FIELD_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct McpBlocked {
    pub server: String,
    pub source: String,
    /// `call`, `no_provenance`, `loaded` or `skipped`.
    pub reason: &'static str,
    /// Why a `skipped` server was left out (one of the `SKIP_*` codes); absent on a block report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<&'static str>,
    /// The command (`command_missing`) or npm package (`install_failed`) it names; never args
    /// or env, which may carry tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Its stdio command is empty or not found on this machine.
pub const SKIP_COMMAND_MISSING: &str = "command_missing";
/// Its npm package failed to install in the background; retried at a later start.
pub const SKIP_INSTALL_FAILED: &str = "install_failed";
/// The run's engine cannot take this kind of server (Codex: SSE, claude.ai connectors).
pub const SKIP_ENGINE_UNSUPPORTED: &str = "engine_unsupported";
/// Another server of the run already has the connector's run key.
pub const SKIP_CONNECTOR_NAME_TAKEN: &str = "connector_name_taken";
/// The connector is not linked, could not be read, or its profile's last probe did not report it.
pub const SKIP_CONNECTOR_UNAVAILABLE: &str = "connector_unavailable";

/// A server left out of a run at start, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct McpSkip {
    pub server: String,
    /// One of the `SKIP_*` codes.
    pub reason: &'static str,
    pub detail: Option<String>,
}

impl McpSkip {
    pub fn new(server: impl Into<String>, reason: &'static str) -> Self {
        Self { server: server.into(), reason, detail: None }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// `text` without control characters (a newline would forge a log line),
/// cut to [`MAX_FIELD_CHARS`].
fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_FIELD_CHARS).collect()
}

/// The report a sidecar message carries. A missing source reads `unknown`;
/// any reason but `loaded` or `no_provenance` reads `call`.
pub fn parse(v: &Value) -> McpBlocked {
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(clean).filter(|s| !s.is_empty());
    McpBlocked {
        server: text("server").unwrap_or_else(|| "unknown".to_string()),
        source: text("source").unwrap_or_else(|| "unknown".to_string()),
        reason: match v.get("reason").and_then(Value::as_str) {
            Some("loaded") => "loaded",
            Some("no_provenance") => "no_provenance",
            _ => "call",
        },
        skip_reason: None,
        detail: None,
    }
}

/// The reports for the servers left out of a run at start (`skipped` of
/// `resolve_run_mcp_servers`).
fn skipped_reports(servers: &[McpSkip]) -> Vec<McpBlocked> {
    servers
        .iter()
        .map(|skip| McpBlocked {
            server: clean(&skip.server),
            source: "puppeteer".to_string(),
            reason: "skipped",
            skip_reason: Some(skip.reason),
            detail: skip.detail.as_deref().map(clean),
        })
        .collect()
}

/// The servers one start of a run left out. `start` grows with every start in
/// this app, so the view keeps the newest list whichever way it got it; 0 = no
/// start known.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct McpSkipped {
    pub start: u64,
    pub servers: Vec<McpBlocked>,
}

/// Start numbers begin at the app's start time (milliseconds since the epoch
/// × 1000), not at 1, so a view that outlives an app restart (a Remote page)
/// still sees the new process's lists as newer than the ones it kept. Below
/// 2^53, so the webview reads them exactly.
static STARTS: LazyLock<AtomicU64> = LazyLock::new(|| {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    AtomicU64::new(millis.saturating_mul(1000))
});

/// The servers each run's last start left out, by run.
static SKIPPED: LazyLock<Mutex<HashMap<String, McpSkipped>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Keep `reports` as `run_id`'s left-out servers, replacing an earlier start's.
/// An empty list is kept only over an earlier one (so a late reader learns the
/// old list is gone); a run that never left anything out takes no room.
fn remember_skipped(run_id: &str, reports: Vec<McpBlocked>) -> McpSkipped {
    let skipped = McpSkipped { start: STARTS.fetch_add(1, Ordering::Relaxed) + 1, servers: reports };
    let mut map = SKIPPED.lock().unwrap_or_else(|e| e.into_inner());
    if !skipped.servers.is_empty() || map.contains_key(run_id) {
        map.insert(run_id.to_string(), skipped.clone());
    }
    skipped
}

/// The servers `run_id`'s last start left out (none once the run is deleted).
fn skipped_of(run_id: &str) -> McpSkipped {
    SKIPPED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(run_id)
        .cloned()
        .unwrap_or(McpSkipped { start: 0, servers: Vec::new() })
}

/// Drop `run_id`'s list: the run is deleted.
pub fn forget_skipped(run_id: &str) {
    SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// Tell the session view which servers were left out of the run at start.
/// Each was already logged where it was skipped.
pub fn on_skipped(app: &AppHandle, run_id: &str, servers: &[McpSkip]) {
    let skipped = remember_skipped(run_id, skipped_reports(servers));
    let _ = app.emit(&format!("run:mcp_skipped:{run_id}"), &skipped);
}

/// The servers a run's last start left out, for a session view that attached
/// after the start sent them. Names and reasons, like the event.
#[tauri::command]
pub async fn list_run_mcp_skipped(run_id: String) -> Result<McpSkipped, String> {
    Ok(skipped_of(&run_id))
}

/// Log the block and tell the session view.
pub fn on_blocked(app: &AppHandle, run_id: &str, v: &Value) {
    let blocked = parse(v);
    tracing::warn!(
        event = "mcp_unmanaged_blocked",
        run_id = %run_id,
        server = %blocked.server,
        source = %blocked.source,
        reason = blocked.reason,
    );
    let _ = app.emit(&format!("run:mcp_blocked:{run_id}"), &blocked);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_only_server_source_and_reason() {
        let v = json!({
            "type": "_puppeteer_mcp_blocked",
            "server": "claude_ai_Slack",
            "source": "claudeai",
            "reason": "call",
            "tool_input": { "token": "secret-value" },
            "config": { "headers": { "Authorization": "Bearer x" } },
        });
        let out = serde_json::to_value(parse(&v)).unwrap();
        assert_eq!(out, json!({ "server": "claude_ai_Slack", "source": "claudeai", "reason": "call" }));
    }

    #[test]
    fn caps_the_name_and_strips_control_characters() {
        let long = "x".repeat(500);
        let blocked = parse(&json!({ "server": long, "source": "user\nevent=forged", "reason": "loaded" }));
        assert_eq!(blocked.server.chars().count(), MAX_FIELD_CHARS);
        assert_eq!(blocked.source, "userevent=forged");
        assert_eq!(blocked.reason, "loaded");
        // Multi-byte names are cut on a character, not a byte.
        let wide = parse(&json!({ "server": "é".repeat(300) }));
        assert_eq!(wide.server.chars().count(), MAX_FIELD_CHARS);
    }

    #[test]
    fn a_skipped_server_is_reported_by_name_only() {
        let reports = skipped_reports(&[
            McpSkip::new("claude_ai_Slack-global", SKIP_CONNECTOR_UNAVAILABLE),
            McpSkip::new("bad\nname", SKIP_ENGINE_UNSUPPORTED),
        ]);
        let out = serde_json::to_value(&reports).unwrap();
        assert_eq!(
            out,
            json!([
                { "server": "claude_ai_Slack-global", "source": "puppeteer", "reason": "skipped", "skip_reason": "connector_unavailable" },
                { "server": "badname", "source": "puppeteer", "reason": "skipped", "skip_reason": "engine_unsupported" },
            ])
        );
        // A sidecar cannot claim `skipped`: only the start reports it.
        assert_eq!(parse(&json!({ "server": "x", "reason": "skipped" })).reason, "call");
    }

    #[test]
    fn a_later_listener_reads_the_last_starts_skipped_servers_until_the_run_is_deleted() {
        let run = "run-skipped-kept";
        assert_eq!(skipped_of(run).start, 0);
        // A start that leaves nothing out, with nothing before it, keeps nothing.
        remember_skipped(run, Vec::new());
        assert_eq!(skipped_of(run).start, 0);
        let first = remember_skipped(run, skipped_reports(&[McpSkip::new("claude_ai_Slack-global", SKIP_CONNECTOR_UNAVAILABLE)]));
        let out = serde_json::to_value(skipped_of(run)).unwrap();
        assert_eq!(
            out,
            json!({ "start": first.start, "servers": [{ "server": "claude_ai_Slack-global", "source": "puppeteer", "reason": "skipped", "skip_reason": "connector_unavailable" }] })
        );
        // A resume that leaves nothing out replaces the list, under a newer start.
        let second = remember_skipped(run, Vec::new());
        assert!(second.start > first.start);
        assert_eq!(skipped_of(run), second);
        assert!(skipped_of(run).servers.is_empty());
        forget_skipped(run);
        assert_eq!(skipped_of(run).start, 0);
    }

    #[test]
    fn start_numbers_follow_the_clock_across_app_restarts() {
        let an_hour_ago = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            - 3_600_000;
        let skipped = remember_skipped("run-start-clock", Vec::new());
        // A counter that began at 1 in each process would be far below this.
        assert!(skipped.start > an_hour_ago * 1000);
        assert!(skipped.start < 1 << 53);
    }

    #[test]
    fn the_skipped_list_outlives_the_sidecar_and_goes_with_the_run() {
        // A run that ends before its view attaches still shows what it left out.
        assert!(!concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).contains("forget_skipped"));
        let runs = include_str!("../commands/runs/trash_ops.rs").replace("\r\n", "\n");
        let delete = &runs[runs.find("async fn delete_single_run(").unwrap()..];
        let delete = &delete[..delete.find("\n}\n").unwrap()];
        assert!(delete.contains("crate::runs::mcp_blocked::forget_skipped(run_id);"));
    }

    #[test]
    fn the_skipped_servers_command_is_registered() {
        let lib = include_str!("../handlers.rs");
        assert!(lib.contains("runs::mcp_blocked::list_run_mcp_skipped,"));
    }

    #[test]
    fn a_call_denied_for_missing_provenance_keeps_its_reason() {
        let blocked = parse(&json!({ "server": "pms", "source": "unknown", "reason": "no_provenance" }));
        assert_eq!(blocked, McpBlocked { server: "pms".into(), source: "unknown".into(), reason: "no_provenance", skip_reason: None, detail: None });
    }

    #[test]
    fn fills_missing_fields() {
        let blocked = parse(&json!({ "reason": "something-else", "server": 7 }));
        assert_eq!(blocked, McpBlocked { server: "unknown".into(), source: "unknown".into(), reason: "call", skip_reason: None, detail: None });
    }

    #[test]
    fn a_skipped_server_carries_its_skip_reason() {
        let reports = skipped_reports(&[
            McpSkip::new("jira", SKIP_COMMAND_MISSING).detail("jira-mcp\nevent=forged"),
            McpSkip::new("pw", SKIP_INSTALL_FAILED).detail("@playwright/mcp@latest"),
            McpSkip::new("empty", SKIP_COMMAND_MISSING),
        ]);
        let out = serde_json::to_value(&reports).unwrap();
        assert_eq!(
            out,
            json!([
                { "server": "jira", "source": "puppeteer", "reason": "skipped", "skip_reason": "command_missing", "detail": "jira-mcpevent=forged" },
                { "server": "pw", "source": "puppeteer", "reason": "skipped", "skip_reason": "install_failed", "detail": "@playwright/mcp@latest" },
                { "server": "empty", "source": "puppeteer", "reason": "skipped", "skip_reason": "command_missing" },
            ])
        );
        // A block report keeps exactly its three fields.
        let block = serde_json::to_value(parse(&json!({ "server": "x", "source": "user", "reason": "loaded" }))).unwrap();
        assert_eq!(block, json!({ "server": "x", "source": "user", "reason": "loaded" }));
    }
}
