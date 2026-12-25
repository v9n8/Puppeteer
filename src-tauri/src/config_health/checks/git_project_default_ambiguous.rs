//! A project uses two or more GitHub (or GitLab) accounts but none is its
//! default, so git actions cannot tell which identity to use.

use async_trait::async_trait;

use super::{project_route, projects_without_link_default};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;

pub(crate) const NAME: &str = "git_project_default_ambiguous";
const MESSAGE: &str = "configHealth.issue.git_project_default_ambiguous";

/// `(provider, link table, default column)`, as in `project_git_accounts`.
const PROVIDERS: [(&str, &str, &str); 2] = [
    ("github", "project_github_accounts", "github_account_id"),
    ("gitlab", "project_gitlab_accounts", "gitlab_account_id"),
];

pub(crate) struct GitProjectDefaultAmbiguous;

#[async_trait]
impl Check for GitProjectDefaultAmbiguous {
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
        for (id, name, count) in projects_without_link_default(db, link_table, column, 2).await? {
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
        link(&db, "project_github_accounts", "g1").await;
        link(&db, "project_github_accounts", "g2").await;
        link(&db, "project_gitlab_accounts", "l1").await;
        link(&db, "project_gitlab_accounts", "l2").await;
        // A default outside the linked set counts as none.
        set_project(&db, "p1", "gitlab_account_id", Some("l9")).await;
        let issues = run(&GitProjectDefaultAmbiguous, &db).await;
        assert_eq!(ids(&issues), ["git_project_default_ambiguous:p1:github", "git_project_default_ambiguous:p1:gitlab"]);
        assert_eq!(issues[0].params["count"], "2");
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        link(&db, "project_github_accounts", "g1").await;
        link(&db, "project_github_accounts", "g2").await;
        set_project(&db, "p1", "github_account_id", Some("g2")).await;
        // One account: nothing to choose between.
        link(&db, "project_gitlab_accounts", "l1").await;
        assert!(run(&GitProjectDefaultAmbiguous, &db).await.is_empty());
    }
}
