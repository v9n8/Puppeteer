//! The app's or a project's default response style names a style that no
//! longer exists or sits in the Trash (`in_trash`: restoring it is the other
//! way out). Runs already skip an unknown style, so this is a stale
//! setting, cleared without an impact list: the app's goes back to "none", a
//! project's goes back to following the app's.

use async_trait::async_trait;
use sqlx::SqliteConnection;

use super::{db_error, project_route};
use crate::commands::response_styles::{DEFAULT_STYLE_KEY, DEFAULT_STYLE_SETTING};
use crate::config_health::{Check, HealthEntity, HealthIssue, Severity};
use crate::db::Db;
use crate::impact::ImpactPlan;

pub(crate) const NAME: &str = "style_default_missing";
const MESSAGE_GLOBAL: &str = "configHealth.issue.style_default_missing_global";
const MESSAGE_PROJECT: &str = "configHealth.issue.style_default_missing_project";
const FIX: &str = "clear_default_style";
const FIX_LABEL: &str = "configHealth.fix.clear_default_style";
/// Issue key of the app-wide default.
const GLOBAL: &str = "global";

pub(crate) struct StyleDefaultMissing;

#[async_trait]
impl Check for StyleDefaultMissing {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String> {
        find(db).await
    }
}

async fn find(db: &Db) -> Result<Vec<HealthIssue>, String> {
    // One connection for every read: detection and fix share the `exists` rule.
    let mut conn = db.acquire().await.map_err(db_error)?;
    let mut out = Vec::new();
    let global: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(DEFAULT_STYLE_SETTING)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_error)?;
    if let Some(style) = global.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        // "" scope: only global styles (`project_id IS NULL`) match.
        if !exists(&mut conn, "", &style).await? {
            let in_trash = in_trash(&mut conn, "", &style).await?;
            out.push(
                HealthIssue::new(NAME, GLOBAL, Severity::Warn, MESSAGE_GLOBAL, HealthEntity::new("setting", DEFAULT_STYLE_SETTING, &style))
                    .param("style", style)
                    .param("in_trash", in_trash.to_string())
                    .fix(FIX, FIX_LABEL, false)
                    .open("/settings/styles"),
            );
        }
    }
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, name, TRIM(default_style) FROM projects \
         WHERE deleted_at IS NULL AND TRIM(COALESCE(default_style, '')) <> '' ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error)?;
    for (id, name, style) in rows {
        if exists(&mut conn, &id, &style).await? {
            continue;
        }
        let in_trash = in_trash(&mut conn, &id, &style).await?;
        out.push(
            HealthIssue::new(NAME, &id, Severity::Warn, MESSAGE_PROJECT, HealthEntity::new("project", &id, name))
                .project(&id)
                .param("style", style)
                .param("in_trash", in_trash.to_string())
                .fix(FIX, FIX_LABEL, false)
                .open(project_route(&id, "session")),
        );
    }
    Ok(out)
}

/// The style is in the Trash (TB-03 `deleted_at`), so the user may restore it.
async fn in_trash(conn: &mut SqliteConnection, project_id: &str, style: &str) -> Result<bool, String> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM response_styles WHERE id = ? AND deleted_at IS NOT NULL AND (project_id IS NULL OR project_id = ?)",
    )
    .bind(style)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error)?;
    Ok(found.is_some())
}

/// The rule of `response_styles::lookup` ("No style", a live global style or
/// one of the project's), on a connection so the fix can re-check it inside
/// its transaction.
async fn exists(conn: &mut SqliteConnection, project_id: &str, style: &str) -> Result<bool, String> {
    if style == DEFAULT_STYLE_KEY {
        return Ok(true);
    }
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM response_styles WHERE id = ? AND deleted_at IS NULL AND (project_id IS NULL OR project_id = ?)")
            .bind(style)
            .bind(project_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_error)?;
    Ok(found.is_some())
}

/// `(label, style)` of the stale default, if it still is.
async fn broken(conn: &mut SqliteConnection, key: &str) -> Result<Option<(String, String)>, String> {
    let row: Option<(String, String)> = if key == GLOBAL {
        sqlx::query_as("SELECT TRIM(value), TRIM(value) FROM settings WHERE key = ?")
            .bind(DEFAULT_STYLE_SETTING)
            .fetch_optional(&mut *conn)
            .await
    } else {
        sqlx::query_as("SELECT name, TRIM(default_style) FROM projects WHERE id = ? AND deleted_at IS NULL AND default_style IS NOT NULL")
            .bind(key)
            .fetch_optional(&mut *conn)
            .await
    }
    .map_err(db_error)?;
    let Some((label, style)) = row.filter(|(_, style)| !style.is_empty()) else { return Ok(None) };
    let scope = if key == GLOBAL { "" } else { key };
    Ok((!exists(conn, scope, &style).await?).then_some((label, style)))
}

pub(crate) async fn plan_fix(conn: &mut SqliteConnection, key: &str) -> Result<Option<ImpactPlan>, String> {
    Ok(broken(conn, key).await?.map(|(label, _)| ImpactPlan::new(FIX, label).finish()))
}

/// Returns the settings rows it rewrote.
pub(crate) async fn apply_fix(conn: &mut SqliteConnection, key: &str) -> Result<Vec<String>, String> {
    let Some((_, style)) = broken(conn, key).await? else { return Ok(Vec::new()) };
    if key == GLOBAL {
        sqlx::query("UPDATE settings SET value = '' WHERE key = ? AND TRIM(value) = ?")
            .bind(DEFAULT_STYLE_SETTING)
            .bind(&style)
            .execute(&mut *conn)
            .await
            .map_err(db_error)?;
        return Ok(vec![DEFAULT_STYLE_SETTING.to_string()]);
    }
    sqlx::query("UPDATE projects SET default_style = NULL WHERE id = ? AND TRIM(default_style) = ?")
        .bind(key)
        .bind(&style)
        .execute(&mut *conn)
        .await
        .map_err(db_error)?;
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_health::test_support::{exec, ids, memory_db, project, run, set, set_project};

    #[tokio::test]
    async fn reports_when_broken() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        set(&db, DEFAULT_STYLE_SETTING, "gone-style").await;
        set_project(&db, "p1", "default_style", Some("gone-too")).await;
        let issues = run(&StyleDefaultMissing, &db).await;
        assert_eq!(ids(&issues), ["style_default_missing:global", "style_default_missing:p1"]);
        assert_eq!(issues[0].message_key, MESSAGE_GLOBAL);
        assert_eq!(issues[1].message_key, MESSAGE_PROJECT);
        assert_eq!(issues[1].params["in_trash"], "false");
    }

    #[tokio::test]
    async fn trashed_style_is_missing_and_says_so() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        exec(&db, "INSERT INTO response_styles (id, project_id, name, body, created_at, updated_at, deleted_at) VALUES ('old', 'p1', 'Old', 'b', 'c', 'c', 'd')").await;
        set_project(&db, "p1", "default_style", Some("old")).await;
        let issues = run(&StyleDefaultMissing, &db).await;
        assert_eq!(ids(&issues), ["style_default_missing:p1"]);
        assert_eq!(issues[0].params["in_trash"], "true");
        let mut conn = db.acquire().await.unwrap();
        assert!(plan_fix(&mut conn, "p1").await.unwrap().is_some(), "the fix sees it as missing too");
    }

    #[tokio::test]
    async fn quiet_when_fine() {
        let db = memory_db().await;
        project(&db, "p1", "Shop", "/x/shop").await;
        project(&db, "p2", "Docs", "/x/docs").await;
        exec(&db, "INSERT INTO response_styles (id, project_id, name, body, created_at, updated_at) VALUES ('own', 'p1', 'Own', 'b', 'c', 'c')").await;
        set(&db, DEFAULT_STYLE_SETTING, DEFAULT_STYLE_KEY).await;
        set_project(&db, "p1", "default_style", Some("own")).await;
        set_project(&db, "p2", "default_style", Some(DEFAULT_STYLE_KEY)).await;
        assert!(run(&StyleDefaultMissing, &db).await.is_empty());
    }
}
