use super::*;
use crate::runs::stdin_writer::SidecarInput;
use crate::runs::{RunHandles, TurnGate};
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Mutex;

fn home(id: &str) -> String {
    std::env::temp_dir().join(format!("puppeteer-au26-codex-{id}")).to_string_lossy().into_owned()
}

/// Project `p1` linked to Codex `c1` (the default); Codex `c1`, `c2`; Claude `k1`.
/// Codex run `r1` and Claude run `r2`, both never started.
async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for (id, default) in [("c1", 1), ("c2", 0)] {
        sqlx::query(
            "INSERT INTO codex_accounts (id, label, home_dir, email, auth_method, is_default, created_at)
             VALUES (?, ?, ?, ?, 'chatgpt', ?, 'c')",
        )
        .bind(id)
        .bind(format!("Codex {id}"))
        .bind(home(id))
        .bind(format!("{id}@x.dev"))
        .bind(default)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('k1', 'K', '/tmp/au26-k1', 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at, codex_account_id) VALUES ('p1', 'p', '/tmp/p1', 'c', 'c1')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at)
         VALUES ('r1', 'p1', 'session', 'fetched', 'codex', 'c'), ('r2', 'p1', 'session', 'fetched', 'claude', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    db
}

async fn column(db: &Db, col: &str, run: &str) -> Option<String> {
    sqlx::query_scalar(&format!("SELECT {col} FROM runs WHERE id = ?")).bind(run).fetch_one(db).await.unwrap()
}

fn reject(reason: &'static str, message: &str) -> AccountReject {
    AccountReject { reason, message: message.to_string() }
}

#[tokio::test]
async fn a_codex_pick_on_a_new_run_starts_it_on_that_home() {
    let db = db().await;
    let registry = crate::runs::new_registry();
    let out = apply(&db, &registry, "r1", None, Some("c2")).await;
    assert_eq!(out, Ok(Some(SwitchOutcome::Applied)));
    let row = column(&db, "codex_account_id", "r1").await;
    assert_eq!(row.as_deref(), Some("c2"));

    // The fresh start takes the run's own id over the project's and the default.
    let account = crate::commands::codex_accounts::resolve_runtime_account_with(&db, Some("p1"), row.as_deref(), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.id, "c2");
    let mut cmd = Command::new("codex");
    crate::runs::sidecar::apply_codex_home(&mut cmd, Some(account.home_dir.as_str()));
    let codex_home = cmd.as_std().get_envs().find(|(k, _)| *k == "CODEX_HOME").and_then(|(_, v)| v);
    assert_eq!(codex_home.and_then(|v| v.to_str()), Some(home("c2").as_str()));
}

#[tokio::test]
async fn switching_an_idle_live_codex_run_restarts_it() {
    let db = db().await;
    sqlx::query("UPDATE runs SET codex_account_id = 'c1', status = 'running' WHERE id = 'r1'")
        .execute(&db)
        .await
        .unwrap();
    // The live sidecar of `r1`, spawned on `c1` (`sleep` stands in for it).
    let mut child = Command::new("sleep").arg("30").stdin(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let registry = crate::runs::new_registry();
    registry.lock().await.insert(
        "r1".to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: input,
            session_id: Arc::new(Mutex::new(None)),
            log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: Some("c1".into()),
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );
    // Stands in for the drain: it ends the run once its entry is gone.
    let drain = {
        let (db, registry) = (db.clone(), registry.clone());
        tokio::spawn(async move {
            while registry.lock().await.contains_key("r1") {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&db).await.unwrap();
        })
    };
    let out = apply(&db, &registry, "r1", None, Some("c2")).await;
    assert_eq!(out, Ok(Some(SwitchOutcome::Restarted)));
    assert!(!registry.lock().await.contains_key("r1"), "the next message must resume");
    assert_eq!(column(&db, "codex_account_id", "r1").await.as_deref(), Some("c2"));
    drain.await.unwrap();
}

#[tokio::test]
async fn an_account_of_the_other_engine_is_refused_and_nothing_is_written() {
    let db = db().await;
    let registry = crate::runs::new_registry();
    let cases = [
        ("r1", None, Some("k1"), reject("codex_account_rejected", "Not a Codex account")),
        ("r2", Some("c2"), None, reject("claude_account_rejected", "Not a Claude account")),
        // Both ids: one side must fail, so neither may be written first.
        ("r2", Some("k1"), Some("c2"), reject("account_rejected", "One account per command")),
    ];
    for (run, claude, codex, want) in cases {
        assert_eq!(apply(&db, &registry, run, claude, codex).await, Err(want), "{run} {claude:?} {codex:?}");
        assert_eq!(column(&db, "codex_account_id", run).await, None);
        assert_eq!(column(&db, "claude_account_id", run).await, None);
    }
}

#[tokio::test]
async fn a_started_run_refuses_an_account_of_the_other_engine() {
    let db = db().await;
    let registry = crate::runs::new_registry();
    sqlx::query("UPDATE runs SET status = 'done'").execute(&db).await.unwrap();
    let cases = [
        ("r2", None, Some("c2"), reject("codex_account_rejected", "Only Codex runs can use Codex accounts")),
        ("r1", Some("k1"), None, reject("claude_account_rejected", "Only Claude runs can use Claude accounts")),
    ];
    for (run, claude, codex, want) in cases {
        assert_eq!(apply(&db, &registry, run, claude, codex).await, Err(want), "{run} {claude:?} {codex:?}");
        assert_eq!(column(&db, "codex_account_id", run).await, None);
        assert_eq!(column(&db, "claude_account_id", run).await, None);
    }
}

/// A new session switched to the other engine's model has not started yet: its
/// engine is set by the first message, which then starts on the account picked here.
#[tokio::test]
async fn a_new_run_keeps_an_account_of_the_engine_it_will_start_on() {
    let db = db().await;
    let registry = crate::runs::new_registry();
    assert_eq!(apply(&db, &registry, "r2", None, Some("c2")).await, Ok(Some(SwitchOutcome::Applied)));
    assert_eq!(column(&db, "codex_account_id", "r2").await.as_deref(), Some("c2"));
    assert_eq!(apply(&db, &registry, "r1", Some("k1"), None).await, Ok(Some(SwitchOutcome::Applied)));
    assert_eq!(column(&db, "claude_account_id", "r1").await.as_deref(), Some("k1"));
    // The engine itself is left for the start to set.
    assert_eq!(column(&db, "engine", "r2").await.as_deref(), Some("claude"));
    // An unknown account is still refused.
    assert!(apply(&db, &registry, "r2", None, Some("gone")).await.is_err());
    assert_eq!(column(&db, "codex_account_id", "r2").await.as_deref(), Some("c2"));
}

#[tokio::test]
async fn an_empty_id_picks_the_shared_or_global_login() {
    let db = db().await;
    let registry = crate::runs::new_registry();
    sqlx::query("UPDATE runs SET codex_account_id = 'c2' WHERE id = 'r1'").execute(&db).await.unwrap();
    assert_eq!(apply(&db, &registry, "r1", None, Some(" ")).await, Ok(Some(SwitchOutcome::Applied)));
    assert_eq!(column(&db, "codex_account_id", "r1").await, None);
    // Claude keeps its path: a pick lands on the row, "" clears it.
    assert_eq!(apply(&db, &registry, "r2", Some("k1"), None).await, Ok(Some(SwitchOutcome::Applied)));
    assert_eq!(column(&db, "claude_account_id", "r2").await.as_deref(), Some("k1"));
    assert_eq!(apply(&db, &registry, "r2", Some(""), None).await, Ok(Some(SwitchOutcome::Applied)));
    assert_eq!(column(&db, "claude_account_id", "r2").await, None);
    // No account in the command: nothing to do.
    assert_eq!(apply(&db, &registry, "r2", None, None).await, Ok(None));
}

#[tokio::test]
async fn codex_choices_carry_no_secret_fields() {
    let db = db().await;
    let json = serde_json::to_value(codex_choices(&db).await).unwrap();
    assert_eq!(
        json,
        serde_json::json!([
            { "id": "c1", "label": "Codex c1", "is_default": true, "email": "c1@x.dev" },
            { "id": "c2", "label": "Codex c2", "is_default": false, "email": "c2@x.dev" },
        ])
    );
}

#[tokio::test]
async fn codex_id_tells_the_shared_login_from_not_reported() {
    let db = db().await;
    assert_eq!(codex_id(&db, "r1").await.as_deref(), Some("c1"));
    let registry = crate::runs::new_registry();
    apply(&db, &registry, "r1", None, Some("")).await.unwrap();
    let pick = codex_id(&db, "r1").await;
    assert_eq!(pick.as_deref(), Some(""));
    let account = crate::commands::codex_accounts::resolve_runtime_account_with(&db, Some("p1"), pick.as_deref(), None)
        .await
        .unwrap();
    assert!(account.is_none(), "an explicit CLI pick bypasses both managed defaults");
    apply(&db, &registry, "r1", None, Some("c2")).await.unwrap();
    assert_eq!(codex_id(&db, "r1").await.as_deref(), Some("c2"));
    assert_eq!(codex_id(&db, "nope").await, None);
}

#[test]
fn set_run_meta_carries_a_codex_account() {
    let cmd = |v: serde_json::Value| serde_json::from_value::<super::super::protocol::CmdPayload>(v).unwrap();
    let base = serde_json::json!({ "kind": "cmd", "action": "set_run_meta", "run_id": "r1" });
    assert_eq!(cmd(base.clone()).codex_account_id, None);
    let mut shared = base;
    shared["codex_account_id"] = "".into();
    assert_eq!(cmd(shared).codex_account_id.as_deref(), Some(""));
}

// The forwarder and handler need a live room: check they go through this module.
#[test]
fn the_wire_goes_through_this_module() {
    let forwarder = include_str!("forwarder.rs");
    assert!(forwarder.contains("codex_accounts: super::run_account::codex_choices(db).await,"));
    assert!(forwarder.contains("codex_account_id: super::run_account::codex_id(db, bound_run_id).await,"));
    let handler = include_str!("handler.rs");
    assert!(handler.contains("run_account::apply("));
    assert!(!handler.contains("set_run_claude_account_inner"), "the account goes through run_account::apply");
}
