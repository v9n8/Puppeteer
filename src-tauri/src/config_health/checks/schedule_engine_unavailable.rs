//! An enabled schedule whose engine cannot run here: unknown, its CLI is not
//! found, or Settings › Model left it no model. Its next slot would fail (and
//! repeated failures pause it), so it is reported first. No fix: the engine is
//! the schedule's identity, only the user changes it.

use std::path::Path;

use async_trait::async_trait;

use super::{db_error, effective_account, engine, project_models, schedule_route, ScheduleRow};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::model_policy;
use crate::runs::{claude_bin, codex_bin};

pub(crate) const NAME: &str = "schedule_engine_unavailable";
const MESSAGE: &str = "configHealth.issue.schedule_engine_unavailable";

pub(crate) struct ScheduleEngineUnavailable;

#[async_trait]
impl Check for ScheduleEngineUnavailable {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find_with(db, |setting| codex_bin::resolve_codex_bin(setting).is_ok()).await
    }
}

/// `(id, name, project id, project name, project path, engine, own list, account pin)`.
type Row = (String, String, String, String, String, String, Option<String>, Option<String>);

/// Proposed rows never run; paused ones are off (and `schedule_paused` reports them).
const ROWS_SQL: &str = "SELECT s.id, s.name, s.project_id, p.name, p.path, TRIM(COALESCE(s.engine, '')), \
     p.enabled_models, NULLIF(TRIM(s.account_id), '') \
     FROM schedules s JOIN projects p ON p.id = s.project_id \
     WHERE s.enabled = 1 AND s.proposed = 0 AND s.deleted_at IS NULL AND p.deleted_at IS NULL \
     ORDER BY p.name, s.name";

async fn setting(db: &Db, key: &str, default: &str) -> Result<String, String> {
    let value: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.map_err(db_error)?;
    Ok(value.unwrap_or_else(|| default.to_string()))
}

/// `codex_found` tells whether the `codex_path` setting finds a binary; tests
/// pass their own so the result does not depend on the machine.
pub(crate) async fn find_with(db: &Db, codex_found: fn(&str) -> bool) -> Result<Vec<HealthIssue>, String> {
    let rows: Vec<Row> = sqlx::query_as(ROWS_SQL).fetch_all(db).await.map_err(db_error)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let claude_path = setting(db, "claude_path", "claude").await?;
    let codex_path = setting(db, "codex_path", "codex").await?;
    let caches = crate::commands::models::snapshot(db).await?;
    let global = model_policy::load_enabled(db).await;
    let mut codex_ok = None;
    let mut issues = Vec::new();
    for (id, name, project_id, project, path, raw, own, account_id) in rows {
        // No engine of its own: the one its firing takes (`runner::fire`).
        let value = if raw.is_empty() { crate::commands::session_defaults::default_engine(db, &project_id).await } else { raw };
        // Looked up once, and only for a schedule on Codex. The first lookup may
        // run the login shell for its PATH: off the async runtime.
        if codex_ok.is_none() && engine(&value) == Some("codex") {
            let setting = codex_path.clone();
            codex_ok = Some(tokio::task::spawn_blocking(move || codex_found(&setting)).await.map_err(|e| e.to_string())?);
        }
        // The same binary lookups a start makes (`start_run_inner`), without spawning anything.
        let reason = match engine(&value) {
            None => "unknown_engine",
            Some("codex") if codex_ok == Some(false) => "cli_missing",
            Some("claude") if claude_bin::sdk_override(&claude_path, Path::new(&path)).is_err() => "cli_missing",
            Some(e) => {
                // The account the firing runs on: the schedule's own pin first (`effective_account`).
                let row = ScheduleRow {
                    id: id.clone(),
                    name: name.clone(),
                    project_id: project_id.clone(),
                    project: project.clone(),
                    engine: e,
                    account_id,
                    model: None,
                    project_models: own.clone(),
                    project_default_model: None,
                };
                let account = effective_account(db, &row).await?.map(|(id, _)| id);
                if !project_models(&caches, &global, own.as_deref(), e, account.as_deref()).is_some_and(|ids| ids.is_empty()) {
                    continue;
                }
                "no_model"
            }
        };
        issues.push(
            HealthIssue::new(NAME, &id, Severity::Error, MESSAGE, HealthEntity::new("schedule", &id, &name))
                .project(project_id)
                .param("schedule", name)
                .param("project", project)
                .param("engine", value)
                .param("reason", reason)
                .open(schedule_route(&id)),
        );
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::commands::models::fixtures::{add_account, scanned};
    use crate::config_health::test_support::{exec, ids, mark_scanning, memory_db, project, schedule, set, set_project};

    async fn setup() -> Db {
        let db = memory_db().await;
        add_account(&db, "codex", "x1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        db
    }

    async fn find(db: &Db, codex_found: bool) -> Vec<HealthIssue> {
        let probe: fn(&str) -> bool = if codex_found { |_| true } else { |_| false };
        find_with(db, probe).await.unwrap()
    }

    #[tokio::test]
    async fn reports_codex_pin_when_cli_missing() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", Some("codex")).await;
        schedule(&db, "s2", "p1", "Weekly", Some("codex")).await;
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        let issues = find_with(&db, |_| {
            PROBES.fetch_add(1, Ordering::Relaxed);
            false
        })
        .await
        .unwrap();
        assert_eq!(ids(&issues), ["schedule_engine_unavailable:s1", "schedule_engine_unavailable:s2"]);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].params["reason"], "cli_missing");
        assert_eq!(issues[0].params["engine"], "codex");
        assert_eq!(issues[0].project_id.as_deref(), Some("p1"));
        assert_eq!(issues[0].open_target.as_deref(), Some("/schedules?id=s1"));
        assert_eq!(PROBES.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn quiet_when_schedule_off_proposed_or_trashed() {
        let db = setup().await;
        project(&db, "p2", "Gone", "/x/gone").await;
        schedule(&db, "off", "p1", "Off", Some("codex")).await;
        schedule(&db, "proposed", "p1", "Proposed", Some("codex")).await;
        schedule(&db, "trashed", "p1", "Trashed", Some("codex")).await;
        schedule(&db, "orphan", "p2", "Orphan", Some("codex")).await;
        exec(&db, "UPDATE schedules SET enabled = 0 WHERE id = 'off'").await;
        exec(&db, "UPDATE schedules SET proposed = 1 WHERE id = 'proposed'").await;
        exec(&db, "UPDATE schedules SET deleted_at = 'd' WHERE id = 'trashed'").await;
        exec(&db, "UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'").await;
        assert!(find(&db, false).await.is_empty());
    }

    #[tokio::test]
    async fn quiet_when_engine_runs() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", Some("codex")).await;
        schedule(&db, "s2", "p1", "Daily", Some("claude")).await;
        scanned(&db, "claude", &["claude-a-1"], None).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        assert!(find(&db, true).await.is_empty());
    }

    #[tokio::test]
    async fn null_engine_follows_the_effective_engine() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", None).await;
        set_project(&db, "p1", "default_engine_override", Some("codex")).await;
        let issues = find(&db, false).await;
        assert_eq!(ids(&issues), ["schedule_engine_unavailable:s1"]);
        assert_eq!(issues[0].params["engine"], "codex");
        // The app's default (Claude) runs: nothing to report, Codex is not looked up.
        set_project(&db, "p1", "default_engine_override", None).await;
        assert!(find_with(&db, |_| panic!("no schedule runs on Codex")).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn reports_unknown_engine_and_custom_claude_path() {
        let db = setup().await;
        // `save` refuses it; an import or old data can still hold it.
        schedule(&db, "s1", "p1", "Gemini", Some("gemini")).await;
        schedule(&db, "s2", "p1", "Claude", Some("claude")).await;
        set(&db, "claude_path", "/nowhere/claude").await;
        let issues = find(&db, true).await;
        assert_eq!(ids(&issues), ["schedule_engine_unavailable:s2", "schedule_engine_unavailable:s1"]);
        assert_eq!((issues[0].params["reason"].as_str(), issues[1].params["reason"].as_str()), ("cli_missing", "unknown_engine"));
        assert_eq!(issues[1].params["engine"], "gemini");
    }

    #[tokio::test]
    async fn reports_no_model_and_skips_unready_catalog() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Nightly", Some("codex")).await;
        set(&db, "enabled_models", r#"{"claude":null,"codex":[]}"#).await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        let issues = find(&db, true).await;
        assert_eq!(ids(&issues), ["schedule_engine_unavailable:s1"]);
        assert_eq!(issues[0].params["reason"], "no_model");
        mark_scanning(&db, "codex").await;
        assert!(find(&db, true).await.is_empty());
    }

    #[tokio::test]
    async fn no_model_is_judged_on_the_account_the_schedule_runs_on() {
        let db = setup().await;
        scanned(&db, "codex", &["gpt-a"], None).await;
        add_account(&db, "codex", "x2", false).await;
        scanned(&db, "codex", &["gpt-b"], None).await;
        // `x2` offers only a model Settings › Model turns off; the default `x1` still has one.
        set(&db, "enabled_models", r#"{"claude":null,"codex":["gpt-a"]}"#).await;
        schedule(&db, "s1", "p1", "Nightly", Some("codex")).await;
        schedule(&db, "s2", "p1", "Daily", Some("codex")).await;
        exec(&db, "UPDATE schedules SET account_id = 'x2' WHERE id = 's1'").await;
        let issues = find(&db, true).await;
        assert_eq!(ids(&issues), ["schedule_engine_unavailable:s1"]);
        assert_eq!(issues[0].params["reason"], "no_model");
        // The Project now links `x2`: its own pin on `x1` still runs, the follower does not.
        set_project(&db, "p1", "codex_account_id", Some("x2")).await;
        exec(&db, "UPDATE schedules SET account_id = 'x1' WHERE id = 's1'").await;
        assert_eq!(ids(&find(&db, true).await), ["schedule_engine_unavailable:s2"]);
    }
}
