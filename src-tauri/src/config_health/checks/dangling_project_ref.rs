//! Notes or Slack threads still point at a project that was purged (a project
//! in the Trash still exists and is not counted). They show under no project;
//! clearing the reference files them as unassigned.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::db_error;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;

pub(crate) const NAME: &str = "dangling_project_ref";
const MESSAGE: &str = "configHealth.issue.dangling_project_ref";
const FIX: &str = "clear_dangling_project_refs";
const FIX_LABEL: &str = "configHealth.fix.clear_dangling_project_refs";

pub(crate) struct DanglingProjectRef;

#[async_trait]
impl Check for DanglingProjectRef {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// `(purged project id, notes, threads)`.
fn counts_sql(one_project: bool) -> String {
    let only = if one_project { " AND project_id = ?1" } else { "" };
    format!(
        "SELECT project_id, SUM(notes), SUM(threads) FROM ( \
           SELECT project_id, COUNT(*) AS notes, 0 AS threads FROM notes \
           WHERE project_id IS NOT NULL AND project_id <> '' AND project_id NOT IN (SELECT id FROM projects){only} \
           GROUP BY project_id \
           UNION ALL \
           SELECT project_id, 0, COUNT(*) FROM slack_threads \
           WHERE project_id IS NOT NULL AND project_id <> '' AND project_id NOT IN (SELECT id FROM projects){only} \
           GROUP BY project_id \
         ) GROUP BY project_id ORDER BY project_id"
    )
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(&counts_sql(false)).fetch_all(db).await.map_err(db_error)?;
    Ok(rows
        .into_iter()
        .map(|(project_id, notes, threads)| {
            // The project's name went with it: the id is all that is left.
            HealthIssue::new(NAME, &project_id, Severity::Info, MESSAGE, HealthEntity::new("project", &project_id, &project_id))
                .param("notes", notes.to_string())
                .param("threads", threads.to_string())
                .fix(FIX, FIX_LABEL, false)
        })
        .collect())
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    let row: Option<(String, i64, i64)> =
        sqlx::query_as(&counts_sql(true)).bind(key).fetch_optional(&mut *conn).await.map_err(db_error)?;
    Ok(row.map(|_| ImpactPlan::new(FIX, key).finish()))
}

pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<(), String> {
    for table in ["notes", "slack_threads"] {
        sqlx::query(&format!(
            "UPDATE {table} SET project_id = NULL WHERE project_id = ? AND project_id NOT IN (SELECT id FROM projects)"
        ))
        .bind(key)
        .execute(&mut *conn)
        .await
        .map_err(db_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, set_project};

    async fn note(db: &Db, id: &str, project: &str) {
        exec(db, &format!("INSERT INTO notes (id, project_id, position, created_at, updated_at) VALUES ('{id}', '{project}', 0, 'c', 'c')")).await;
    }

    async fn thread(db: &Db, id: &str, project: &str) {
        exec(db, &format!("INSERT INTO slack_threads (id, project_id, created_at, updated_at) VALUES ('{id}', '{project}', 'c', 'c')")).await;
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        note(&db, "n1", "purged").await;
        note(&db, "n2", "purged").await;
        thread(&db, "t1", "purged").await;
        let issues = run(&DanglingProjectRef, &db).await;
        assert_eq!(ids(&issues), ["dangling_project_ref:purged"]);
        assert_eq!((issues[0].params["notes"].as_str(), issues[0].params["threads"].as_str()), ("2", "1"));
        assert_eq!(issues[0].project_id, None);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Trashed", "/x/old").await;
        set_project(&db, "p2", "deleted_at", Some("d")).await;
        note(&db, "n1", "p1").await;
        thread(&db, "t1", "p2").await;
        assert!(run(&DanglingProjectRef, &db).await.is_empty());
    }
}
