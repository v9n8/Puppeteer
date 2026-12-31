//! The model an enabled schedule's next firing asks for (its own pin, else the
//! Project's default) is no longer offered on the account it runs on: the last
//! good scan does not list it, or Settings › Model / the Project's list turns it
//! off. The firing still starts, on another model; `replacement` is the one the
//! start path picks (empty when it would refuse). Judged only on a ready catalog.
//! No fix: the user picks the model.

use async_trait::async_trait;

use super::{effective_account, project_models, schedule_route, schedule_rows, ScheduleRow};
use crate::commands::runs::session_selection;
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::model_policy;
use crate::model_policy::catalog_gate;

pub(crate) const NAME: &str = "schedule_model_unlisted";
const MESSAGE: &str = "configHealth.issue.schedule_model_unlisted";
/// The start path finds nothing to put in its place: the firing will fail.
const MESSAGE_NO_REPLACEMENT: &str = "configHealth.issue.schedule_model_unlisted_no_replacement";

pub(crate) struct ScheduleModelUnlisted;

#[async_trait]
impl Check for ScheduleModelUnlisted {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

/// What the firing runs on instead of `model`: `None` when it keeps `model` after
/// all, `Some("")` when the start path refuses it (the firing will fail).
async fn replacement(db: &Db, row: &ScheduleRow, model: &str, own: bool) -> Result<Option<String>, String> {
    let picked = if own {
        // The firing's own resolution (`runner::fire`).
        let pins =
            crate::schedules::pins::resolve(db, row.engine, &row.project_id, row.account_id.as_deref(), Some(model), None).await;
        pins.map(|pins| pins.model_replaced.map(|r| r.to))
    } else {
        // No model of its own: a start takes the default order on the account it uses.
        let pick = match row.account_id.as_deref() {
            Some(id) if crate::schedules::pins::account_exists(db, row.engine, id).await? => Some(id),
            _ => None,
        };
        session_selection::checked_model(db, row.engine, &row.project_id, pick, None, None).await.map(Some)
    };
    match picked {
        Err(error) if session_selection::is_refusal(&error) => Ok(Some(String::new())),
        other => other,
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    let rows = schedule_rows(db).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let caches = crate::commands::models::snapshot(db).await?;
    let global = model_policy::load_enabled(db).await;
    let mut out = Vec::new();
    for row in rows {
        let (model, own) = match (row.model.clone(), row.project_default_model.clone()) {
            (Some(model), _) => (model, true),
            (None, Some(model)) => (model, false),
            (None, None) => continue,
        };
        let account = effective_account(db, &row).await?.map(|(id, _)| id);
        let Some(ids) = project_models(&caches, &global, row.project_models.as_deref(), row.engine, account.as_deref()) else {
            continue;
        };
        // An empty list is `schedule_engine_unavailable`'s (`no_model`). An own pin is
        // listed here only by its exact id: the firing (`checked_resume_model`) maps a
        // Claude alias with its own account's scan, so `replacement` judges an alias.
        // A Project default alias is mapped as the start maps it: with the scan of the
        // account the firing runs on (`models::selection`), not the active source's.
        let aliases = match row.engine == "claude" && !own {
            true => catalog_gate::load_for(db, row.engine, account.as_deref()).await.1,
            false => model_policy::AliasMap::new(),
        };
        let resolved = aliases.get(&model).map_or(model.as_str(), String::as_str);
        if ids.is_empty() || ids.iter().any(|id| *id == model || id == resolved) {
            continue;
        }
        let Some(to) = replacement(db, &row, &model, own).await? else { continue };
        let message = if to.is_empty() { MESSAGE_NO_REPLACEMENT } else { MESSAGE };
        out.push(
            HealthIssue::new(NAME, &row.id, Severity::Warn, message, HealthEntity::new("schedule", &row.id, &row.name))
                .project(&row.project_id)
                .param("schedule", &row.name)
                .param("project", &row.project)
                .param("engine", row.engine)
                .param("model", model)
                .param("source", if own { "schedule" } else { "project" })
                .param("replacement", to)
                .open(schedule_route(&row.id)),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::{add_account, scanned, scanned_aliases, REAL_SCAN};
    use crate::config_health::test_support::{exec, ids, mark_scanning, memory_db, project, run, schedule, set, set_project};

    async fn setup() -> Db {
        let db = memory_db().await;
        add_account(&db, "claude", "c1", true).await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Docs", "/x/docs").await;
        db
    }

    async fn pin_model(db: &Db, id: &str, model: &str) {
        exec(db, &format!("UPDATE schedules SET model = '{model}' WHERE id = '{id}'")).await;
    }

    #[tokio::test]
    async fn reports_own_and_followed_models() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1", "claude-b-1"], None).await;
        // Own pin, gone from the catalog.
        schedule(&db, "s1", "p1", "Own", Some("claude")).await;
        pin_model(&db, "s1", "claude-gone-1").await;
        // Follows p2, whose default Settings › Model turns off.
        schedule(&db, "s2", "p2", "Follower", Some("claude")).await;
        set_project(&db, "p2", "default_model_claude", Some("claude-b-1")).await;
        set(&db, "enabled_models", r#"{"claude":["claude-a-1"],"codex":null}"#).await;
        let issues = run(&ScheduleModelUnlisted, &db).await;
        assert_eq!(ids(&issues), ["schedule_model_unlisted:s2", "schedule_model_unlisted:s1"]);
        let (follower, own) = (&issues[0], &issues[1]);
        assert_eq!((own.params["source"].as_str(), own.params["model"].as_str()), ("schedule", "claude-gone-1"));
        assert_eq!(own.params["replacement"], "claude-a-1");
        assert_eq!(own.message_key, MESSAGE);
        assert_eq!(own.open_target.as_deref(), Some("/schedules?id=s1"));
        // What a start without a model picks on that account: the only one left on.
        assert_eq!((follower.params["source"].as_str(), follower.params["replacement"].as_str()), ("project", "claude-a-1"));
        assert!(issues.iter().all(|i| i.severity == Severity::Warn && i.fix.is_none()));
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = setup().await;
        scanned(&db, "claude", &["claude-a-1", "claude-b-1"], None).await;
        schedule(&db, "listed", "p1", "Listed", Some("claude")).await;
        pin_model(&db, "listed", "claude-a-1").await;
        // Follows a listed project default.
        schedule(&db, "follower", "p2", "Follower", Some("claude")).await;
        set_project(&db, "p2", "default_model_claude", Some("claude-b-1")).await;
        // No model anywhere: the app's default.
        schedule(&db, "plain", "p1", "Plain", Some("claude")).await;
        schedule(&db, "off", "p1", "Off", Some("claude")).await;
        exec(&db, "UPDATE schedules SET model = 'claude-gone-1', enabled = 0 WHERE id = 'off'").await;
        assert!(run(&ScheduleModelUnlisted, &db).await.is_empty());
    }

    #[tokio::test]
    async fn skips_unready_catalog() {
        let db = setup().await;
        schedule(&db, "s1", "p1", "Own", Some("claude")).await;
        pin_model(&db, "s1", "claude-gone-1").await;
        assert!(run(&ScheduleModelUnlisted, &db).await.is_empty());
        scanned(&db, "claude", &["claude-a-1"], None).await;
        mark_scanning(&db, "claude").await;
        assert!(run(&ScheduleModelUnlisted, &db).await.is_empty());
    }

    #[tokio::test]
    async fn a_pin_the_firing_refuses_has_no_replacement() {
        let db = setup().await;
        // Unmapped alias (an import): the scan has no alias map.
        scanned(&db, "claude", &["claude-a-1"], None).await;
        schedule(&db, "s1", "p1", "Own", Some("claude")).await;
        pin_model(&db, "s1", "opus").await;
        let issues = run(&ScheduleModelUnlisted, &db).await;
        assert_eq!(ids(&issues), ["schedule_model_unlisted:s1"]);
        assert_eq!((issues[0].message_key.as_str(), issues[0].params["replacement"].as_str()), (MESSAGE_NO_REPLACEMENT, ""));
    }

    #[tokio::test]
    async fn a_mapped_alias_pin_is_judged_by_the_firing() {
        let db = setup().await;
        // `opus` maps to a listed, enabled id: the firing runs on that id, nothing to report.
        scanned_aliases(&db).await;
        schedule(&db, "s1", "p1", "Own", Some("claude")).await;
        pin_model(&db, "s1", "opus").await;
        assert!(run(&ScheduleModelUnlisted, &db).await.is_empty());
        // Turned off in Settings › Model: the firing replaces the id it maps to.
        set(&db, "enabled_models", r#"{"claude":["claude-sonnet-5-5"],"codex":null}"#).await;
        let issues = run(&ScheduleModelUnlisted, &db).await;
        assert_eq!(ids(&issues), ["schedule_model_unlisted:s1"]);
        assert_eq!((issues[0].message_key.as_str(), issues[0].params["replacement"].as_str()), (MESSAGE, "claude-sonnet-5-5"));
        set(&db, "enabled_models", r#"{"claude":null,"codex":null}"#).await;
        // A project default alias is judged by the id it maps to, as `model_project_default_unlisted`.
        pin_model(&db, "s1", "").await;
        set_project(&db, "p1", "default_model_claude", Some("opus")).await;
        assert!(run(&ScheduleModelUnlisted, &db).await.is_empty());
    }

    #[tokio::test]
    async fn a_project_default_alias_is_mapped_on_the_account_the_firing_uses() {
        let db = setup().await;
        // `c1` (default, active) maps `sonnet`; `c2` lists the same ids without an alias map.
        scanned_aliases(&db).await;
        add_account(&db, "claude", "c2", false).await;
        scanned(&db, "claude", REAL_SCAN, Some("claude-opus-5-5")).await;
        set_project(&db, "p1", "default_model_claude", Some("sonnet")).await;
        schedule(&db, "on-c1", "p1", "Default account", Some("claude")).await;
        schedule(&db, "on-c2", "p1", "Pinned account", Some("claude")).await;
        exec(&db, "UPDATE schedules SET account_id = 'c2' WHERE id = 'on-c2'").await;
        // On `c2` the start cannot map `sonnet` and takes the app default instead.
        let issues = run(&ScheduleModelUnlisted, &db).await;
        assert_eq!(ids(&issues), ["schedule_model_unlisted:on-c2"]);
        assert_eq!((issues[0].params["source"].as_str(), issues[0].params["replacement"].as_str()), ("project", "claude-opus-5-5"));
    }
}
