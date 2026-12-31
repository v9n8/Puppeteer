use super::*;
use crate::db::test_support::memory_db;
use crate::runs::ssh_access::build_project_ssh_context;

/// `memory_db` with the VPS switch on and `(id, label, host, protected, linked to p1, trashed)`.
async fn db_with(servers: &[(&str, &str, &str, bool, bool, bool)]) -> Db {
    let db = memory_db().await;
    for key in ["feature.infra_access", "feature.infra_access.vps"] {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, 'true')").bind(key).execute(&db).await.unwrap();
    }
    for &(id, label, host, protected, linked, trashed) in servers {
        sqlx::query(
            "INSERT INTO servers (id, label, host, port, username, auth_method, created_at, protected, deleted_at) \
             VALUES (?, ?, ?, 22, 'root', 'agent', 'c', ?, ?)",
        )
        .bind(id)
        .bind(label)
        .bind(host)
        .bind(protected)
        .bind(trashed.then_some("2026-12-25T00:00:00+00:00"))
        .execute(&db)
        .await
        .unwrap();
        if linked {
            sqlx::query("INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES ('p1', ?, 'production', 'c')")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
    }
    db
}

fn server(id: &str, label: &str, alias: Option<&str>, host: &str) -> ProtectedServer {
    ProtectedServer { id: id.into(), label: label.into(), alias: alias.map(str::to_string), host: host.into() }
}

/// The env as the spawn would see it, from a command that already carries a
/// value, and the MCP gate `apply` gives back from the same read.
async fn applied(db: &Db) -> (String, String) {
    let mut cmd = Command::new("x");
    cmd.env(ENV, "inherited");
    let gate = apply(db, "p1", &mut cmd).await;
    let (_, v) = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).expect("set");
    (v.expect("never removed").to_string_lossy().into_owned(), gate)
}

async fn env_of(db: &Db) -> String {
    applied(db).await.0
}

#[tokio::test]
async fn every_protected_server_is_listed_with_the_run_alias_when_linked() {
    let db = db_with(&[
        ("a", "Prod SG", "prod.example.com", true, true, false),
        ("b", "Other", "203.0.113.7", true, false, false),
        ("c", "Old", "old.example.com", true, true, true),
        ("d", "Web", "web.example.com", false, true, false),
    ])
    .await;
    let list = load(&db, "p1").await.unwrap();
    assert_eq!(
        list,
        [
            server("c", "Old", None, "old.example.com"),
            server("b", "Other", None, "203.0.113.7"),
            server("a", "Prod SG", Some("prod-sg"), "prod.example.com"),
        ],
        "not linked or in the Trash: still a real machine, but no alias"
    );
    let env: serde_json::Value = serde_json::from_str(&env_of(&db).await).unwrap();
    for entry in env.as_array().unwrap() {
        let mut keys: Vec<&str> = entry.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["alias", "host", "id", "label"], "nothing else, nothing secret");
    }
    assert_eq!(env[2]["alias"], "prod-sg");
}

/// Two linked servers with one label: the alias in the list is the one the
/// run's ssh config gives that server.
#[tokio::test]
async fn equal_labels_get_the_alias_of_the_run_config() {
    for (first, second) in [("s1", "s2"), ("s2", "s1")] {
        let db = db_with(&[
            (first, "Prod", "first.example.com", false, true, false),
            (second, "Prod", "second.example.com", true, true, false),
        ])
        .await;
        let alias = load(&db, "p1").await.unwrap()[0].alias.clone().unwrap();
        let context = build_project_ssh_context(&db, "p1", ProtectedServers::Include).await;
        assert!(context.contains(&format!("- `{alias}` (host `second.example.com`")), "{alias}: {context}");
    }
}

#[tokio::test]
async fn no_protected_server_is_an_empty_list_and_a_failed_read_is_unavailable() {
    let db = db_with(&[("d", "Web", "web.example.com", false, true, false)]).await;
    assert_eq!(applied(&db).await, ("[]".to_string(), "[]".to_string()));
    assert_eq!(gate_value(&db).await, "[]");
    sqlx::query("DROP TABLE project_servers").execute(&db).await.unwrap();
    assert_eq!(env_of(&db).await, "[]", "the links are read only when a server is protected");
    sqlx::query("UPDATE servers SET protected = 1").execute(&db).await.unwrap();
    assert_eq!(applied(&db).await, (UNAVAILABLE.to_string(), UNAVAILABLE.to_string()), "one read: both fail closed");
    sqlx::query("ALTER TABLE servers RENAME TO servers_gone").execute(&db).await.unwrap();
    assert_eq!(env_of(&db).await, UNAVAILABLE);
    assert_eq!(gate_value(&db).await, UNAVAILABLE);
}

#[tokio::test]
async fn the_gate_lists_the_protected_ids_sorted() {
    let db = db_with(&[
        ("z", "Z", "z.example.com", true, true, false),
        ("a", "A", "a.example.com", true, false, true),
        ("m", "M", "m.example.com", false, true, false),
    ])
    .await;
    assert_eq!(gate_value(&db).await, r#"["a","z"]"#);
    assert_eq!(applied(&db).await.1, r#"["a","z"]"#, "the spawn's gate names what its list names");
}

#[test]
fn only_claude_includes_protected_servers() {
    assert_eq!(ProtectedServers::for_engine("claude"), ProtectedServers::Include);
    for engine in ["codex", "", "gpt", "Claude"] {
        assert_eq!(ProtectedServers::for_engine(engine), ProtectedServers::Exclude, "{engine:?}");
    }
}

#[tokio::test]
async fn a_run_that_does_not_ask_gets_no_protected_server() {
    let db = db_with(&[
        ("a", "Prod SG", "prod.example.com", true, true, false),
        ("b", "Web", "web.example.com", false, true, false),
    ])
    .await;
    let include = build_project_ssh_context(&db, "p1", ProtectedServers::Include).await;
    assert!(include.contains("`prod-sg`") && include.contains("`web`"), "{include}");
    let exclude = build_project_ssh_context(&db, "p1", ProtectedServers::Exclude).await;
    assert!(!exclude.contains("prod") && exclude.contains("`web`"), "{exclude}");
    let account = crate::runs::broker::token::build_account_context(&db, "p1", None, ProtectedServers::Exclude).await;
    assert!(!account.unwrap_or_default().contains("prod.example.com"));

    sqlx::query("UPDATE servers SET protected = 1").execute(&db).await.unwrap();
    assert_eq!(build_project_ssh_context(&db, "p1", ProtectedServers::Exclude).await, "");
}

#[test]
fn the_remote_allow_list_does_not_name_the_variables() {
    let remote = include_str!("../remote/commands.rs");
    assert!(!remote.contains(ENV) && !remote.contains("server_protection"));
}

fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let body = &src[src.find(from).unwrap_or_else(|| panic!("{from}"))..];
    &body[..body.find(to).unwrap_or_else(|| panic!("{to}"))]
}

/// The spawns need an AppHandle, so the source is checked: start, resume and the
/// warm probe each give the Claude sidecar the list once, right after the user's
/// hooks; the Codex paths never; every broker wiring and prompt picks by engine.
#[test]
fn the_list_and_the_exclusion_are_wired_by_engine() {
    let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
    let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
    let call = "crate::runs::server_protection::apply(";
    for (src, from, hooks, line) in [
        (
            &start,
            "pub(crate) async fn start_run_inner(",
            "crate::runs::user_hooks::apply(db, &mut cmd).await;\n",
            "let protected_gate = crate::runs::server_protection::apply(db, &project_id, &mut cmd).await;",
        ),
        (
            &resume,
            "pub(crate) async fn resume_run_with(",
            "crate::runs::user_hooks::apply(db.inner(), &mut cmd).await;\n",
            "crate::runs::server_protection::apply(db.inner(), &project_id, &mut cmd).await;",
        ),
    ] {
        let body = section(src, from, "\n}\n");
        assert_eq!(body.matches(call).count(), 1, "{from}: once");
        let after = &body[body.find(hooks).unwrap() + hooks.len()..];
        let next = after.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("//"));
        assert_eq!(next, Some(line), "{from}: right after the user hooks");
    }
    // The MCP gate never names a server the hook's list lacks: a Claude start
    // takes it from the list's own read; a resume reads it before the list.
    let start_body = section(&start, "pub(crate) async fn start_run_inner(", "\n}\n");
    let claude_mcp = start_body.find("assemble_run_mcp(\n                &app,\n                &db_pool,\n                \"claude\",").expect("claude start mcp");
    assert!(start_body.find(call).unwrap() < claude_mcp);
    assert!(section(&start_body[claude_mcp..], "assemble_run_mcp(", ".await?;").contains("Some(&protected_gate),"));
    let resume_body = section(&resume, "pub(crate) async fn resume_run_with(", "\n}\n");
    let resume_mcp = resume_body.find("assemble_run_mcp(\n            &app,\n            db.inner(),\n            \"claude\",").expect("claude resume mcp");
    assert!(resume_mcp < resume_body.find(call).unwrap(), "resume: gate first");
    let probe = section(&resume, "async fn warm_spawn_env(", "\n}\n");
    assert!(probe.contains(&format!("{call}db, project_id, &mut probe).await;")), "the probe sets what the spawn sets");
    assert!(!include_str!("codex_turn_env.rs").contains("server_protection"), "never on the Codex path");
    assert!(crate::runs::warm_idle::SPAWN_ENV.contains(&ENV), "a parked process with another list is not adopted");

    let pick = "crate::runs::server_protection::ProtectedServers::for_engine(&engine),";
    assert_eq!(start.matches(pick).count(), 2, "Claude + Codex start");
    assert_eq!(resume.matches(pick).count(), 1, "resume, both engines");
    let wiring = include_str!("../commands/runs/start_wiring.rs").replace("\r\n", "\n");
    assert!(section(&wiring, "async fn wire_broker(", "\n}\n").contains("prepare_ssh_access(app, db, cmd, run_id, project_id, servers)"));
    let gate = section(&wiring, "pub(super) async fn assemble_run_mcp(", "\n}\n");
    assert!(gate.contains("ProtectedServers::for_engine(engine)") && gate.contains("&protected_gate,"));
    assert!(include_str!("prompt_blocks.rs").contains("Some(run_id), ProtectedServers::Exclude)"), "Codex prompt");
    assert!(include_str!("claude_prompt.rs").contains("Some(run_id), ProtectedServers::Include)"), "Claude resume prompt");
}
