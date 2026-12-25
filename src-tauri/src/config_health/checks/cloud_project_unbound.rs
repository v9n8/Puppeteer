//! A project has AWS (or Azure) accounts enabled but no default among them,
//! so its sessions get no cloud identity.

use async_trait::async_trait;

use super::{project_route, projects_without_link_default};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "cloud_project_unbound";
const MESSAGE: &str = "configHealth.issue.cloud_project_unbound";

/// `(provider, link table, default column)`, as in `project_git_accounts`.
const PROVIDERS: [(&str, &str, &str); 2] = [
    ("aws", "project_aws_accounts", "aws_account_id"),
    ("azure", "project_azure_accounts", "azure_account_id"),
];

pub(crate) struct CloudProjectUnbound;

#[async_trait]
impl Check for CloudProjectUnbound {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let mut out = Vec::new();
    for (provider, link_table, column) in PROVIDERS {
        for (id, name, count) in projects_without_link_default(db, link_table, column, 1).await? {
            out.push(
                HealthIssue::new(NAME, &format!("{id}:{provider}"), Severity::Warn, MESSAGE, HealthEntity::new("project", &id, name))
                    .project(&id)
                    .param("provider", provider)
                    .param("count", count.to_string())
                    .open(project_route(&id, "accounts")),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, set_project};

    async fn link(db: &Db, table: &str, account: &str) {
        exec(db, &format!("INSERT INTO {table} (project_id, account_id, created_at) VALUES ('p1', '{account}', 'c')")).await;
    }

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        link(&db, "project_aws_accounts", "a1").await;
        link(&db, "project_azure_accounts", "z1").await;
        set_project(&db, "p1", "azure_account_id", Some("z-gone")).await;
        let issues = run(&CloudProjectUnbound, &db).await;
        assert_eq!(ids(&issues), ["cloud_project_unbound:p1:aws", "cloud_project_unbound:p1:azure"]);
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        link(&db, "project_aws_accounts", "a1").await;
        set_project(&db, "p1", "aws_account_id", Some("a1")).await;
        assert!(run(&CloudProjectUnbound, &db).await.is_empty());
    }
}
