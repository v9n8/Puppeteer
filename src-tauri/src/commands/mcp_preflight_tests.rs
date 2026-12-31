use super::*;
use crate::commands::mcp::{resolve_run_mcp_servers, McpLaunch};
use crate::runs::bin_locations::path_exts;

fn present_in(files: &[PathBuf]) -> impl Fn(&Path) -> bool + '_ {
    move |p| files.iter().any(|f| f == p)
}

fn no_failure(_: &str, _: &[String]) -> Option<String> {
    None
}

async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('ok', 'alpha', 'stdio', 'alpha-mcp', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('gone', 'jira', 'stdio', 'jira-mcp', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('empty', 'blank', 'stdio', '', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, args, enabled, created_at) VALUES ('pw', 'playwright', 'stdio', 'npx', '[\"-y\",\"@playwright/mcp@latest\"]', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, url, enabled, created_at) VALUES ('web', 'docs', 'http', 'https://x', 1, 'c')",
        "INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at, deleted_at) VALUES ('trashed', 'old', 'stdio', 'old-mcp', 1, 'c', 'd')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

fn launch() -> McpLaunch {
    McpLaunch {
        node_bin: "/opt/node".into(),
        launcher: "/l.mjs".into(),
        broker_sock: "/tmp/b.sock".into(),
        project_id: "p1".into(),
        run_id: "r1".into(),
        proxy_url: None,
    }
}

#[tokio::test]
async fn an_empty_or_missing_command_is_skipped_and_the_rest_kept() {
    let db = test_db().await;
    let ids: HashSet<String> = ["ok", "gone", "empty", "web", "trashed"].iter().map(|s| s.to_string()).collect();
    let present = |c: &str| c == "alpha-mcp" || c == "old-mcp";
    let (kept, skips) = runnable_with(&db, &ids, &present, &no_failure).await;
    let want: HashSet<String> = ["ok", "web", "trashed"].iter().map(|s| s.to_string()).collect();
    assert_eq!(kept, want, "a trashed row is not judged here; the resolve leaves it out");
    assert_eq!(
        skips,
        vec![
            McpSkip::new("blank", SKIP_COMMAND_MISSING),
            McpSkip::new("jira", SKIP_COMMAND_MISSING).detail("jira-mcp"),
        ]
    );
    // The session still gets the others, Claude and Codex alike.
    for engine in ["claude", "codex"] {
        let (map, _) = resolve_run_mcp_servers(&db, &kept, engine, &launch(), None).await;
        assert!(map.get("alpha").is_some() && map.get("docs").is_some(), "{engine}: {map}");
        assert!(map.get("jira").is_none() && map.get("blank").is_none(), "{engine}: {map}");
        // The run's ssh env is for the built-in server only, never a third-party one.
        assert!(!map.to_string().contains("SSH_"), "{engine}: {map}");
    }
}

#[tokio::test]
async fn a_failed_install_skips_with_install_failed() {
    let db = test_db().await;
    let ids: HashSet<String> = ["ok", "pw"].iter().map(|s| s.to_string()).collect();
    let present = |_: &str| true;
    let failed = |c: &str, args: &[String]| (c == "npx").then(|| args.last().cloned()).flatten();
    let (kept, skips) = runnable_with(&db, &ids, &present, &failed).await;
    assert_eq!(kept, ["ok".to_string()].into());
    assert_eq!(skips, vec![McpSkip::new("playwright", SKIP_INSTALL_FAILED).detail("@playwright/mcp@latest")]);
}

#[test]
fn finds_a_cmd_shim_through_pathext_on_windows() {
    let dir = PathBuf::from(r"C:\Users\u\AppData\Roaming\npm");
    let files = [dir.join("jira-mcp.cmd")];
    let exts = path_exts(Os::Windows, Some(".COM;.EXE;.BAT;.CMD"));
    let dirs = [PathBuf::from(r"C:\Windows\System32"), dir.clone()];
    assert!(command_present("jira-mcp", Os::Windows, &dirs, &exts, &present_in(&files)));
    assert!(command_present("jira-mcp.cmd", Os::Windows, &dirs, &exts, &present_in(&files)), "named with its extension");
    assert!(!command_present("other-mcp", Os::Windows, &dirs, &exts, &present_in(&files)));
    // An absolute path with backslashes, found through PATHEXT too.
    let abs = r"C:\tools\srv";
    let abs_files = [PathBuf::from(format!("{abs}.exe"))];
    assert!(command_present(abs, Os::Windows, &[], &exts, &present_in(&abs_files)));
}

#[test]
fn finds_a_bare_name_on_linux_path_and_install_dirs() {
    let exts = path_exts(Os::Linux, None);
    let path_dir = PathBuf::from("/usr/bin");
    let install_dir = PathBuf::from("/home/u/.local/bin");
    let files = [install_dir.join("uvx"), PathBuf::from("/opt/srv/run")];
    let dirs = [path_dir, install_dir];
    assert!(command_present("uvx", Os::Linux, &dirs, &exts, &present_in(&files)));
    assert!(!command_present("uvx.cmd", Os::Linux, &dirs, &exts, &present_in(&files)));
    assert!(command_present("/opt/srv/run", Os::Linux, &dirs, &exts, &present_in(&files)));
    assert!(!command_present("/opt/srv/gone", Os::Linux, &dirs, &exts, &present_in(&files)));
    assert!(!command_present("   ", Os::Linux, &dirs, &exts, &present_in(&files)));
}

#[test]
fn a_relative_path_command_is_not_judged() {
    let none = |_: &Path| false;
    assert!(command_present("./bin/server", Os::Linux, &[], &[String::new()], &none));
    assert!(command_present(r"tools\server", Os::Windows, &[], &[String::new()], &none));
}

#[test]
fn npx_counts_when_npx_is_found() {
    let npx_only = |c: &str| c == "npx";
    let server = |command: &str| McpServer {
        id: "s".into(),
        name: "fs".into(),
        description: String::new(),
        transport: "stdio".into(),
        command: Some(command.into()),
        args: vec!["-y".into(), "not-installed-anywhere".into()],
        url: None,
        env_keys: vec![],
        header_keys: vec![],
        enabled: true,
        created_at: "c".into(),
        proposal: Default::default(),
        connector_access: None,
    };
    assert!(preflight(&[server("npx")], &npx_only, &no_failure).is_empty(), "only the command is checked");
    assert_eq!(preflight(&[server("uvx")], &npx_only, &no_failure).len(), 1);
}

#[test]
fn the_lookup_is_cached_for_60_seconds() {
    let mut map = HashMap::new();
    let t0 = Instant::now();
    let calls = std::cell::Cell::new(0);
    let probe = |found: bool| {
        calls.set(calls.get() + 1);
        found
    };
    assert!(!cached(&mut map, "jira-mcp", t0, LOOKUP_TTL, || probe(false)));
    assert!(!cached(&mut map, "jira-mcp", t0 + Duration::from_secs(59), LOOKUP_TTL, || probe(true)));
    assert_eq!(calls.get(), 1, "kept within the TTL");
    assert!(cached(&mut map, "jira-mcp", t0 + Duration::from_secs(61), LOOKUP_TTL, || probe(true)));
    assert_eq!(calls.get(), 2, "looked up again after it");
}
