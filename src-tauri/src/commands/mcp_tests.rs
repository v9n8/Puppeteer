use super::{sh_quote, McpLaunch};
use super::stderr_reason;

fn launch() -> McpLaunch {
    McpLaunch {
        node_bin: "/opt/node".into(),
        launcher: "/App Support/puppeteer-mcp-launch.mjs".into(),
        broker_sock: "/tmp/b.sock".into(),
        project_id: "p1".into(),
        run_id: "r1".into(),
        proxy_url: None,
    }
}

#[test]
fn a_stdio_server_with_secret_env_gets_it_from_the_launcher() {
    let cfg = launch().stdio_with_secret_env("srv-1");
    assert_eq!(cfg["command"], "/opt/node");
    // No `-- <command>` tail: the app runs the server's saved command.
    assert_eq!(cfg["args"], serde_json::json!(["/App Support/puppeteer-mcp-launch.mjs", "env", "srv-1"]));
    // Only the broker coordinates — no secret.
    assert_eq!(
        cfg["env"],
        serde_json::json!({ "PUPPETEER_BROKER_SOCK": "/tmp/b.sock", "PUPPETEER_PROJECT_ID": "p1", "PUPPETEER_RUN_ID": "r1" })
    );
}

#[test]
fn sh_quote_escapes_single_quotes() {
    assert_eq!(sh_quote("it's"), "'it'\\''s'");
}

fn lines(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn stderr_reason_condenses_structured_fatal_over_wrapper_trace() {
    let input = lines(&[
        r#"{"level":"fatal","message":"Authentication failed - check your Slack tokens","error":"invalid_auth"}"#,
        "node:child_process:954",
        "Error: Command failed: slack-mcp-server --transport stdio",
    ]);
    assert_eq!(
        stderr_reason(&input).as_deref(),
        Some("Authentication failed - check your Slack tokens (invalid_auth)")
    );
}

#[test]
fn stderr_reason_falls_back_to_last_line() {
    let input = lines(&["starting", "", "missing DATABASE_URI", "  "]);
    assert_eq!(stderr_reason(&input).as_deref(), Some("missing DATABASE_URI"));
}

#[test]
fn stderr_reason_none_when_empty() {
    assert_eq!(stderr_reason(&lines(&["", "  "])), None);
}

#[tokio::test]
async fn builtin_switches_combine_app_wide_and_per_project() {
    use super::{builtin_mcp_enabled, set_project_builtin_mcp};
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for id in ["p1", "p2"] {
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
            .bind(id)
            .bind(id)
            .bind(format!("/tmp/{id}"))
            .execute(&db)
            .await
            .unwrap();
    }

    // Puppeteer is on by default everywhere; Google waits to be switched on.
    assert!(builtin_mcp_enabled(&db, "puppeteer", "p1").await);
    assert!(!builtin_mcp_enabled(&db, "google", "p1").await);
    crate::commands::settings::set_setting(&db, "mcp_builtin_google_enabled", "true")
        .await
        .unwrap();
    assert!(builtin_mcp_enabled(&db, "google", "p1").await);

    // Off for p1 only, idempotently.
    set_project_builtin_mcp(&db, "p1", "puppeteer", false).await.unwrap();
    set_project_builtin_mcp(&db, "p1", "puppeteer", false).await.unwrap();
    assert!(!builtin_mcp_enabled(&db, "puppeteer", "p1").await);
    assert!(builtin_mcp_enabled(&db, "puppeteer", "p2").await);
    assert!(builtin_mcp_enabled(&db, "google", "p1").await);

    // Off app-wide wins over a project that is on.
    crate::commands::settings::set_setting(&db, "mcp_builtin_puppeteer_enabled", "false")
        .await
        .unwrap();
    assert!(!builtin_mcp_enabled(&db, "puppeteer", "p2").await);

    crate::commands::settings::set_setting(&db, "mcp_builtin_puppeteer_enabled", "true")
        .await
        .unwrap();
    set_project_builtin_mcp(&db, "p1", "puppeteer", true).await.unwrap();
    assert!(builtin_mcp_enabled(&db, "puppeteer", "p1").await);

    // Only the known built-ins can be switched.
    assert!(set_project_builtin_mcp(&db, "p1", "github", false).await.is_err());
}

fn gates(pairs: &[(&str, &str)]) -> crate::commands::mcp_tool_groups::BuiltinGates {
    let rows = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    super::builtin_gates(&crate::features::resolve(&rows), "default")
}

#[test]
fn builtin_gates_follow_the_feature_tree() {
    // Fresh install: notes on; slack (+ discord, telegram), vps, aws, azure, schedules, dev servers
    // and the Google account off.
    let g = gates(&[]);
    assert!(g.puppeteer && !g.google);
    let fresh = ["slack", "discord_threads", "telegram_threads", "vps", "aws", "azure", "schedules", "dev_servers"];
    assert_eq!(g.disabled_groups, fresh);

    let all_on = [
        ("feature.integrations.google", "true"),
        ("feature.integrations.slack", "true"),
        ("feature.integrations.discord", "true"),
        ("feature.integrations.telegram", "true"),
        ("feature.infra_access.vps", "true"),
        ("feature.infra_access.aws", "true"),
        ("feature.infra_access.azure", "true"),
        ("feature.orchestration.schedules", "true"),
        ("feature.orchestration.dev_servers", "true"),
    ];
    let g = gates(&all_on);
    assert!(g.puppeteer && g.google);
    assert!(g.disabled_groups.is_empty());

    // A module off hides its props' groups and keeps the others.
    let mut rows = all_on.to_vec();
    rows.push(("feature.productivity", "false"));
    assert_eq!(gates(&rows).disabled_groups, ["notes"]);

    let mut rows = all_on.to_vec();
    rows.push(("feature.integrations", "false"));
    let g = gates(&rows);
    assert!(!g.google);
    assert_eq!(g.disabled_groups, ["slack", "discord_threads", "telegram_threads"]);

    // Thread tools serve all three sources: one on keeps them (DV-91).
    let g = gates(&[("feature.integrations.telegram", "true")]).disabled_groups;
    assert!(g.contains(&"slack") && g.contains(&"discord_threads") && !g.contains(&"telegram_threads"));

    // The puppeteer prop reads the MCP page's legacy switch.
    let mut rows = all_on.to_vec();
    rows.push(("mcp_builtin_puppeteer_enabled", "false"));
    let g = gates(&rows);
    assert!(!g.puppeteer && g.google);
}

#[test]
fn builtin_gates_on_an_unreadable_tree_give_nothing() {
    let g = super::builtin_gates(&[], "default");
    assert!(!g.puppeteer && !g.google);
    assert_eq!(
        g.disabled_groups,
        [
            "notes", "slack", "discord_threads", "telegram_threads", "vps", "aws", "azure", "schedules",
            "dev_servers", "code_index", "session_history", "github_inbox"
        ]
    );
}

#[test]
fn plan_mode_hides_the_dev_server_tools_only() {
    let rows = [("feature.orchestration.dev_servers", "true"), ("feature.integrations.slack", "true")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let tree = crate::features::resolve(&rows);
    let default = super::builtin_gates(&tree, "default").disabled_groups;
    assert!(!default.contains(&"dev_servers"));
    assert_eq!(super::builtin_gates(&tree, "bypassPermissions").disabled_groups, default);
    // The other groups still follow their switches alone.
    let mut plan = default.clone();
    plan.push("dev_servers");
    assert_eq!(super::builtin_gates(&tree, "plan").disabled_groups, plan);
}

#[test]
fn builtin_puppeteer_carries_the_disabled_groups() {
    // Any existing file stands in for the server script.
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let db = std::path::Path::new("/tmp/data.db");
    let env = |groups: &[&str]| {
        let map = super::with_builtin_puppeteer(serde_json::Value::Null, "claude", &launch(), &script, db, "/tmp/p1", groups);
        map["puppeteer"]["env"].clone()
    };
    assert_eq!(env(&["notes", "vps"])["PUPPETEER_MCP_DISABLED_GROUPS"], "notes,vps");
    assert_eq!(env(&[])["PUPPETEER_MCP_DISABLED_GROUPS"], "");
    assert_eq!(env(&[])["PUPPETEER_RUN_ID"], "r1", "the session tools' caller, also under Codex");
}

#[test]
fn builtin_puppeteer_tools_are_deferred_on_claude_only() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let db = std::path::Path::new("/tmp/data.db");
    let build = |engine: &str, mcp: serde_json::Value| {
        super::with_builtin_puppeteer(mcp, engine, &launch(), &script, db, "/tmp/p1", &[])
    };
    assert_eq!(build("claude", serde_json::Value::Null)["puppeteer"]["alwaysLoad"], false);
    assert!(build("codex", serde_json::Value::Null)["puppeteer"].get("alwaysLoad").is_none());
    // A user server named `puppeteer` wins and keeps its own config.
    let own = serde_json::json!({ "type": "stdio", "command": "x" });
    let user = serde_json::json!({ "puppeteer": own.clone() });
    assert_eq!(build("claude", user)["puppeteer"], own);
}

#[test]
fn defer_builtin_tools_touches_claude_only() {
    // `with_builtin_google` needs the Keychain, so its helper is checked here.
    let mut claude = serde_json::json!({ "type": "stdio", "command": "node" });
    super::defer_builtin_tools(&mut claude, "claude");
    assert_eq!(claude["alwaysLoad"], false);
    let mut codex = serde_json::json!({ "type": "stdio", "command": "node" });
    super::defer_builtin_tools(&mut codex, "codex");
    assert!(codex.get("alwaysLoad").is_none(), "no unknown key in Codex's mcp_servers");
}

#[test]
fn builtin_google_gets_the_project_path() {
    // Codex starts stdio servers with a minimal env, so the server's file
    // tools only find the project root if it is set here.
    let accounts = vec![serde_json::json!({ "label": "work", "email": "a@b.c", "default": true })];
    let env = super::google_server_env(&launch(), accounts, "/Users/me/proj");
    assert_eq!(env["PUPPETEER_PROJECT_PATH"], "/Users/me/proj");
    assert_eq!(env["PUPPETEER_BROKER_SOCK"], "/tmp/b.sock");
    assert_eq!(
        env["GOOGLE_ACCOUNTS"],
        r#"[{"default":true,"email":"a@b.c","label":"work"}]"#
    );
}
