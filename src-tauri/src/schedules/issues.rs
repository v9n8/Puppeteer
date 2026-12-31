//! `Schedule.issues` on the Schedules screen: what the config health checks of a
//! schedule's engine and pins find on it. The list runs the very checks of the
//! registry and keeps each schedule's own findings, so the screen and the Config
//! health page never disagree (no second checker). Dismissing a warning on that
//! page does not hide it here: the chip shows what the next firing will meet.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::Schedule;
use crate::config_health::checks::{
    schedule_account_needs_login, schedule_account_pin_missing, schedule_engine_unavailable, schedule_model_unlisted,
};
use crate::config_health::{self, Check, HealthIssue, Severity};
use crate::db::Db;

/// One finding on a schedule: `code` is the check's name, `params` its issue's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScheduleIssue {
    pub code: String,
    /// `error` or `warning`.
    pub severity: &'static str,
    /// The editor field the finding is about: `engine`, `account` or `model`.
    pub field: &'static str,
    pub params: BTreeMap<String, String>,
}

/// The checks that report on schedules, with the field each one is about.
pub(crate) const SCHEDULE_CHECKS: [(&str, &str); 4] = [
    (schedule_engine_unavailable::NAME, "engine"),
    (schedule_account_pin_missing::NAME, "account"),
    (schedule_account_needs_login::NAME, "account"),
    (schedule_model_unlisted::NAME, "model"),
];

fn field_of(check: &str) -> Option<&'static str> {
    SCHEDULE_CHECKS.iter().find(|(name, _)| *name == check).map(|(_, field)| *field)
}

/// Fill `issues` of every schedule in `list`.
pub(crate) async fn attach(db: &Db, list: &mut [Schedule]) {
    let checks: Vec<Box<dyn Check>> =
        config_health::registry().into_iter().filter(|c| field_of(c.name()).is_some()).collect();
    attach_with(db, &checks, list).await;
}

/// A check that fails is logged and left out: the list still loads, with the others.
pub(crate) async fn attach_with(db: &Db, checks: &[Box<dyn Check>], list: &mut [Schedule]) {
    let mut by_id: HashMap<String, Vec<ScheduleIssue>> = HashMap::new();
    for check in checks {
        match check.run(db).await {
            Ok(found) => {
                for issue in &found {
                    if let Some(mapped) = to_issue(issue) {
                        by_id.entry(issue.entity.id.clone()).or_default().push(mapped);
                    }
                }
            }
            Err(error) => tracing::warn!(event = "schedule_issues_check_failed", check = check.name(), %error),
        }
    }
    for schedule in list.iter_mut() {
        let mut issues = by_id.remove(&schedule.id).unwrap_or_default();
        issues.sort_by(|a, b| (a.severity != "error", &a.code).cmp(&(b.severity != "error", &b.code)));
        schedule.issues = issues;
    }
}

/// Severity in the words of the screen's contract (`warn` → `warning`).
fn to_issue(issue: &HealthIssue) -> Option<ScheduleIssue> {
    if issue.entity.kind != "schedule" {
        return None;
    }
    let severity = match issue.severity {
        Severity::Error => "error",
        Severity::Warn => "warning",
        Severity::Info => return None,
    };
    Some(ScheduleIssue { code: issue.check.clone(), severity, field: field_of(&issue.check)?, params: issue.params.clone() })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use async_trait::async_trait;

    use super::*;
    use crate::commands::models::fixtures::{add_account, memory_db, scanned};
    use crate::config_health::HealthEntity;

    /// Claude `c1` (default) and `c2` (needs a new sign-in), one scanned model, and
    /// one schedule per finding plus a fine one.
    async fn db() -> Db {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        add_account(&db, "claude", "c2", false).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        sqlx::query("UPDATE claude_accounts SET status = 'needs_login' WHERE id = 'c2'").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'Shop', '/p1', 'c')").execute(&db).await.unwrap();
        for (id, engine, account, model) in [
            ("engine", "gemini", None, None),
            ("dangling", "claude", Some("gone"), None),
            ("login", "claude", Some("c2"), None),
            ("model", "claude", None, Some("claude-gone-1")),
            ("fine", "claude", None, None),
        ] {
            sqlx::query(
                "INSERT INTO schedules (id, project_id, name, prompt, engine, account_id, model, timing, enabled, created_at, updated_at) \
                 VALUES (?, 'p1', ?, 'p', ?, ?, ?, '{}', 1, 'c', 'c')",
            )
            .bind(id)
            .bind(id)
            .bind(engine)
            .bind(account)
            .bind(model)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    async fn listed(db: &Db) -> Vec<Schedule> {
        let mut list = super::super::list(db).await.unwrap();
        attach(db, &mut list).await;
        list
    }

    #[tokio::test]
    async fn issues_match_the_health_scan() {
        let db = db().await;
        let list = listed(&db).await;
        let attached: BTreeSet<(String, String, BTreeMap<String, String>)> = list
            .iter()
            .flat_map(|s| s.issues.iter().map(|i| (i.code.clone(), s.id.clone(), i.params.clone())))
            .collect();
        let scanned: BTreeSet<(String, String, BTreeMap<String, String>)> = config_health::scan(&db)
            .await
            .issues
            .into_iter()
            .filter(|i| field_of(&i.check).is_some())
            .map(|i| (i.check, i.entity.id, i.params))
            .collect();
        assert_eq!(attached, scanned);
        let codes: BTreeSet<(&str, &str)> = attached.iter().map(|(code, id, _)| (code.as_str(), id.as_str())).collect();
        assert_eq!(
            codes,
            BTreeSet::from([
                ("schedule_account_needs_login", "login"),
                ("schedule_account_pin_missing", "dangling"),
                ("schedule_engine_unavailable", "engine"),
                ("schedule_model_unlisted", "model"),
            ])
        );
        assert!(list.iter().find(|s| s.id == "fine").unwrap().issues.is_empty());
    }

    #[tokio::test]
    async fn maps_severity_and_field() {
        let db = db().await;
        let list = listed(&db).await;
        let found: BTreeSet<(&str, &str, &str)> = list
            .iter()
            .flat_map(|s| s.issues.iter().map(move |i| (s.id.as_str(), i.severity, i.field)))
            .collect();
        assert_eq!(
            found,
            BTreeSet::from([
                ("dangling", "warning", "account"),
                ("engine", "error", "engine"),
                ("login", "warning", "account"),
                ("model", "warning", "model"),
            ])
        );
    }

    struct Failing;

    #[async_trait]
    impl Check for Failing {
        fn name(&self) -> &'static str {
            "failing"
        }

        async fn run(&self, _db: &Db) -> Result<Vec<HealthIssue>, String> {
            Err("boom".into())
        }
    }

    /// Issues of a schedule out of order, plus one about a project.
    struct Fixed;

    #[async_trait]
    impl Check for Fixed {
        fn name(&self) -> &'static str {
            "fixed"
        }

        async fn run(&self, _db: &Db) -> Result<Vec<HealthIssue>, String> {
            let on = |check: &str, severity, kind: &str| {
                HealthIssue::new(check, "fine", severity, "m", HealthEntity::new(kind, "fine", "fine"))
            };
            Ok(vec![
                on(schedule_model_unlisted::NAME, Severity::Warn, "schedule"),
                on(schedule_account_pin_missing::NAME, Severity::Warn, "schedule"),
                on(schedule_engine_unavailable::NAME, Severity::Error, "schedule"),
                on(schedule_engine_unavailable::NAME, Severity::Error, "project"),
            ])
        }
    }

    #[tokio::test]
    async fn failing_check_does_not_fail_the_list_and_errors_come_first() {
        let db = db().await;
        let mut list = super::super::list(&db).await.unwrap();
        let checks: Vec<Box<dyn Check>> = vec![Box::new(Failing), Box::new(Fixed)];
        attach_with(&db, &checks, &mut list).await;
        let fine = list.iter().find(|s| s.id == "fine").unwrap();
        let codes: Vec<(&str, &str)> = fine.issues.iter().map(|i| (i.code.as_str(), i.severity)).collect();
        assert_eq!(
            codes,
            [
                (schedule_engine_unavailable::NAME, "error"),
                (schedule_account_pin_missing::NAME, "warning"),
                (schedule_model_unlisted::NAME, "warning"),
            ]
        );
        assert!(list.iter().filter(|s| s.id != "fine").all(|s| s.issues.is_empty()));
    }
}
