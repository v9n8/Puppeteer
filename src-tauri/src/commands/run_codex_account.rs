//! Switch the Codex account of a run (`set_run_codex_account`).
//!
//! The run row takes the new account at once; the rollout follows it into the
//! new `CODEX_HOME` before the next turn. A sidecar still alive on the old home
//! is handled like a Claude one (`runs::account_switch`): stopped now when idle,
//! after its turn otherwise, so the next message resumes on the new account.

use sqlx::Row;

use crate::commands::runs::{mirror_codex_rollout_for_account, run_codex_account, STOP_GRACE};
use crate::db::Db;
use crate::runs::account_switch::{self, Engine, SwitchOutcome};
use crate::runs::RunRegistry;

/// The body of [`crate::commands::runs::set_run_codex_account`]. A running turn
/// is still writing its rollout under the old home, so then only the id is
/// stored: `resume_run` copies the rollout before the next turn. Otherwise the
/// rollout is copied now and the run points at the copy.
pub async fn set_run_codex_account_inner(
    db: &Db,
    registry: &RunRegistry,
    run_id: String,
    account_id: Option<String>,
) -> Result<SwitchOutcome, String> {
    let account_id = account_id.and_then(|v| {
        let v = v.trim().to_string();
        (!v.is_empty()).then_some(v)
    });
    let row = sqlx::query("SELECT engine, status, session_id, transcript_path, project_id FROM runs WHERE id = ?")
        .bind(&run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let engine: String = row.get("engine");
    let status: String = row.get("status");
    let project_id: String = row.get("project_id");
    if engine != "codex" {
        // A session that never started takes its engine from the model picked
        // for its first message (`start_run`), so a Codex pick made after
        // switching to a Codex model is kept for that start. Nothing to mirror yet.
        if status != "fetched" {
            return Err("Only Codex runs can use Codex accounts".to_string());
        }
        run_codex_account(db, Some(&project_id), account_id.as_deref()).await?;
        sqlx::query("UPDATE runs SET codex_account_id = ? WHERE id = ?")
            .bind(&account_id)
            .bind(&run_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(SwitchOutcome::Applied);
    }
    // `None` = follow project → default: mirror into the home the next turn
    // really uses, as for Claude.
    let account = run_codex_account(db, Some(&project_id), account_id.as_deref()).await?;
    // Before the rollout is copied or the row changes.
    crate::commands::runs::session_selection::check_account(db, &run_id, &engine, account.as_ref().map(|a| a.id.as_str())).await?;

    let session_id: Option<String> = row.get("session_id");
    let mirrored = match session_id.as_deref().filter(|_| status != "running") {
        Some(sid) => {
            let transcript_path: Option<String> = row.get("transcript_path");
            mirror_codex_rollout_for_account(
                db,
                sid,
                transcript_path.as_deref(),
                account.as_ref().map(|a| a.home_dir.as_str()),
            )
            .await?
        }
        None => None,
    };

    let query = match &mirrored {
        Some(path) => sqlx::query(
            "UPDATE runs SET codex_account_id = ?, transcript_path = ?, transcript_synced_size = NULL WHERE id = ?",
        )
        .bind(&account_id)
        .bind(path.to_string_lossy().into_owned()),
        None => sqlx::query("UPDATE runs SET codex_account_id = ? WHERE id = ?").bind(&account_id),
    };
    query.bind(&run_id).execute(db).await.map_err(|e| e.to_string())?;

    if status == "running" {
        // A live sidecar would take the next message on the old CODEX_HOME:
        // replace it.
        let account = account.as_ref().map(|a| a.id.as_str());
        return Ok(account_switch::apply(db, registry, &run_id, Engine::Codex, account, STOP_GRACE * 2).await);
    }
    Ok(SwitchOutcome::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{RunHandles, TurnGate};
    use std::sync::Arc;
    use tokio::process::Command;
    use tokio::sync::Mutex;

    fn home(id: &str) -> String {
        std::env::temp_dir().join(format!("puppeteer-codex-{id}")).to_string_lossy().into_owned()
    }

    /// A running Codex run `r1` on account `c1`; accounts `c1` and `c2`.
    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for id in ["c1", "c2"] {
            sqlx::query(
                "INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES (?, ?, ?, 0, 'c')",
            )
            .bind(id)
            .bind(id)
            .bind(home(id))
            .execute(&db)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, codex_account_id)
             VALUES ('r1', 'p1', 'session', 'running', 'codex', 'c', 'c1')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    /// The live sidecar of `r1`, spawned on `c1` (`sleep` stands in for it).
    async fn live(busy: bool) -> RunRegistry {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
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
                turn_gate: TurnGate { busy, ..Default::default() },
                generation: 0,
            },
        );
        registry
    }

    async fn row_account(db: &Db) -> Option<String> {
        sqlx::query_scalar("SELECT codex_account_id FROM runs WHERE id = 'r1'").fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn switching_an_idle_live_codex_run_restarts_it_on_the_new_home() {
        let db = db().await;
        let registry = live(false).await;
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
        let started = std::time::Instant::now();
        let out = set_run_codex_account_inner(&db, &registry, "r1".into(), Some("c2".into())).await.unwrap();
        assert_eq!(out, SwitchOutcome::Restarted);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(!registry.lock().await.contains_key("r1"), "the next message must resume");
        assert_eq!(row_account(&db).await.as_deref(), Some("c2"));
        drain.await.unwrap();

        // The resume spawns with c2's home.
        let account = run_codex_account(&db, Some("p1"), row_account(&db).await.as_deref()).await.unwrap();
        let mut cmd = Command::new("codex");
        crate::runs::sidecar::apply_codex_home(&mut cmd, account.as_ref().map(|a| a.home_dir.as_str()));
        let codex_home = cmd.as_std().get_envs().find(|(k, _)| *k == "CODEX_HOME").and_then(|(_, v)| v);
        assert_eq!(codex_home.and_then(|v| v.to_str()), Some(home("c2").as_str()));
    }

    #[tokio::test]
    async fn a_codex_switch_mid_turn_applies_after_the_turn() {
        let db = db().await;
        let registry = live(true).await;
        let out = set_run_codex_account_inner(&db, &registry, "r1".into(), Some("c2".into())).await.unwrap();
        assert_eq!(out, SwitchOutcome::AfterTurn);
        assert!(registry.lock().await.contains_key("r1"));
        assert_eq!(row_account(&db).await.as_deref(), Some("c2"));
    }

    /// The body of `fn_start` in `commands/runs.rs`, up to `end`.
    fn runs_section(fn_start: &str, end: &str) -> String {
        let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
        let body = &src[src.find(fn_start).unwrap()..];
        body[..body.find(end).unwrap()].to_string()
    }

    // Both spawn paths need an AppHandle: check that each records the account
    // the sidecar runs on, which a later switch compares against.
    #[test]
    fn both_spawn_sites_record_the_codex_account() {
        for (from, to) in [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
            ("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let body = runs_section(from, to);
            assert!(body.contains("codex_account_id: codex_account.as_ref().map(|a| a.id.clone()),"), "{from}");
        }
    }

    #[test]
    fn resume_mirrors_the_rollout_before_it_spawns() {
        let body = runs_section("pub(crate) async fn resume_run_with(", "\n}\n");
        let mirror = body.find("mirror_codex_rollout_for_account(").unwrap();
        let spawn = body.find("apply_codex_home(").unwrap();
        assert!(mirror < spawn);
    }
}
