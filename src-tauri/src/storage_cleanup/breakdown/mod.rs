//! The Storage tab's table: for a filter (engine, project, time window), what
//! each kind of data takes, grouped by how a cleanup of it would go. Read
//! only: nothing is written, and the selective cleanup plans again itself.
//!
//! Each byte is in one row at most, so the totals are plain sums: a session in
//! History owns its files (Sessions rows), one in the Trash owns its files (the
//! Trash row), the sidecars' temp folder is not an unlinked transcript, and an
//! account folder's row leaves out the transcripts the engine rows count.
//!
//! A filter this row's data has no dimension for (no project for app logs, no
//! engine for the database…) disables the row: it is not sized and never
//! selectable, so "clean project X" can never touch shared data.

mod clean;
mod filter;
mod orphans;
mod sessions;
mod snapshots;
mod unlinked;

pub(super) use orphans::unused_snapshot_blobs;

pub use clean::clean_storage_selection;
pub use filter::{Scope, StorageFilter, Window, ENGINE_CLAUDE, ENGINE_CODEX};

use super::stats::{account_sizes, codex_accounts_size, database_size};
use super::{Ctx, CAT_APP_LOGS, CAT_DELETED_ACCOUNTS, CAT_SIDECAR_JUNK, CAT_TASK_ORPHANS, CAT_TRASH, CAT_WORKTREES};
use crate::db::Db;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, State};

// Group and row ids are stable: the frontend and the selective cleanup use them.

/// Sessions in History, moved to the Trash when cleaned.
pub const GROUP_SESSIONS: &str = "sessions";
/// Data no session in History owns, deleted for good when cleaned (the Trash
/// row: purged).
pub const GROUP_NOT_LINKED: &str = "not_linked";
/// Shown for context, never cleaned here.
pub const GROUP_SHOWN_ONLY: &str = "shown_only";

pub const ROW_CLAUDE_SESSIONS: &str = "claude_sessions";
pub const ROW_CODEX_SESSIONS: &str = "codex_sessions";
/// Claude transcripts no run owns, in `~/.claude/projects` and every account.
pub const ROW_CLAUDE_UNLINKED: &str = "claude_unlinked";
/// Codex rollouts no run owns, in `~/.codex/sessions` and every account home.
pub const ROW_CODEX_UNLINKED: &str = "codex_unlinked";
/// `<app data>/pastes/<id>/` and `<project>/.puppeteer/runs/<id>/` with no run.
pub const ROW_ORPHAN_ATTACHMENTS: &str = "orphan_attachments";
/// Rewind snapshot blobs no `ok` snapshot needs.
pub const ROW_ORPHAN_SNAPSHOTS: &str = "orphan_snapshots";
pub const ROW_DATABASE: &str = "database";
/// Managed Claude accounts without their transcripts.
pub const ROW_ACCOUNT_OTHER: &str = "account_other";
/// Managed Codex accounts without their rollouts.
pub const ROW_CODEX_ACCOUNTS: &str = "codex_accounts";
// The other rows reuse the auto-clean's category ids: `puppeteer_task_orphans`,
// `sidecar_junk`, `deleted_accounts`, `app_logs`, `trash`, `worktrees`.

/// Why a row is disabled: a project filter is set and its data has no project.
pub const NO_PROJECT: &str = "no_project";
/// Why a row is disabled: an engine filter is set and its data has no engine.
pub const NO_ENGINE: &str = "no_engine";

/// A file changed this recently may still be in use (a CLI writing, a paste
/// whose run is not saved yet): kept, whatever the window.
pub(super) const FRESH: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: &'static str,
    pub size_bytes: u64,
    pub file_count: u64,
    /// False while a filter is set that the row's data has no dimension for;
    /// its size is then not computed.
    pub enabled: bool,
    /// [`NO_PROJECT`] | [`NO_ENGINE`] while disabled.
    pub disabled_reason: Option<&'static str>,
    /// The size is an estimate.
    pub estimated: bool,
    /// Items that match the filter but a cleanup keeps; not in the size.
    pub kept_items: u64,
    /// Why, as reason ids in alphabetical order joined by commas.
    pub kept_reason: Option<String>,
}

impl Row {
    fn new(id: &'static str) -> Self {
        Self { id, size_bytes: 0, file_count: 0, enabled: true, disabled_reason: None, estimated: false, kept_items: 0, kept_reason: None }
    }

    fn disabled(id: &'static str, reason: &'static str) -> Self {
        Self { enabled: false, disabled_reason: Some(reason), ..Self::new(id) }
    }

    fn add(&mut self, (bytes, files): (u64, u64)) {
        self.size_bytes += bytes;
        self.file_count += files;
    }

    fn keep(&mut self, reason: &str) {
        self.kept_items += 1;
        self.add_reasons(reason);
    }

    fn merge(&mut self, other: Row) {
        self.add((other.size_bytes, other.file_count));
        self.estimated |= other.estimated;
        self.kept_items += other.kept_items;
        if let Some(reasons) = &other.kept_reason {
            self.add_reasons(reasons);
        }
    }

    fn add_reasons(&mut self, reasons: &str) {
        let all: BTreeSet<&str> = self.kept_reason.as_deref().into_iter().chain([reasons]).flat_map(|r| r.split(',')).collect();
        self.kept_reason = Some(all.into_iter().collect::<Vec<_>>().join(","));
    }
}

#[derive(Debug, Serialize)]
pub struct Group {
    pub id: &'static str,
    pub rows: Vec<Row>,
}

#[derive(Debug, Serialize)]
pub struct StorageBreakdown {
    pub groups: Vec<Group>,
    pub total_bytes: u64,
    pub total_files: u64,
    /// Where run logs and fetched issue / PR files are, for the rows' location hints.
    pub data_root: crate::data_root::StorageLocations,
}

/// The engine a row's data belongs to.
#[derive(Clone, Copy)]
enum Engine {
    /// Shared by both (or by none).
    None,
    Of(&'static str),
    /// Each item has its own.
    Each,
}

struct Spec {
    id: &'static str,
    group: &'static str,
    /// Each item belongs to a project.
    project: bool,
    engine: Engine,
}

const fn spec(id: &'static str, group: &'static str, project: bool, engine: Engine) -> Spec {
    Spec { id, group, project, engine }
}

/// Every row, in table order.
const SPECS: &[Spec] = &[
    spec(ROW_CLAUDE_SESSIONS, GROUP_SESSIONS, true, Engine::Of(ENGINE_CLAUDE)),
    spec(ROW_CODEX_SESSIONS, GROUP_SESSIONS, true, Engine::Of(ENGINE_CODEX)),
    spec(ROW_CLAUDE_UNLINKED, GROUP_NOT_LINKED, true, Engine::Of(ENGINE_CLAUDE)),
    spec(ROW_CODEX_UNLINKED, GROUP_NOT_LINKED, true, Engine::Of(ENGINE_CODEX)),
    spec(ROW_ORPHAN_ATTACHMENTS, GROUP_NOT_LINKED, false, Engine::None),
    spec(ROW_ORPHAN_SNAPSHOTS, GROUP_NOT_LINKED, false, Engine::None),
    spec(CAT_TASK_ORPHANS, GROUP_NOT_LINKED, true, Engine::None),
    spec(CAT_SIDECAR_JUNK, GROUP_NOT_LINKED, false, Engine::Of(ENGINE_CLAUDE)),
    spec(CAT_DELETED_ACCOUNTS, GROUP_NOT_LINKED, false, Engine::Of(ENGINE_CLAUDE)),
    spec(CAT_APP_LOGS, GROUP_NOT_LINKED, false, Engine::None),
    spec(CAT_TRASH, GROUP_NOT_LINKED, true, Engine::Each),
    spec(ROW_DATABASE, GROUP_SHOWN_ONLY, false, Engine::None),
    spec(ROW_ACCOUNT_OTHER, GROUP_SHOWN_ONLY, false, Engine::Of(ENGINE_CLAUDE)),
    spec(ROW_CODEX_ACCOUNTS, GROUP_SHOWN_ONLY, false, Engine::Of(ENGINE_CODEX)),
    spec(CAT_WORKTREES, GROUP_SHOWN_ONLY, false, Engine::None),
];

enum Need {
    Disabled(&'static str),
    /// Another engine's data: nothing matches.
    Nothing,
    Scan,
}

fn need(spec: &Spec, scope: &Scope) -> Need {
    if scope.project_id.is_some() && !spec.project {
        return Need::Disabled(NO_PROJECT);
    }
    match (spec.engine, scope.engine.as_deref()) {
        (_, None) | (Engine::Each, _) => Need::Scan,
        (Engine::None, Some(_)) => Need::Disabled(NO_ENGINE),
        (Engine::Of(own), Some(wanted)) if own == wanted => Need::Scan,
        (Engine::Of(_), Some(_)) => Need::Nothing,
    }
}

/// The Storage tab's table. Read-only, so open to Remote Control.
#[tauri::command]
pub async fn get_storage_breakdown(app: AppHandle, db: State<'_, Db>, filter: StorageFilter) -> Result<StorageBreakdown, String> {
    let scope = Scope::parse(&filter)?;
    let ctx = super::commands::context(&app, db.inner(), super::DEFAULT_DAYS)?;
    breakdown(&ctx, &scope).await
}

pub async fn breakdown(ctx: &Ctx, scope: &Scope) -> Result<StorageBreakdown, String> {
    let scans: HashSet<&str> = SPECS.iter().filter(|s| matches!(need(s, scope), Need::Scan)).map(|s| s.id).collect();
    let scan = |id: &str| scans.contains(id);
    let fresh = SystemTime::from(ctx.now) - FRESH;
    let window = scope.window;

    // The database first; the folders are walked off the async runtime.
    let sessions = if scan(ROW_CLAUDE_SESSIONS) || scan(ROW_CODEX_SESSIONS) { Some(sessions::load(&ctx.db).await?) } else { None };
    let unlinked_rows = scan(ROW_CLAUDE_UNLINKED) || scan(ROW_CODEX_UNLINKED);
    let links = if unlinked_rows { unlinked::Links::load(&ctx.db).await? } else { Default::default() };
    let owner = if unlinked_rows { unlinked::Owner::load(&ctx.db, scope.project_id.as_deref()).await? } else { None };
    let accounts = claude_accounts(&ctx.db).await?;
    let codex_homes = crate::commands::codex_accounts::account_homes(&ctx.db).await;
    let snapshot_rows = scan(ROW_CLAUDE_SESSIONS) || scan(ROW_CODEX_SESSIONS) || scan(ROW_ORPHAN_SNAPSHOTS);
    let manifests: Vec<(String, String)> = if snapshot_rows {
        sqlx::query_as("SELECT run_id, manifest_sha FROM run_snapshots WHERE status = 'ok' AND manifest_sha IS NOT NULL")
            .fetch_all(&ctx.db)
            .await
            .map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };

    let mut rows: HashMap<&'static str, Row> = HashMap::new();
    let (app_data, home, temp, scope_copy) = (ctx.app_data.clone(), ctx.home.clone(), ctx.temp.clone(), scope.clone());
    let scanned: Vec<Row> = tokio::task::spawn_blocking(move || {
        let scope = &scope_copy;
        let scan = |id: &str| matches!(SPECS.iter().find(|s| s.id == id).map(|s| need(s, scope)), Some(Need::Scan));
        let mut out = Vec::new();
        let claude = claude_stores(home.as_ref(), &accounts);
        let codex = codex_roots(home.as_ref(), &codex_homes);
        let rollouts = (scan(ROW_CODEX_SESSIONS) || scan(ROW_CODEX_UNLINKED)).then(|| unlinked::Rollouts::read(&codex));
        let snapshots = snapshot_rows.then(|| snapshots::SnapshotUse::read(&app_data.join("snapshots"), manifests));
        if let Some(sessions) = &sessions {
            let stores = sessions::Stores { app_data: &app_data, claude: &claude, rollouts: rollouts.as_ref(), snapshots: snapshots.as_ref() };
            for (id, engine) in [(ROW_CLAUDE_SESSIONS, ENGINE_CLAUDE), (ROW_CODEX_SESSIONS, ENGINE_CODEX)] {
                if scan(id) {
                    out.push(sessions::row(id, engine, sessions, scope, &stores));
                }
            }
        }
        if scan(ROW_CLAUDE_UNLINKED) {
            out.push(unlinked::claude_row(&claude, &super::sidecar_junk::temp_slugs(&temp), &links, scope, owner.as_ref(), fresh));
        }
        if let Some(rollouts) = rollouts.as_ref().filter(|_| scan(ROW_CODEX_UNLINKED)) {
            out.push(unlinked::codex_row(rollouts, &links, scope, owner.as_ref(), fresh));
        }
        if let Some(snapshots) = snapshots.as_ref().filter(|_| scan(ROW_ORPHAN_SNAPSHOTS)) {
            out.push(orphans::unused_snapshots_row(snapshots, scope.window, fresh));
        }
        if scan(ROW_DATABASE) {
            out.push(sized(ROW_DATABASE, database_size(&app_data)));
        }
        if scan(ROW_ACCOUNT_OTHER) {
            out.push(sized(ROW_ACCOUNT_OTHER, account_sizes(&app_data.join("claude-accounts"), &accounts).1));
        }
        if scan(ROW_CODEX_ACCOUNTS) {
            out.push(sized(ROW_CODEX_ACCOUNTS, codex_accounts_size(&app_data)));
        }
        if scan(CAT_WORKTREES) {
            out.push(sized(CAT_WORKTREES, super::fs_safe::size_of(&app_data.join("worktrees"))));
        }
        out
    })
    .await
    .map_err(|e| e.to_string())?;
    rows.extend(scanned.into_iter().map(|row| (row.id, row)));

    if scan(ROW_ORPHAN_ATTACHMENTS) {
        rows.insert(ROW_ORPHAN_ATTACHMENTS, orphans::attachments_row(ctx, window, fresh).await?);
    }
    if scan(CAT_TASK_ORPHANS) {
        rows.insert(CAT_TASK_ORPHANS, orphans::tasks_row(ctx, scope).await?);
    }
    if scan(CAT_SIDECAR_JUNK) {
        rows.insert(CAT_SIDECAR_JUNK, orphans::junk_row(ctx, window).await?);
    }
    if scan(CAT_DELETED_ACCOUNTS) {
        rows.insert(CAT_DELETED_ACCOUNTS, orphans::accounts_row(ctx, window).await?);
    }
    if scan(CAT_APP_LOGS) {
        rows.insert(CAT_APP_LOGS, orphans::logs_row(ctx, window).await?);
    }
    if scan(CAT_TRASH) {
        rows.insert(CAT_TRASH, orphans::trash_row(ctx, scope).await?);
    }
    Ok(assemble(scope, rows))
}

/// Managed Claude accounts with a config folder: (id, folder).
async fn claude_accounts(db: &Db) -> Result<Vec<(String, PathBuf)>, String> {
    let accounts: Vec<(String, String)> = sqlx::query_as("SELECT id, config_dir FROM claude_accounts").fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(accounts.into_iter().filter(|(_, d)| !d.trim().is_empty()).map(|(id, d)| (id, PathBuf::from(d))).collect())
}

fn sized(id: &'static str, size: (u64, u64)) -> Row {
    let mut row = Row::new(id);
    row.add(size);
    row
}

/// Every row in table order, grouped; a row not scanned is empty or disabled.
fn assemble(scope: &Scope, mut rows: HashMap<&'static str, Row>) -> StorageBreakdown {
    let mut groups: Vec<Group> = Vec::new();
    for spec in SPECS {
        let row = match need(spec, scope) {
            Need::Disabled(reason) => Row::disabled(spec.id, reason),
            Need::Nothing => Row::new(spec.id),
            Need::Scan => rows.remove(spec.id).unwrap_or_else(|| Row::new(spec.id)),
        };
        match groups.last_mut().filter(|g| g.id == spec.group) {
            Some(group) => group.rows.push(row),
            None => groups.push(Group { id: spec.group, rows: vec![row] }),
        }
    }
    let all = || groups.iter().flat_map(|g| g.rows.iter());
    let (total_bytes, total_files) = (all().map(|r| r.size_bytes).sum(), all().map(|r| r.file_count).sum());
    StorageBreakdown { groups, total_bytes, total_files, data_root: crate::data_root::get().storage_locations() }
}

/// Claude's `projects/` folders: `~/.claude`'s and every account's, each once.
fn claude_stores(home: Option<&PathBuf>, accounts: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let candidates = home.map(|h| h.join(".claude")).into_iter().chain(accounts.iter().map(|(_, dir)| dir.clone())).map(|c| c.join("projects"));
    once_each(candidates)
}

/// Codex rollout stores: `~/.codex/sessions` and every account home's.
fn codex_roots(home: Option<&PathBuf>, homes: &[String]) -> Vec<PathBuf> {
    let candidates = home.map(|h| h.join(".codex").join("sessions")).into_iter().chain(homes.iter().map(|h| PathBuf::from(h).join("sessions")));
    once_each(candidates)
}

/// The folders that exist, a folder reached twice (a link) once.
fn once_each(candidates: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    candidates.filter(|dir| dir.is_dir() && seen.insert(super::accounts::canonical(dir))).collect()
}

#[cfg(test)]
mod tests;
