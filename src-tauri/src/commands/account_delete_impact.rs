//! What deleting a Claude / Codex account changes, shown before the delete
//! (`crate::impact`): the projects, sessions and schedules pinned to it, the default's
//! hand-over (`account_default::next_default`) and what follows the default.
//! The delete plans again inside its transaction and refuses a plan that
//! changed since the preview, so the user confirms exactly what is applied.

use sqlx::SqliteConnection;
use tauri::State;

use super::account_default::{next_default, DefaultChanged, NextDefault};
use super::account_delete::is_running;
use crate::db::Db;
use crate::impact::{self, ImpactAction, ImpactItem, ImpactKind, ImpactPlan};
use crate::runs::account_switch::Engine;
use crate::runs::RunRegistry;

/// What a delete applied: the plan it checked, and the default's hand-over.
#[derive(Debug)]
pub(crate) struct Deleted {
    pub plan: ImpactPlan,
    pub change: Option<DefaultChanged>,
}

/// Fixed per engine, never from input.
struct Spec {
    table: &'static str,
    pin: &'static str,
    op: &'static str,
    /// `schedules.engine` value.
    engine: &'static str,
}

fn spec(engine: Engine) -> Spec {
    match engine {
        Engine::Claude => Spec { table: "claude_accounts", pin: "claude_account_id", op: "delete_claude_account", engine: "claude" },
        Engine::Codex => Spec { table: "codex_accounts", pin: "codex_account_id", op: "delete_codex_account", engine: "codex" },
    }
}

/// Both engines write this status for a signed-in account.
const STATUS_READY: &str = "ready";

fn db_err(e: sqlx::Error) -> String {
    e.to_string()
}

/// `Global` variant of a detail key when no account is left to fall back on.
fn key(name: &str, to: Option<&str>) -> String {
    match to {
        Some(_) => format!("accountImpact.{name}"),
        None => format!("accountImpact.{name}Global"),
    }
}

fn with_to(item: ImpactItem, to: Option<&str>) -> ImpactItem {
    match to {
        Some(to) => item.param("to", to),
        None => item,
    }
}

/// What deleting account `id` of `engine` changes. Reads only. `live`: a live
/// run uses the account, which blocks the delete. An unknown id gives a plan
/// labelled with the id and no default item, so a vanished row still deletes.
pub(crate) async fn plan_delete_account(
    conn: &mut SqliteConnection,
    engine: Engine,
    id: &str,
    live: bool,
) -> Result<ImpactPlan, String> {
    let s = spec(engine);
    let row: Option<(String, bool)> = sqlx::query_as(&format!("SELECT label, is_default FROM {} WHERE id = ?", s.table))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?;
    let (label, is_default) = row.unwrap_or_else(|| (id.to_string(), false));
    let next = if is_default { next_default(&mut *conn, engine, id).await? } else { None };
    // What a project left without its pin runs on: the new default, else the
    // current one; none = the machine's global login.
    let to: Option<String> = match (&next, is_default) {
        (Some(next), _) => Some(next.label.clone()),
        (None, true) => None,
        (None, false) => sqlx::query_scalar(&format!(
            "SELECT label FROM {} WHERE is_default = 1 AND id <> ? ORDER BY created_at LIMIT 1",
            s.table
        ))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?,
    };
    let to = to.as_deref();
    let mut plan = ImpactPlan::new(s.op, label.clone());

    let pinned: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT id, name FROM projects WHERE {} = ? AND deleted_at IS NULL ORDER BY name COLLATE NOCASE, id",
        s.pin
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for (project, name) in pinned {
        let item = ImpactItem::new(ImpactKind::Project, &project, name, ImpactAction::Clear)
            .project(&project)
            .detail(key("project", to));
        plan.push(with_to(item, to));
    }
    // The delete clears these too: the Trash is shown as one row.
    let trashed: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM projects WHERE {} = ? AND deleted_at IS NOT NULL",
        s.pin
    ))
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    if trashed > 0 {
        plan.push(
            ImpactItem::new(ImpactKind::Project, "trashed", "Projects in the Trash", ImpactAction::Clear)
                .detail("accountImpact.trashedProjects")
                .param("count", trashed.to_string()),
        );
    }
    run_items(conn, &s, id, to, &mut plan).await?;
    schedule_items(conn, &s, id, &mut plan).await?;
    if is_default {
        default_items(conn, engine, &s, id, &label, next.as_ref(), &mut plan).await?;
    }
    if live {
        plan.push(
            ImpactItem::new(ImpactKind::Run, "live", "Running session", ImpactAction::Refuse { reason_key: "accountImpact.liveRun".into() })
                .detail("accountImpact.liveRunRow"),
        );
    }
    Ok(plan.finish())
}

/// Sessions pinned to the account: one row per live project, one for the Trash.
async fn run_items(conn: &mut SqliteConnection, s: &Spec, id: &str, to: Option<&str>, plan: &mut ImpactPlan) -> Result<(), String> {
    let groups: Vec<(String, String, i64)> = sqlx::query_as(&format!(
        "SELECT r.project_id, p.name, COUNT(*) FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.{} = ? AND r.deleted_at IS NULL AND p.deleted_at IS NULL GROUP BY r.project_id, p.name",
        s.pin
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for (project, name, count) in groups {
        let item = ImpactItem::new(ImpactKind::Run, &project, name, ImpactAction::Clear)
            .project(&project)
            .detail(key("runs", to))
            .param("count", count.to_string());
        plan.push(with_to(item, to));
    }
    // A run whose project row is gone is counted here as well: the delete clears it.
    let trashed: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM runs r LEFT JOIN projects p ON p.id = r.project_id \
         WHERE r.{} = ? AND (r.deleted_at IS NOT NULL OR p.id IS NULL OR p.deleted_at IS NOT NULL)",
        s.pin
    ))
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    if trashed > 0 {
        plan.push(
            ImpactItem::new(ImpactKind::Run, "trashed", "Sessions in the Trash", ImpactAction::Clear)
                .detail("accountImpact.trashedRuns")
                .param("count", trashed.to_string()),
        );
    }
    Ok(())
}

/// Schedules pinned to the account: one row each (they follow their Project after the
/// delete), one for those in the Trash or of a project in the Trash. No next-run time:
/// it moves at each firing and would change the plan between preview and delete.
async fn schedule_items(conn: &mut SqliteConnection, s: &Spec, id: &str, plan: &mut ImpactPlan) -> Result<(), String> {
    let pinned: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT sc.id, sc.name, sc.project_id FROM schedules sc JOIN projects p ON p.id = sc.project_id \
         WHERE sc.account_id = ? AND sc.engine = ? AND sc.deleted_at IS NULL AND p.deleted_at IS NULL \
         ORDER BY p.name COLLATE NOCASE, sc.name COLLATE NOCASE, sc.id",
    )
    .bind(id)
    .bind(s.engine)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for (schedule, name, project) in pinned {
        plan.push(
            ImpactItem::new(ImpactKind::Schedule, &schedule, name, ImpactAction::Clear)
                .project(&project)
                .detail("accountImpact.schedule"),
        );
    }
    let trashed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM schedules sc LEFT JOIN projects p ON p.id = sc.project_id \
         WHERE sc.account_id = ? AND sc.engine = ? AND (sc.deleted_at IS NOT NULL OR p.id IS NULL OR p.deleted_at IS NOT NULL)",
    )
    .bind(id)
    .bind(s.engine)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    if trashed > 0 {
        plan.push(
            ImpactItem::new(ImpactKind::Schedule, "trashed", "Schedules in the Trash", ImpactAction::Clear)
                .detail("accountImpact.trashedSchedules")
                .param("count", trashed.to_string()),
        );
    }
    Ok(())
}

/// The default's hand-over, a replacement that needs a login, and what
/// follows the default (unpinned projects, their schedules).
async fn default_items(
    conn: &mut SqliteConnection,
    engine: Engine,
    s: &Spec,
    id: &str,
    label: &str,
    next: Option<&NextDefault>,
    plan: &mut ImpactPlan,
) -> Result<(), String> {
    let setting = format!("default_{}_account", s.engine);
    let name = match engine {
        Engine::Claude => "Default Claude account",
        Engine::Codex => "Default Codex account",
    };
    let item = match next {
        Some(next) => ImpactItem::new(ImpactKind::Setting, &setting, name, ImpactAction::Move { from: label.into(), to: next.label.clone() })
            .detail("accountImpact.default"),
        // `Clear` carries no `from`: the deleted label goes in a param.
        None => ImpactItem::new(ImpactKind::Setting, &setting, name, ImpactAction::Clear)
            .detail("accountImpact.defaultNone")
            .param("from", label),
    };
    plan.push(item.param("engine", engine_name(engine)));
    if let Some(next) = next.filter(|n| n.status != STATUS_READY) {
        plan.push(
            ImpactItem::new(ImpactKind::Account, &next.id, &next.label, ImpactAction::Notice { reason_key: "accountImpact.needsLogin".into() })
                .detail("accountImpact.needsLoginRow"),
        );
    }
    // Live projects whose pin is unset, blank or names no account (CG-01:
    // those follow the default), not counting the ones pinned to `id`.
    let follows = format!(
        "p.deleted_at IS NULL AND (p.{pin} IS NULL OR TRIM(p.{pin}) = '' OR NOT EXISTS (SELECT 1 FROM {table} a WHERE a.id = p.{pin}))",
        pin = s.pin,
        table = s.table
    );
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM projects p WHERE {follows}"))
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;
    // Schedules that may fire on the new default: a NULL engine means the
    // default engine at fire time, so it is counted as "may use". One pinned to a
    // live account is not ([`schedule_items`] names those pinned to `id`).
    let m: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM schedules sc JOIN projects p ON p.id = sc.project_id \
         WHERE sc.deleted_at IS NULL AND sc.enabled = 1 AND sc.proposed = 0 \
         AND (sc.engine = ? OR sc.engine IS NULL) AND (({follows}) OR (p.deleted_at IS NULL AND p.{pin} = ?)) \
         AND (sc.account_id IS NULL OR TRIM(sc.account_id) = '' OR NOT EXISTS (SELECT 1 FROM {table} a WHERE a.id = sc.account_id))",
        pin = s.pin,
        table = s.table
    ))
    .bind(s.engine)
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    if n + m > 0 {
        let to = next.map(|n| n.label.as_str());
        let reason = key("followers", to);
        let item = ImpactItem::new(
            ImpactKind::Setting,
            format!("default_{}_followers", s.engine),
            "Default followers",
            ImpactAction::Notice { reason_key: reason },
        )
        .detail("accountImpact.followersRow")
        .param("n", n.to_string())
        .param("m", m.to_string())
        .param("engine", engine_name(engine));
        plan.push(with_to(item, to));
    }
    Ok(())
}

/// The engine as the UI names it.
pub(crate) fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Claude => "Claude",
        Engine::Codex => "Codex",
    }
}

/// The preview: whether a live run uses the account, then the plan.
pub(crate) async fn preview_inner(db: &Db, registry: &RunRegistry, engine: Engine, id: &str) -> Result<ImpactPlan, String> {
    let live = is_running(registry, engine, id).await;
    let mut conn = db.acquire().await.map_err(db_err)?;
    plan_delete_account(&mut conn, engine, id, live).await
}

/// Before any side effect (closing processes, logout, moving a home): a stale
/// preview changes nothing. `None` (a caller that never previewed) skips it.
/// The transaction checks again, so this is only the early guard.
pub(crate) async fn check_unchanged(db: &Db, engine: Engine, id: &str, expected: Option<&str>) -> Result<(), String> {
    if expected.is_none() {
        return Ok(());
    }
    let mut conn = db.acquire().await.map_err(db_err)?;
    let plan = plan_delete_account(&mut conn, engine, id, false).await?;
    impact::check_fingerprint(&plan, expected)
}

/// Inside the delete's transaction, before its first write: the plan again,
/// refused when it differs from the preview. `live` is false: the caller has
/// just checked that no run uses the account.
pub(crate) async fn plan_in_tx(conn: &mut SqliteConnection, engine: Engine, id: &str, expected: Option<&str>) -> Result<ImpactPlan, String> {
    let plan = plan_delete_account(conn, engine, id, false).await?;
    impact::ensure_applicable(&plan, expected)?;
    Ok(plan)
}

#[tauri::command]
pub async fn preview_delete_claude_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview_inner(db.inner(), registry.inner(), Engine::Claude, &id).await
}

#[tauri::command]
pub async fn preview_delete_codex_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview_inner(db.inner(), registry.inner(), Engine::Codex, &id).await
}

#[cfg(test)]
#[path = "account_delete_impact_tests.rs"]
mod tests;
