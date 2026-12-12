//! A start stores the account it resolved (Claude or Codex) on the run, so a
//! resume uses the same profile. The write used to be discarded (`let _ =`):
//! when it failed, the run started on one account while its row could still
//! name another, and the next resume would follow the row. Now the error fails
//! the start. The write comes before the `running` mark, so a failed one leaves
//! the row as it was, and dropping the start's claim releases the run.

use crate::db::Db;
use crate::runs::account_switch::Engine;

/// An auto-balance or a settings change during budget confirmation must
/// send the composer back to the user before we snapshot a different login.
pub(crate) fn check(expected: Option<&str>, resolved: Option<&str>) -> Result<(), String> {
    if expected.is_some_and(|id| id != resolved.unwrap_or_default()) {
        return Err("session_selection_changed: Review the selected account and model, then try again.".into());
    }
    Ok(())
}

/// Stores `account_id` as the run's account for `engine`.
pub(crate) async fn write(db: &Db, run_id: &str, engine: Engine, account_id: &str) -> Result<(), String> {
    let sql = match engine {
        Engine::Claude => "UPDATE runs SET claude_account_id = ? WHERE id = ?",
        Engine::Codex => "UPDATE runs SET codex_account_id = ? WHERE id = ?",
    };
    sqlx::query(sql).bind(account_id).bind(run_id).execute(db).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::{claim, new_registry, RunRegistry};

    #[test]
    fn native_and_omitted_are_distinct_when_the_runtime_default_changes() {
        assert!(check(None, Some("any")).is_ok());
        assert!(check(Some(""), None).is_ok());
        assert!(check(Some(""), Some("auto")).is_err());
        assert!(check(Some("shown"), Some("auto")).is_err());
        assert!(check(Some("shown"), None).is_err());
        assert!(check(Some("shown"), Some("shown")).is_ok());
    }

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for sql in [
            "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('r1', 'p1', 'session', 'fetched', 'claude', 'c')",
            "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('acc-a', 'a', '/a', 'c')",
            "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('cx-b', 'b', '/b', 'c')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    async fn accounts(db: &Db) -> (Option<String>, Option<String>) {
        sqlx::query_as("SELECT claude_account_id, codex_account_id FROM runs WHERE id = 'r1'").fetch_one(db).await.unwrap()
    }

    /// What `start_run_inner` does up to the `running` mark: claim, then the snapshot.
    async fn start_until_marked(db: &Db, registry: &RunRegistry) -> Result<(), String> {
        let _claim = claim::take(registry, "r1").await?;
        write(db, "r1", Engine::Claude, "acc-a").await?;
        Ok(())
    }

    #[tokio::test]
    async fn each_first_turn_records_the_exact_dispatched_selection() {
        let db = db().await;
        // Execute the actual first-start statement without launching a CLI.
        let src = include_str!("../commands/runs/start.rs");
        let sql = &src[src.find("UPDATE runs SET status = 'running'").unwrap()..];
        let sql = &sql[..sql.find('"').unwrap()];
        for (id, engine, model, account) in [
            ("sol", "codex", "gpt-6.2-sol", "cx-b"),
            ("after-sol", "claude", "claude-opus-5-5[1m]", "acc-a"),
            ("ordinary", "claude", "claude-opus-5-5", "acc-a"),
            ("after-ordinary", "claude", "claude-opus-5-5[1m]", "acc-a"),
        ] {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p1', 'session', 'fetched', 'c')")
                .bind(id).execute(&db).await.unwrap();
            let kind = if engine == "claude" { Engine::Claude } else { Engine::Codex };
            write(&db, id, kind, account).await.unwrap();
            sqlx::query(sql).bind(engine).bind(model).bind("").bind("").bind("t").bind("t").bind(id).execute(&db).await.unwrap();
            let row: (String, String, String) = sqlx::query_as(
                "SELECT engine, model, CASE engine WHEN 'claude' THEN claude_account_id ELSE codex_account_id END FROM runs WHERE id = ?"
            ).bind(id).fetch_one(&db).await.unwrap();
            assert_eq!(row, (engine.into(), model.into(), account.into()));
        }
    }

    #[tokio::test]
    async fn each_engine_writes_its_own_column() {
        let db = db().await;
        write(&db, "r1", Engine::Claude, "acc-a").await.unwrap();
        assert_eq!(accounts(&db).await, (Some("acc-a".into()), None));
        write(&db, "r1", Engine::Codex, "cx-b").await.unwrap();
        assert_eq!(accounts(&db).await, (Some("acc-a".into()), Some("cx-b".into())));
    }

    #[tokio::test]
    async fn a_failed_write_fails_the_start_and_releases_the_run() {
        let db = db().await;
        sqlx::query(
            "CREATE TRIGGER no_account BEFORE UPDATE OF claude_account_id ON runs
             BEGIN SELECT RAISE(ABORT, 'account write refused'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        let registry = new_registry();
        let err = start_until_marked(&db, &registry).await.unwrap_err();
        assert!(err.contains("account write refused"), "{err}");
        let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
        assert_eq!(status, "fetched", "never marked running, so nothing is left to fail");
        assert_eq!(accounts(&db).await, (None, None));
        assert!(claim::take(&registry, "r1").await.is_ok(), "a retry is not refused as already active");
    }

    // `start_run_inner` needs an AppHandle (no mock runtime here), so check in
    // the source that both snapshots propagate and come before the `running` mark.
    #[test]
    fn the_start_propagates_both_snapshots_before_the_running_mark() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let start = &src[src.find("pub(crate) async fn start_run_inner(").unwrap()..];
        let start = &start[..start.find("#[tauri::command]").unwrap()];
        let marked = start.find("crate::runs::claim::won(marked)?;").unwrap();
        for engine in ["Claude", "Codex"] {
            let call = format!(
                "crate::runs::account_snapshot::write(db, &payload.run_id, crate::runs::account_switch::Engine::{engine}, &acct.id).await?;"
            );
            let at = start.find(&call).unwrap_or_else(|| panic!("{engine} snapshot is not propagated"));
            assert!(at < marked, "{engine} snapshot comes after the running mark");
        }
        assert!(!start.contains("let _ = sqlx::query(\"UPDATE runs SET claude_account_id"));
        assert!(!start.contains("let _ = sqlx::query(\"UPDATE runs SET codex_account_id"));
    }
}
