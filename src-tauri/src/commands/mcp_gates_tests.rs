//! `builtin_gates` and the built-in server's env, kept out of `mcp.rs` (over the
//! file-size cap). The group names are what `sidecar-mcp/lib/feature-groups.mjs` reads.

use super::{builtin_gates, with_builtin_puppeteer, McpLaunch};
use std::collections::HashMap;

fn disabled_groups(pairs: &[(&str, &str)]) -> Vec<&'static str> {
    disabled_in(pairs, "default")
}

fn disabled_in(pairs: &[(&str, &str)], permission_mode: &str) -> Vec<&'static str> {
    let rows: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    builtin_gates(&crate::features::resolve(&rows), permission_mode).disabled_groups
}

fn launch() -> McpLaunch {
    McpLaunch {
        node_bin: "node".into(),
        launcher: "/App Support/puppeteer-mcp-launch.mjs".into(),
        broker_sock: "/tmp/b.sock".into(),
        project_id: "p1".into(),
        run_id: "r1".into(),
        proxy_url: None,
    }
}

/// The `puppeteer` entry of a run's MCP map built over `mcp`.
fn builtin(engine: &str, mcp: serde_json::Value, groups: &[&str]) -> serde_json::Value {
    // Any existing file stands in for the server script.
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let db = std::path::Path::new("/tmp/data.db");
    with_builtin_puppeteer(mcp, engine, &launch(), &script, db, "/tmp/p1", groups, r#"["s1"]"#)["puppeteer"].clone()
}

#[test]
fn session_history_follows_the_cross_session_search_switch() {
    // On by default: the past-session read tools stay.
    assert!(!disabled_groups(&[]).contains(&"session_history"));

    let off = disabled_groups(&[("feature.sessions.cross_session_search", "false")]);
    assert!(off.contains(&"session_history"));
    // Only that group moves: the rest match the fresh-install defaults.
    let mut expected = disabled_groups(&[]);
    expected.push("session_history");
    assert_eq!(off, expected);

    // The run's env carries it to the sidecar.
    let env = builtin("claude", serde_json::Value::Null, &off)["env"]["PUPPETEER_MCP_DISABLED_GROUPS"].as_str().unwrap().to_string();
    assert!(env.split(',').any(|g| g == "session_history"), "{env}");
}

#[test]
fn the_github_inbox_group_follows_the_pr_inbox_switch_and_stays_in_plan_mode() {
    // On by default, in every permission mode: the tools only read.
    for mode in ["default", "plan", "bypassPermissions"] {
        assert!(!disabled_in(&[], mode).contains(&"github_inbox"), "{mode}");
    }
    let off = disabled_groups(&[("feature.code_hosting.pr_inbox", "false")]);
    let mut expected = disabled_groups(&[]);
    expected.push("github_inbox");
    assert_eq!(off, expected);
    assert!(disabled_groups(&[("feature.code_hosting", "false")]).contains(&"github_inbox"));
    // Mentions off leaves the group: `mentions_list` says it is off instead.
    assert!(!disabled_in(&[("feature.code_hosting.mentions", "false")], "plan").contains(&"github_inbox"));
}

#[test]
fn the_builtin_puppeteer_server_reaches_the_broker_on_both_engines() {
    for engine in ["claude", "codex"] {
        let cfg = builtin(engine, serde_json::Value::Null, &[]);
        let env = &cfg["env"];
        assert_eq!(env["PUPPETEER_BROKER_SOCK"], "/tmp/b.sock", "{engine}");
        assert_eq!(env["PUPPETEER_PROJECT_ID"], "p1", "{engine}");
        assert_eq!(env["PUPPETEER_RUN_ID"], "r1", "{engine}");
        assert_eq!(env["PUPPETEER_DB_PATH"], "/tmp/data.db", "{engine}");
        assert_eq!(env["PUPPETEER_PROJECT_PATH"], "/tmp/p1", "{engine}");
        // The secret is never in the config, only named: Codex forwards it, Claude's servers inherit it.
        assert!(env.get(crate::runs::broker::run_secret::ENV).is_none(), "{engine}");
        let forwarded = match engine {
            "codex" => serde_json::json!([crate::runs::broker::run_secret::ENV, "PUPPETEER_SSH_CONFIG", "SSH_AUTH_SOCK"]),
            _ => serde_json::Value::Null,
        };
        assert_eq!(cfg["env_vars"], forwarded, "{engine}");
        // The ssh env is named only: no value in the config, even when set here.
        for name in ["PUPPETEER_SSH_CONFIG", "SSH_AUTH_SOCK"] {
            assert!(env.get(name).is_none(), "{engine}");
            let value = std::env::var(name).unwrap_or_default();
            assert!(value.is_empty() || !cfg.to_string().contains(&value), "{engine}: {name}");
        }
        // A user server named `puppeteer` is left as it is.
        let own = serde_json::json!({ "type": "stdio", "command": "x", "env": { "A": "b" } });
        assert_eq!(builtin(engine, serde_json::json!({ "puppeteer": own.clone() }), &[]), own, "{engine}");
    }
}

/// Only a Claude run, whose sidecar asks before each command on a protected
/// server, may see one: its built-in server gets the ids protected at spawn.
#[test]
fn the_protected_server_gate_is_set_for_claude_only() {
    let gate = crate::runs::server_protection::MCP_GATE_ENV;
    assert_eq!(builtin("claude", serde_json::Value::Null, &[])["env"][gate], r#"["s1"]"#);
    assert!(builtin("codex", serde_json::Value::Null, &[])["env"].get(gate).is_none());
    // A user server named `puppeteer` wins the name and never gets the gate.
    let user = serde_json::json!({ "puppeteer": { "type": "stdio", "command": "mine" } });
    assert!(builtin("claude", user, &[]).get("env").is_none());
}
