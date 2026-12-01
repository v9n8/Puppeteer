//! `builtin_gates` for the session-history switch, kept out of `mcp.rs` (over the
//! file-size cap). The group name is what `sidecar-mcp/lib/feature-groups.mjs` reads.

use super::{builtin_gates, with_builtin_puppeteer};
use std::collections::HashMap;

fn disabled_groups(pairs: &[(&str, &str)]) -> Vec<&'static str> {
    let rows: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    builtin_gates(&crate::features::resolve(&rows), "default").disabled_groups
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
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let map = with_builtin_puppeteer(
        serde_json::Value::Null,
        "claude",
        "node",
        &script,
        std::path::Path::new("/tmp/data.db"),
        "p1",
        "r1",
        "/tmp/p1",
        &off,
    );
    let env = map["puppeteer"]["env"]["PUPPETEER_MCP_DISABLED_GROUPS"].as_str().unwrap().to_string();
    assert!(env.split(',').any(|g| g == "session_history"), "{env}");
}
