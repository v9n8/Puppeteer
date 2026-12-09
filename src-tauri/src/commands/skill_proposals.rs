//! Skill and rule changes an agent asked for in a turn nobody watches (migrations 0039,
//! 0042, `sidecar-mcp/lib/skill-proposals.mjs`). The built-in MCP server parks those
//! calls in `skill_proposals` (`kind` = skill | rule) instead of writing the library; the
//! user reviews them under Library › Skills / Library › Rules › Pending approval.
//!
//! - [`set`]: `start_run` records whether a session started unattended, which the
//!   sidecar reads (with `runs.role = 'worker'`) to decide.
//! - Approving runs `sidecar-mcp/apply-skill-proposal.mjs`: the same store write a
//!   watched turn makes, after scanning the content again (`lib/skill-scan.mjs`), so
//!   there is one write path and one scan. Then the projects that use the skill or rule
//!   are re-linked ([`sync_skill_to_projects`], [`sync_rule_to_projects`]).
//! - Listing is remote-callable; approve / reject are local-only (`remote/guard.rs`).
//! - Not in settings backups: a pending change means nothing on another machine.

use crate::commands::rules::sync_rule_to_projects;
use crate::commands::runs::StartRunPayload;
use crate::commands::skills::{read_skill_md, sync_skill_to_projects};
use crate::db::Db;
use crate::procs::HideConsole;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::path::{Component, Path};
use std::time::Duration;
use tauri::{AppHandle, State};

/// The apply script, beside the built-in MCP server's `index.mjs`.
pub const APPLY_SCRIPT: &str = "apply-skill-proposal.mjs";
const APPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// A file larger than this is not shown as the "current" side of a diff.
const MAX_CURRENT_BYTES: u64 = 1024 * 1024;
/// Wait before the second try of [`set`].
const MARK_RETRY_DELAY: Duration = Duration::from_millis(200);

/// One pending change, with what it would replace.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SkillProposal {
    pub id: String,
    /// skill | rule
    pub kind: String,
    /// create | update | delete | write_file | delete_file (a rule: the first three)
    pub action: String,
    /// The skill or rule it changes.
    pub skill_id: Option<String>,
    /// The skill's or rule's name now (None for a create, or when it is gone).
    pub skill_name: Option<String>,
    /// The tool's arguments as the agent sent them (None = not sent).
    pub name: Option<String>,
    pub description: Option<String>,
    pub target: Option<String>,
    pub path: Option<String>,
    pub content: Option<String>,
    pub run_id: Option<String>,
    /// That session's title (None once it is gone).
    pub run_title: Option<String>,
    pub created_at: String,
    /// The text the change replaces or removes: SKILL.md, the file at `path`, or the rule file.
    pub current: Option<String>,
}

/// Record whether the session being started is unattended (on every fresh start).
///
/// Fails closed: when the flag of an unattended start cannot be written (tried twice),
/// the start is refused, since its skill writes would otherwise go straight to the
/// library. A watched start goes on: a value left from an earlier start can only make
/// it propose.
pub(crate) async fn set(db: &Db, payload: &StartRunPayload) -> Result<(), String> {
    let mut error = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(MARK_RETRY_DELAY).await;
        }
        let res = sqlx::query("UPDATE runs SET unattended = ? WHERE id = ?")
            .bind(payload.unattended)
            .bind(&payload.run_id)
            .execute(db)
            .await;
        match res {
            Ok(_) => return Ok(()),
            Err(e) => error = e.to_string(),
        }
    }
    tracing::warn!(event = "run_unattended_mark_failed", run_id = %payload.run_id, unattended = payload.unattended, error = %error);
    if payload.unattended {
        return Err(format!("Could not record that this session runs unattended, so it was not started: {error}"));
    }
    Ok(())
}

/// `rel` inside `source`, read only when it stays there once links are followed.
fn read_inside(source: &str, rel: &str) -> Option<String> {
    let rel = Path::new(rel);
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let base = std::fs::canonicalize(source).ok()?;
    let file = std::fs::canonicalize(base.join(rel)).ok()?;
    let meta = std::fs::metadata(&file).ok()?;
    if !file.starts_with(&base) || !meta.is_file() || meta.len() > MAX_CURRENT_BYTES {
        return None;
    }
    std::fs::read_to_string(file).ok()
}

/// A rule's source file (a file, not a folder), when it is not too large to show.
fn read_rule_file(source: &str) -> Option<String> {
    let meta = std::fs::metadata(source).ok()?;
    if !meta.is_file() || meta.len() > MAX_CURRENT_BYTES {
        return None;
    }
    std::fs::read_to_string(source).ok()
}

fn current_text(kind: &str, action: &str, source: Option<&str>, path: Option<&str>, content_sent: bool) -> Option<String> {
    let source = source?;
    match (kind, action) {
        ("rule", "update") if content_sent => read_rule_file(source),
        ("rule", "delete") => read_rule_file(source),
        ("rule", _) => None,
        (_, "update") if content_sent => Some(read_skill_md(source)),
        (_, "delete") => Some(read_skill_md(source)),
        (_, "write_file" | "delete_file") => read_inside(source, path?),
        _ => None,
    }
}

pub(crate) async fn list(db: &Db) -> Result<Vec<SkillProposal>, String> {
    let rows = sqlx::query(
        "SELECT sp.*, COALESCE(s.name, ru.name) AS skill_name,
                COALESCE(s.source_path, ru.source_path) AS source_path, r.title AS run_title
         FROM skill_proposals sp
         LEFT JOIN skills s ON sp.kind = 'skill' AND s.id = sp.skill_id
         LEFT JOIN rules ru ON sp.kind = 'rule' AND ru.id = sp.skill_id
         LEFT JOIN runs r ON r.id = sp.run_id
         ORDER BY sp.created_at, sp.rowid",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| {
            let kind: String = row.get("kind");
            let action: String = row.get("action");
            let path: Option<String> = row.get("path");
            let content: Option<String> = row.get("content");
            let source: Option<String> = row.get("source_path");
            let current = current_text(&kind, &action, source.as_deref(), path.as_deref(), content.is_some());
            SkillProposal {
                id: row.get("id"),
                kind,
                action,
                skill_id: row.get("skill_id"),
                skill_name: row.get("skill_name"),
                name: row.get("name"),
                description: row.get("description"),
                target: row.get("target"),
                path,
                content,
                run_id: row.get("run_id"),
                run_title: row.get("run_title"),
                created_at: row.get("created_at"),
                current,
            }
        })
        .collect())
}

/// What the apply script printed.
#[derive(Debug, Deserialize)]
struct Applied {
    ok: bool,
    /// skill | rule (missing from a script older than migration 0042: skill)
    kind: Option<String>,
    action: Option<String>,
    skill_id: Option<String>,
    error: Option<String>,
}

/// The result of an approve: the skill or rule it changed, and the projects that failed to re-link.
#[derive(Debug, Serialize, PartialEq)]
pub struct Approved {
    pub action: String,
    pub skill_id: Option<String>,
    pub failures: Vec<String>,
}

async fn run_apply(node: &str, script: &Path, db_path: &Path, id: &str) -> Result<Applied, String> {
    use crate::runs::sidecar::{augment_command_path, detach_sidecar_process_group};
    if !script.is_file() {
        return Err(format!("{APPLY_SCRIPT} not found at {}", script.display()));
    }
    let mut cmd = tokio::process::Command::new(node);
    cmd.hide_console();
    cmd.arg(script).arg(id).env("PUPPETEER_DB_PATH", db_path);
    augment_command_path(&mut cmd);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);
    let output = tokio::time::timeout(APPLY_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("applying the change took more than {} s", APPLY_TIMEOUT.as_secs()))?
        .map_err(|e| format!("could not run {node}: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last = stdout.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
    serde_json::from_str(last).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr.lines().rev().take(3).collect::<Vec<_>>().join(" / ");
        format!("applying the change failed: {tail}")
    })
}

/// Apply proposal `id` with `node` running `script` on the DB at `db_path`, then re-link
/// the projects of a skill or rule that is still there. A refused or failed apply keeps the row.
pub(crate) async fn approve_with(db: &Db, node: &str, script: &Path, db_path: &Path, id: &str) -> Result<Approved, String> {
    let applied = run_apply(node, script, db_path, id).await?;
    if !applied.ok {
        return Err(applied.error.unwrap_or_else(|| "applying the change failed".to_string()));
    }
    let kind = applied.kind.unwrap_or_else(|| "skill".to_string());
    let action = applied.action.unwrap_or_default();
    // A rule create is applied nowhere yet, and the store already unlinks a deleted rule.
    // An update refreshes Codex's copy (and a renamed rule's links) now, not on a re-apply.
    let failures = match (kind.as_str(), action.as_str(), &applied.skill_id) {
        ("skill", "update" | "write_file" | "delete_file", Some(skill_id)) => {
            sync_skill_to_projects(db, skill_id).await.map_err(|e| e.to_string())?
        }
        ("rule", "update", Some(rule_id)) => sync_rule_to_projects(db, rule_id).await.map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    tracing::info!(event = "skill_proposal_approved", id = %id, kind = %kind, action = %action, skill_id = ?applied.skill_id);
    Ok(Approved { action, skill_id: applied.skill_id, failures })
}

async fn node_path(db: &Db) -> String {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'node_path'")
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Remote-callable, read-only: the pending skill and rule changes, oldest first.
#[tauri::command]
pub async fn skill_proposals_list(db: State<'_, Db>) -> Result<Vec<SkillProposal>, String> {
    list(db.inner()).await
}

/// Local-only: apply a pending change to the skill or rule library.
#[tauri::command]
pub async fn skill_proposal_approve(app: AppHandle, db: State<'_, Db>, id: String) -> Result<Approved, String> {
    use crate::runs::sidecar::{resolve_db_path, resolve_mcp_script, resolve_node_bin};
    let node = resolve_node_bin(&node_path(db.inner()).await);
    approve_with(db.inner(), &node, &resolve_mcp_script(&app, APPLY_SCRIPT), &resolve_db_path(&app), &id).await
}

/// Drop proposal `id` without applying it.
pub(crate) async fn reject(db: &Db, id: &str) -> Result<(), String> {
    let done = sqlx::query("DELETE FROM skill_proposals WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if done.rows_affected() == 0 {
        return Err("This change is no longer pending.".to_string());
    }
    tracing::info!(event = "skill_proposal_rejected", id = %id);
    Ok(())
}

/// Local-only: drop a pending change without applying it.
#[tauri::command]
pub async fn skill_proposal_reject(db: State<'_, Db>, id: String) -> Result<(), String> {
    reject(db.inner(), &id).await
}

#[cfg(test)]
#[path = "skill_proposals_tests.rs"]
mod tests;
