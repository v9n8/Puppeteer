//! Fixes, by check name. Each fixable check has two free functions:
//! `plan_fix(conn, ctx, key)` only reads and returns `None` once the issue is
//! gone; `apply_fix(conn, key)` writes. `apply` runs both in one
//! `BEGIN IMMEDIATE` transaction with the fingerprint check between them, so
//! what is written is exactly what the user previewed.

use sqlx::SqliteConnection;

use super::checks::{
    account_project_pin_missing as project_pin, account_run_pin_missing as run_pin, dangling_project_ref as dangling,
    effort_project_unsupported as effort, engine_project_override_unavailable as engine_override,
    model_project_default_unlisted as model_default, schedule_account_pin_missing as schedule_pin,
    style_default_missing as style,
};
use super::{parse_id, registry, resolved};
use crate::commands::models::ModelCaches;
use crate::db::Db;
use crate::impact::{self, ImpactPlan};
use crate::model_policy::{self, EnabledModels};

/// What a plan needs from the pool, read before the transaction opens (an
/// in-memory test pool has one connection, a read inside would wait forever).
pub(crate) struct FixCtx {
    pub caches: ModelCaches,
    pub enabled: EnabledModels,
}

impl FixCtx {
    async fn load(db: &Db) -> Result<Self, String> {
        let caches = crate::commands::models::snapshot(db).await?;
        let enabled = model_policy::load_enabled(db).await;
        Ok(Self { caches, enabled })
    }
}

pub(crate) struct Applied {
    pub plan: ImpactPlan,
    /// Settings rows the fix rewrote, for `settings:changed`.
    pub settings_keys: Vec<String>,
}

async fn plan(conn: &mut SqliteConnection, ctx: &FixCtx, check: &str, key: &str) -> Result<Option<ImpactPlan>, String> {
    match check {
        project_pin::NAME => project_pin::plan_fix(conn, key).await,
        run_pin::NAME => run_pin::plan_fix(conn, key).await,
        model_default::NAME => model_default::plan_fix(conn, ctx, key).await,
        engine_override::NAME => engine_override::plan_fix(conn, ctx, key).await,
        style::NAME => style::plan_fix(conn, key).await,
        effort::NAME => effort::plan_fix(conn, key).await,
        dangling::NAME => dangling::plan_fix(conn, key).await,
        schedule_pin::NAME => schedule_pin::plan_fix(conn, key).await,
        known if registry().iter().any(|c| c.name() == known) => {
            Err(format!("health_fix_unavailable: {known} has no automatic fix"))
        }
        unknown => Err(format!("health_issue_invalid: unknown check {unknown}")),
    }
}

async fn apply_one(conn: &mut SqliteConnection, check: &str, key: &str) -> Result<Vec<String>, String> {
    match check {
        project_pin::NAME => project_pin::apply_fix(conn, key).await?,
        run_pin::NAME => run_pin::apply_fix(conn, key).await?,
        model_default::NAME => model_default::apply_fix(conn, key).await?,
        engine_override::NAME => engine_override::apply_fix(conn, key).await?,
        style::NAME => return style::apply_fix(conn, key).await,
        effort::NAME => effort::apply_fix(conn, key).await?,
        dangling::NAME => dangling::apply_fix(conn, key).await?,
        schedule_pin::NAME => schedule_pin::apply_fix(conn, key).await?,
        other => return Err(format!("health_fix_unavailable: {other} has no automatic fix")),
    }
    Ok(Vec::new())
}

pub(crate) async fn preview(db: &Db, issue_id: &str) -> Result<ImpactPlan, String> {
    let (check, key) = parse_id(issue_id)?;
    let ctx = FixCtx::load(db).await?;
    let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
    plan(&mut conn, &ctx, check, key).await?.ok_or_else(|| resolved(issue_id))
}

pub(crate) async fn apply(db: &Db, issue_id: &str, expected: Option<&str>) -> Result<Applied, String> {
    let (check, key) = parse_id(issue_id)?;
    let ctx = FixCtx::load(db).await?;
    // IMMEDIATE: it reads before it writes (pattern of `catalog::repair_defaults`).
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let plan = plan(&mut tx, &ctx, check, key).await?.ok_or_else(|| resolved(issue_id))?;
    impact::ensure_applicable(&plan, expected)?;
    let settings_keys = apply_one(&mut tx, check, key).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(event = "config_health_fix_applied", check, issue_id);
    Ok(Applied { plan, settings_keys })
}
