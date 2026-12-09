//! Per-account grouping for the Stats page. Usage is grouped by (engine, account):
//! Claude by `run_usage.claude_account_id`, Codex by `runs.codex_account_id`
//! (joined through `run_usage.run_id`, so old rows stay readable without a migration).

/// The usage query up to `WHERE 1 = 1`. A run hard-deleted since (or a NULL `run_id`)
/// joins to no Codex account: the row falls into the Codex "no account" slot.
/// `runs.id` is the primary key, so the join never multiplies rows.
pub const USAGE_QUERY: &str = "SELECT u.run_id, u.project_id, u.project_name, u.engine, u.model, \
     u.input_tokens, u.output_tokens, u.cache_creation_tokens, u.cache_read_tokens, \
     u.total_tokens, u.cost_usd, u.cost_estimated, u.num_turns, u.created_at, \
     u.claude_account_id, a.label AS account_label, \
     r.codex_account_id, ca.label AS codex_account_label \
     FROM run_usage u LEFT JOIN claude_accounts a ON a.id = u.claude_account_id \
     LEFT JOIN runs r ON r.id = u.run_id \
     LEFT JOIN codex_accounts ca ON ca.id = r.codex_account_id \
     WHERE 1 = 1";

/// (engine, account id; None = no managed account).
pub type AccountKey = (String, Option<String>);

/// Where one usage row is counted, with the account's label (None when deleted or
/// for "no account"). An engine other than claude/codex is not grouped by account.
/// An engine only ever reads its own account column.
pub fn account_slot(
    engine: &str,
    claude_id: Option<String>,
    claude_label: Option<String>,
    codex_id: Option<String>,
    codex_label: Option<String>,
) -> Option<(AccountKey, Option<String>)> {
    match engine {
        "claude" => Some(((engine.to_string(), claude_id), claude_label)),
        "codex" => Some(((engine.to_string(), codex_id), codex_label)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::stats::{usage_stats, StatsFilter};
    use crate::db::Db;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for q in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')",
            "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a1', 'Work', '/tmp/a1', '2026-01-01')",
            "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('c1', 'Codex Work', '/tmp/c1', '2026-01-01')",
            "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r1', 'p', 'session', 'claude', 'a1', '2026-01-01')",
            "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r3', 'p', 'session', 'claude', NULL, '2026-01-01')",
            "INSERT INTO runs (id, project_id, type, engine, codex_account_id, created_at) VALUES ('r4', 'p', 'session', 'codex', NULL, '2026-01-01')",
            "INSERT INTO runs (id, project_id, type, engine, codex_account_id, created_at) VALUES ('r5', 'p', 'session', 'codex', 'c1', '2026-01-01')",
        ] {
            sqlx::query(q).execute(&db).await.unwrap();
        }
        for (id, run, engine, tokens) in [
            ("u1", "r1", "claude", 100),
            ("u3", "r3", "claude", 7),
            ("u4", "r4", "codex", 40),
            ("u5", "r5", "codex", 500),
        ] {
            sqlx::query(
                "INSERT INTO run_usage (id, run_id, project_id, project_name, engine, total_tokens, cost_usd, created_at) \
                 VALUES (?, ?, 'p', 'proj', ?, ?, 0, '2026-10-27T00:00:00Z')",
            )
            .bind(id)
            .bind(run)
            .bind(engine)
            .bind(tokens)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    type Row = (String, Option<String>, Option<String>, i64);

    async fn rows(db: &Db, filter: &StatsFilter) -> Vec<Row> {
        let mut v: Vec<Row> = usage_stats(db, filter)
            .await
            .unwrap()
            .by_account
            .into_iter()
            .map(|a| (a.engine, a.account_id, a.account_label, a.tokens))
            .collect();
        v.sort();
        v
    }

    fn s(x: &str) -> Option<String> {
        Some(x.to_string())
    }

    #[tokio::test]
    async fn a_codex_run_with_an_account_gets_its_own_row() {
        let db = db().await;
        let got = rows(&db, &StatsFilter::default()).await;
        assert_eq!(
            got,
            vec![
                ("claude".into(), None, None, 7),
                ("claude".into(), s("a1"), s("Work"), 100),
                ("codex".into(), None, None, 40),
                ("codex".into(), s("c1"), s("Codex Work"), 500),
            ]
        );
    }

    #[tokio::test]
    async fn a_deleted_codex_account_falls_back_to_the_codex_none_row() {
        let db = db().await;
        sqlx::query("DELETE FROM codex_accounts").execute(&db).await.unwrap();
        let got = rows(&db, &StatsFilter::default()).await;
        assert_eq!(
            got,
            vec![
                ("claude".into(), None, None, 7),
                ("claude".into(), s("a1"), s("Work"), 100),
                ("codex".into(), None, None, 540),
            ]
        );
    }

    #[tokio::test]
    async fn totals_and_the_claude_filters_do_not_change() {
        let db = db().await;
        let all = usage_stats(&db, &StatsFilter::default()).await.unwrap();
        assert_eq!((all.summary.total_tokens, all.summary.total_runs), (647, 4));
        let none = StatsFilter { account_id: Some("__none".into()), ..Default::default() };
        assert_eq!(usage_stats(&db, &none).await.unwrap().summary.total_tokens, 7);
        let a1 = StatsFilter { account_id: Some("a1".into()), ..Default::default() };
        assert_eq!(usage_stats(&db, &a1).await.unwrap().summary.total_tokens, 100);
    }
}
