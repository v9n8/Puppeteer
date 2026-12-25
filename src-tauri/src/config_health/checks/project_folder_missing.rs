//! A project's folder is gone (moved, deleted, an unplugged drive): no
//! session of it can start.

use std::path::Path;

use async_trait::async_trait;

use super::{db_error, project_route};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "project_folder_missing";
const MESSAGE: &str = "configHealth.issue.project_folder_missing";

pub(crate) struct ProjectFolderMissing;

#[async_trait]
impl Check for ProjectFolderMissing {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, path FROM projects WHERE deleted_at IS NULL ORDER BY name")
            .fetch_all(db)
            .await
            .map_err(db_error)?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, path)| !Path::new(path).is_dir())
        .map(|(id, name, path)| {
            HealthIssue::new(NAME, &id, Severity::Error, MESSAGE, HealthEntity::new("project", &id, name))
                .project(&id)
                .param("path", path)
                .open(project_route(&id, "overview"))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{ids, memory_db, project, run, temp_dir};

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        let gone = temp_dir("folder").join("gone");
        project(&db, "p1", "Shop", &gone.to_string_lossy()).await;
        let issues = run(&ProjectFolderMissing, &db).await;
        assert_eq!(ids(&issues), ["project_folder_missing:p1"]);
        assert_eq!(issues[0].severity, Severity::Error);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        let dir = temp_dir("folder");
        project(&db, "p1", "Shop", &dir.to_string_lossy()).await;
        assert!(run(&ProjectFolderMissing, &db).await.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
