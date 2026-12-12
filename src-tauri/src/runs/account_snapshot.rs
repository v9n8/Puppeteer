//! Verify the runtime account matches the account shown to the sender.

/// An auto-balance or a settings change during budget confirmation must
/// send the composer back to the user before we snapshot a different login.
pub(crate) fn check(expected: Option<&str>, resolved: Option<&str>) -> Result<(), String> {
    if expected.is_some_and(|id| id != resolved.unwrap_or_default()) {
        return Err("session_selection_changed: Review the selected account and model, then try again.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::commands::runs::start_mark::mark_running;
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
        claim::won(mark_running(db, "r1", "claude", None, None, None, "t", Some("acc-a")).await)?;
        Ok(())
    }

    #[tokio::test]
    async fn each_first_turn_records_the_exact_dispatched_selection() {
        let db = db().await;
        // The first start's own write, as start_run_inner calls it, without a CLI.
        for (id, engine, model, account) in [
            ("sol", "codex", "gpt-6.2-sol", "cx-b"),
            ("after-sol", "claude", "claude-opus-5-5[1m]", "acc-a"),
            ("ordinary", "claude", "claude-opus-5-5", "acc-a"),
            ("after-ordinary", "claude", "claude-opus-5-5[1m]", "acc-a"),
        ] {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p1', 'session', 'fetched', 'c')")
                .bind(id).execute(&db).await.unwrap();
            let marked = mark_running(&db, id, engine, Some(model), None, None, "t", Some(account)).await;
            crate::runs::claim::won(marked).unwrap();
            let row: (String, String, String) = sqlx::query_as(
                "SELECT engine, model, CASE engine WHEN 'claude' THEN claude_account_id ELSE codex_account_id END FROM runs WHERE id = ?"
            ).bind(id).fetch_one(&db).await.unwrap();
            assert_eq!(row, (engine.into(), model.into(), account.into()));
        }
    }

    /// A Controller's fresh start names the account it showed, so the Host
    /// refuses an auto-balanced start on another one; an older one names none.
    #[test]
    fn a_remote_start_carries_the_account_the_controller_showed() {
        use crate::remote::protocol::CmdPayload;
        let cmd: CmdPayload = serde_json::from_value(serde_json::json!({ "action": "start_run", "expected_account_id": "cx-1" })).unwrap();
        assert_eq!(cmd.expected_account_id.as_deref(), Some("cx-1"));
        let old: CmdPayload = serde_json::from_value(serde_json::json!({ "action": "start_run" })).unwrap();
        assert_eq!(old.expected_account_id, None);
        let src = include_str!("../remote/handler.rs").replace("\r\n", "\n");
        let launch = &src[src.find("// Fresh launch: fetched issue/PR first run, or a brand-new session.").unwrap()..];
        assert!(launch[..launch.find("start_run_inner(").unwrap()].contains("expected_account_id: cmd.expected_account_id.clone(),"));
    }

    #[tokio::test]
    async fn each_engine_writes_its_own_column() {
        let db = db().await;
        claim::won(mark_running(&db, "r1", "claude", None, None, None, "t", Some("acc-a")).await).unwrap();
        assert_eq!(accounts(&db).await, (Some("acc-a".into()), None));
        sqlx::query("UPDATE runs SET status = 'fetched' WHERE id = 'r1'").execute(&db).await.unwrap();
        claim::won(mark_running(&db, "r1", "codex", None, None, None, "t", Some("cx-b")).await).unwrap();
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
}
