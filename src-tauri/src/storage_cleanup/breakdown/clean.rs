//! The Storage tab's cleanup: only the chosen rows, within the filter. It
//! plans again with the table's own code when called (the numbers the
//! frontend showed are never trusted), checks each item again just before it
//! goes, and removes each kind the way its owner does: sessions go to the
//! Trash (`trash_run_tree`), Trash entries are purged (`trash::purge`), files
//! go through `fs_safe`, snapshot blobs through the snapshot store.
//!
//! Local-only for Remote Control (`remote::guard`); one cleanup at a time
//! ([`LOCK`], shared with the auto-clean).

use super::filter::{Scope, StorageFilter};
use super::sessions::{self, active_at_sql, in_row, KEPT_TREE};
use super::unlinked::{self, claude_linked, Found, Links, Owner, Rollouts, KEPT_RECENT};
use super::{need, orphans, Need, Spec, ENGINE_CLAUDE, ENGINE_CODEX, FRESH, GROUP_SHOWN_ONLY, SPECS};
use super::{ROW_CLAUDE_SESSIONS, ROW_CLAUDE_UNLINKED, ROW_CODEX_SESSIONS, ROW_CODEX_UNLINKED, ROW_ORPHAN_ATTACHMENTS, ROW_ORPHAN_SNAPSHOTS};
use crate::commands::run_keep::keep_reason_sql;
use crate::db::Db;
use crate::storage_cleanup::commands::{context, LastCleanup, BUSY, CLEANED_EVENT};
use crate::storage_cleanup::fs_safe::{newest_mtime, size_of};
use crate::storage_cleanup::{accounts, logs, remove_items, sidecar_junk, tasks, trash, Category, Ctx, Item, Target};
use crate::storage_cleanup::{CAT_APP_LOGS, CAT_DELETED_ACCOUNTS, CAT_SIDECAR_JUNK, CAT_TASK_ORPHANS, CAT_TRASH, DEFAULT_DAYS, LAST_SETTING, LOCK};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

// A refused call is `Err("<id>")` or `Err("<id>:<row id>[:<why>]")`; `busy`
// is `commands::BUSY`.

/// No row was chosen.
pub const NO_ROWS: &str = "no_rows";
/// `unknown_row:<row id>`: no such row.
pub const UNKNOWN_ROW: &str = "unknown_row";
/// `not_cleanable:<row id>`: a shown-only row.
pub const NOT_CLEANABLE: &str = "not_cleanable";
/// `row_disabled:<row id>:<no_project | no_engine>`: the filter disables it.
pub const ROW_DISABLED: &str = "row_disabled";
/// Kept at delete time: a run, a snapshot or a task uses it now.
pub const KEPT_IN_USE: &str = "in_use";
/// Kept at delete time: a session of the tree is running.
const KEPT_RUNNING: &str = "running";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KeptItems {
    pub row_id: &'static str,
    pub items: u64,
    /// `running` | `pinned` | `protected` | `archived` | `tree` (Sessions rows),
    /// `held` (Trash), `recent` | `transcript` | `in_use` (not-linked rows).
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RowErrors {
    pub row_id: &'static str,
    /// Items that could not be removed (logged with their path).
    pub items: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct SelectionOutcome {
    /// Sessions moved to the Trash (workers included).
    pub trashed_sessions: u64,
    /// Sessions purged from the Trash for good.
    pub purged_sessions: u64,
    pub deleted_files: u64,
    /// What the deleted files took. Trashed sessions free nothing yet.
    pub freed_bytes: u64,
    pub kept: Vec<KeptItems>,
    pub errors: Vec<RowErrors>,
}

/// Clean `row_ids` within `filter`. Refused with `busy` while another cleanup
/// runs. Local-only for Remote Control.
#[tauri::command]
pub async fn clean_storage_selection(app: AppHandle, db: State<'_, Db>, filter: StorageFilter, row_ids: Vec<String>) -> Result<SelectionOutcome, String> {
    let ctx = context(&app, db.inner(), DEFAULT_DAYS)?;
    let (outcome, last) = run(&LOCK, &ctx, &filter, &row_ids).await?;
    // The same notices a trash and a purge from the Trash give.
    if outcome.trashed_sessions > 0 || outcome.purged_sessions > 0 {
        crate::slack_threads::emit_all_changed(&app);
        crate::item_links::emit_changed(&app, None);
        crate::commands::runs::notify_trash_changed(&app);
    }
    let _ = app.emit(CLEANED_EVENT, &last);
    Ok(outcome)
}

/// The cleanup while holding `lock`; the result is stored and logged.
pub(super) async fn run(lock: &Mutex<()>, ctx: &Ctx, filter: &StorageFilter, row_ids: &[String]) -> Result<(SelectionOutcome, LastCleanup), String> {
    let scope = Scope::parse(filter)?;
    let specs = selected(&scope, row_ids)?;
    let Ok(_held) = lock.try_lock() else {
        return Err(BUSY.into());
    };
    // Every row is planned before anything moves: a session this call trashes
    // is never purged by the Trash row of the same call.
    let mut plans = Vec::new();
    for spec in specs {
        if matches!(need(spec, &scope), Need::Scan) {
            plans.push(plan(ctx, &scope, spec.id).await?);
        }
    }
    let mut tally = Tally::default();
    for planned in plans {
        act(ctx, &scope, planned, &mut tally).await;
    }
    let outcome = tally.outcome();
    let errors = outcome.errors.iter().map(|e| e.items).sum();
    let last = LastCleanup {
        at: ctx.now.to_rfc3339(),
        trigger: "manual".into(),
        files: outcome.deleted_files,
        bytes: outcome.freed_bytes,
        errors,
    };
    let json = serde_json::to_string(&last).map_err(|e| e.to_string())?;
    if let Err(e) = crate::commands::settings::set_setting(&ctx.db, LAST_SETTING, &json).await {
        tracing::warn!(event = "storage_cleanup_record_failed", error = %e);
    }
    tracing::info!(
        event = "storage_cleanup_done",
        trigger = "manual",
        rows = ?row_ids,
        trashed = outcome.trashed_sessions,
        purged = outcome.purged_sessions,
        files = outcome.deleted_files,
        bytes = outcome.freed_bytes,
        errors,
    );
    Ok((outcome, last))
}

/// The chosen rows, each once, in reverse table order: the Trash first, so a
/// purge never takes a worker this call trashes, and the Sessions rows last.
fn selected(scope: &Scope, row_ids: &[String]) -> Result<Vec<&'static Spec>, String> {
    if row_ids.is_empty() {
        return Err(NO_ROWS.into());
    }
    let mut picked: Vec<usize> = Vec::new();
    for id in row_ids {
        let at = SPECS.iter().position(|s| s.id == id).ok_or_else(|| format!("{UNKNOWN_ROW}:{id}"))?;
        let spec = &SPECS[at];
        if spec.group == GROUP_SHOWN_ONLY {
            return Err(format!("{NOT_CLEANABLE}:{id}"));
        }
        if let Need::Disabled(reason) = need(spec, scope) {
            return Err(format!("{ROW_DISABLED}:{id}:{reason}"));
        }
        if !picked.contains(&at) {
            picked.push(at);
        }
    }
    picked.sort_unstable_by(|a, b| b.cmp(a));
    Ok(picked.into_iter().map(|at| &SPECS[at]).collect())
}

/// What one row would do, decided at call time.
struct Plan {
    id: &'static str,
    work: Work,
    /// Kept by the planner: reason → items.
    kept: Vec<(String, u64)>,
}

enum Work {
    /// Session trees of one engine, by their conductor (or lone session).
    Sessions { engine: &'static str, roots: Vec<String> },
    /// Trash entries, purged like the Trash screen does.
    Trash(Vec<Item>),
    /// Files and folders, each checked again by `check` just before it goes.
    Files { items: Vec<Item>, check: Check },
    /// Unlinked transcripts; their links are checked again before they go.
    Unlinked { found: Vec<Found>, rollouts: Option<Rollouts> },
    /// Snapshot blobs by sha, removed by the snapshot store.
    Blobs(Vec<String>),
}

/// What a file's owner is checked for again just before it goes.
enum Check {
    Nothing,
    /// The folder is named after a run, which must still not exist.
    NoRun,
    /// A task file no run must point at.
    NoTaskUser,
}

async fn plan(ctx: &Ctx, scope: &Scope, id: &'static str) -> Result<Plan, String> {
    let fresh = SystemTime::from(ctx.now) - FRESH;
    let window = scope.window;
    let files = |category: Category, reason: &str, check: Check| Plan {
        id,
        kept: if category.kept_items > 0 { vec![(reason.to_string(), category.kept_items)] } else { Vec::new() },
        work: Work::Files { items: category.items, check },
    };
    Ok(match id {
        ROW_CLAUDE_SESSIONS | ROW_CODEX_SESSIONS => {
            let engine = if id == ROW_CLAUDE_SESSIONS { ENGINE_CLAUDE } else { ENGINE_CODEX };
            let loaded = sessions::load(&ctx.db).await?;
            let pick = sessions::pick(engine, &loaded, scope);
            let mut kept: BTreeMap<&str, u64> = BTreeMap::new();
            for reason in pick.kept {
                *kept.entry(reason).or_default() += 1;
            }
            let roots = pick.roots.into_iter().map(str::to_string).collect();
            Plan { id, work: Work::Sessions { engine, roots }, kept: kept.into_iter().map(|(r, n)| (r.to_string(), n)).collect() }
        }
        ROW_CLAUDE_UNLINKED => {
            let links = Links::load(&ctx.db).await?;
            let owner = Owner::load(&ctx.db, scope.project_id.as_deref()).await?;
            let stores = super::claude_stores(ctx.home.as_ref(), &super::claude_accounts(&ctx.db).await?);
            let skip = sidecar_junk::temp_slugs(&ctx.temp);
            let scope = scope.clone();
            let found = tokio::task::spawn_blocking(move || unlinked::claude_found(&stores, &skip, &links, &scope, owner.as_ref()))
                .await
                .map_err(|e| e.to_string())?;
            unlinked_plan(id, found, None, fresh)
        }
        ROW_CODEX_UNLINKED => {
            let links = Links::load(&ctx.db).await?;
            let owner = Owner::load(&ctx.db, scope.project_id.as_deref()).await?;
            let roots = super::codex_roots(ctx.home.as_ref(), &crate::commands::codex_accounts::account_homes(&ctx.db).await);
            let scope = scope.clone();
            let (rollouts, found) = tokio::task::spawn_blocking(move || {
                let rollouts = Rollouts::read(&roots);
                let found = unlinked::codex_found(&rollouts, &links, &scope, owner.as_ref());
                (rollouts, found)
            })
            .await
            .map_err(|e| e.to_string())?;
            unlinked_plan(id, found, Some(rollouts), fresh)
        }
        ROW_ORPHAN_ATTACHMENTS => {
            let [mut pasted, folders] = orphans::attachments(ctx, window, fresh).await?;
            pasted.items.extend(folders.items);
            pasted.kept_items += folders.kept_items;
            files(pasted, KEPT_RECENT, Check::NoRun)
        }
        ROW_ORPHAN_SNAPSHOTS => {
            let manifests: Vec<(String, String)> =
                sqlx::query_as("SELECT run_id, manifest_sha FROM run_snapshots WHERE status = 'ok' AND manifest_sha IS NOT NULL")
                    .fetch_all(&ctx.db)
                    .await
                    .map_err(|e| e.to_string())?;
            let store = ctx.app_data.join("snapshots");
            let (blobs, recent) = tokio::task::spawn_blocking(move || {
                let used = super::snapshots::SnapshotUse::read(&store, manifests);
                orphans::unused_snapshots(&used, window, fresh)
            })
            .await
            .map_err(|e| e.to_string())?;
            let shas = blobs.iter().filter_map(|(path, _)| path.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
            let kept = if recent > 0 { vec![(KEPT_RECENT.to_string(), recent)] } else { Vec::new() };
            Plan { id, work: Work::Blobs(shas), kept }
        }
        CAT_TASK_ORPHANS => files(tasks::plan_with(ctx, window, scope.project_id.as_deref()).await?, "", Check::NoTaskUser),
        CAT_SIDECAR_JUNK => files(sidecar_junk::plan_with(ctx, window).await?, "", Check::Nothing),
        CAT_DELETED_ACCOUNTS => files(accounts::plan_with(ctx, window).await?, orphans::KEPT_TRANSCRIPT, Check::Nothing),
        CAT_APP_LOGS => files(logs::plan_with(ctx, window).await?, "", Check::Nothing),
        CAT_TRASH => {
            let planned = trash::plan_with(ctx, scope.clone()).await?;
            let kept = if planned.kept_items > 0 { vec![(orphans::KEPT_HELD.to_string(), planned.kept_items)] } else { Vec::new() };
            Plan { id, work: Work::Trash(planned.items), kept }
        }
        other => return Err(format!("{NOT_CLEANABLE}:{other}")),
    })
}

/// Unlinked transcripts, less those written at or after `fresh`.
fn unlinked_plan(id: &'static str, found: Vec<Found>, rollouts: Option<Rollouts>, fresh: SystemTime) -> Plan {
    let (recent, found): (Vec<Found>, Vec<Found>) = found.into_iter().partition(|f| f.changed.is_some_and(|t| t >= fresh));
    let kept = if recent.is_empty() { Vec::new() } else { vec![(KEPT_RECENT.to_string(), recent.len() as u64)] };
    Plan { id, work: Work::Unlinked { found, rollouts }, kept }
}

#[derive(Default)]
struct Tally {
    outcome: SelectionOutcome,
    kept: BTreeMap<(&'static str, String), u64>,
    errors: BTreeMap<&'static str, u64>,
}

impl Tally {
    fn keep(&mut self, row: &'static str, reason: &str, items: u64) {
        if items > 0 {
            *self.kept.entry((row, reason.to_string())).or_default() += items;
        }
    }

    fn fail(&mut self, row: &'static str, items: u64) {
        if items > 0 {
            *self.errors.entry(row).or_default() += items;
        }
    }

    fn removed(&mut self, row: &'static str, files: u64, bytes: u64, errors: u64) {
        self.outcome.deleted_files += files;
        self.outcome.freed_bytes += bytes;
        self.fail(row, errors);
    }

    fn outcome(self) -> SelectionOutcome {
        let mut outcome = self.outcome;
        outcome.kept = self.kept.into_iter().map(|((row_id, reason), items)| KeptItems { row_id, items, reason }).collect();
        outcome.errors = self.errors.into_iter().map(|(row_id, items)| RowErrors { row_id, items }).collect();
        outcome
    }
}

async fn act(ctx: &Ctx, scope: &Scope, planned: Plan, tally: &mut Tally) {
    let id = planned.id;
    for (reason, items) in &planned.kept {
        tally.keep(id, reason, *items);
    }
    match planned.work {
        Work::Sessions { engine, roots } => {
            let now = chrono::Utc::now().to_rfc3339();
            for root in roots {
                trash_tree(ctx, scope, id, engine, &root, &now, tally).await;
            }
        }
        Work::Trash(items) => {
            for item in items {
                match trash::purge(ctx, &item.target).await {
                    Ok(runs) => {
                        tally.outcome.purged_sessions += runs as u64;
                        tally.removed(id, item.files, item.bytes, 0);
                    }
                    Err(error) => {
                        tally.fail(id, 1);
                        tracing::warn!(event = "storage_cleanup_item_failed", category = id, path = %item.target.describe(), error = %error);
                    }
                }
            }
        }
        Work::Files { items, check } => {
            let users = match users(ctx, &check).await {
                Ok(users) => users,
                Err(error) => {
                    tracing::warn!(event = "storage_cleanup_item_failed", category = id, error = %error);
                    tally.fail(id, items.len() as u64);
                    return;
                }
            };
            remove(id, items, move |path| match check {
                Check::Nothing => false,
                Check::NoRun => path.file_name().and_then(|n| n.to_str()).is_none_or(|run| users.contains(run)),
                Check::NoTaskUser => users.contains(path.to_string_lossy().as_ref()),
            }, tally)
            .await;
        }
        Work::Unlinked { found, rollouts } => {
            let links = match Links::load(&ctx.db).await {
                Ok(links) => links,
                Err(error) => {
                    tracing::warn!(event = "storage_cleanup_item_failed", category = id, error = %error);
                    tally.fail(id, found.len() as u64);
                    return;
                }
            };
            let linked = rollouts.as_ref().map(|r| r.linked(&links)).unwrap_or_default();
            let fresh = SystemTime::now() - FRESH;
            let mut items = Vec::new();
            for f in found {
                let still_linked = match f.rollout {
                    Some(i) => linked.contains(&i),
                    None => f.paths.first().is_some_and(|file| claude_linked(file, &links)),
                };
                if still_linked {
                    tally.keep(id, KEPT_IN_USE, 1);
                } else if f.paths.iter().filter_map(|p| newest_mtime(p)).max().is_some_and(|t| t >= fresh) {
                    tally.keep(id, KEPT_RECENT, 1);
                } else {
                    items.extend(f.paths.into_iter().filter(|p| p.symlink_metadata().is_ok()).map(|p| {
                        let size = size_of(&p);
                        Item::path(&f.root, p, size)
                    }));
                }
            }
            remove(id, items, |_| false, tally).await;
        }
        Work::Blobs(shas) => {
            if shas.is_empty() {
                return;
            }
            let count = shas.len() as u64;
            match crate::runs::snapshots::unused::remove(&ctx.db, &ctx.app_data.join("snapshots"), shas).await {
                Ok(done) => {
                    tally.keep(id, KEPT_IN_USE, done.needed);
                    tally.removed(id, done.files, done.bytes, done.errors);
                }
                Err(error) => {
                    tracing::warn!(event = "storage_cleanup_item_failed", category = id, error = %error);
                    tally.fail(id, count);
                }
            }
        }
    }
}

/// What a [`Check`] needs from the database, read just before the removal.
async fn users(ctx: &Ctx, check: &Check) -> Result<HashSet<String>, String> {
    match check {
        Check::Nothing => Ok(HashSet::new()),
        Check::NoRun => Ok(sqlx::query_scalar("SELECT id FROM runs").fetch_all(&ctx.db).await.map_err(|e| e.to_string())?.into_iter().collect()),
        Check::NoTaskUser => crate::commands::storage::try_referenced_run_paths(&ctx.db).await,
    }
}

/// Remove `items` off the async runtime, through `fs_safe`. One gone already
/// counts as nothing; one changed within the last hour, or that `in_use` says
/// is used, is kept.
async fn remove(id: &'static str, items: Vec<Item>, in_use: impl Fn(&Path) -> bool + Send + 'static, tally: &mut Tally) {
    let count = items.len() as u64;
    let done = tokio::task::spawn_blocking(move || {
        let fresh = SystemTime::now() - FRESH;
        let (mut recent, mut used) = (0, 0);
        let mut going = Vec::new();
        for item in items {
            let path: PathBuf = match &item.target {
                Target::Path { path, .. } | Target::AccountDir { path, .. } => path.clone(),
                _ => continue,
            };
            if path.symlink_metadata().is_err() {
                continue;
            }
            if in_use(&path) {
                used += 1;
            } else if newest_mtime(&path).is_some_and(|t| t >= fresh) {
                recent += 1;
            } else {
                going.push(item);
            }
        }
        (remove_items(id, going), recent, used)
    })
    .await;
    match done {
        Ok((removed, recent, used)) => {
            tally.keep(id, KEPT_RECENT, recent);
            tally.keep(id, KEPT_IN_USE, used);
            tally.removed(id, removed.files, removed.bytes, removed.errors);
        }
        Err(error) => {
            tracing::warn!(event = "storage_cleanup_category_failed", category = id, error = %error);
            tally.fail(id, count);
        }
    }
}

/// Move one tree to the Trash after checking it again: every member still in
/// the row, none kept (`run_keep`) and none live in this app.
async fn trash_tree(ctx: &Ctx, scope: &Scope, id: &'static str, engine: &str, root: &str, now: &str, tally: &mut Tally) {
    let members = match tree(&ctx.db, root).await {
        Ok(members) => members,
        Err(error) => {
            tracing::warn!(event = "storage_cleanup_item_failed", category = id, run_id = %root, error = %error);
            tally.fail(id, 1);
            return;
        }
    };
    let live = {
        let registry = ctx.registry.lock().await;
        members.iter().any(|m| registry.contains_key(&m.id))
    };
    let stays = |m: &Member| m.project_trashed || !in_row(engine, scope, &m.engine, &m.project_id, m.active_at.as_deref()) || m.kept_reason.is_some();
    if live || members.iter().any(stays) {
        for member in &members {
            let reason = member.kept_reason.as_deref().unwrap_or(if live { KEPT_RUNNING } else { KEPT_TREE });
            tally.keep(id, reason, 1);
        }
        return;
    }
    match crate::commands::runs::trash_run_tree(&ctx.db, &ctx.registry, ctx.conductor.as_ref(), root, now).await {
        Ok(ids) => tally.outcome.trashed_sessions += ids.len() as u64,
        Err(error) => {
            tracing::warn!(event = "storage_cleanup_item_failed", category = id, run_id = %root, error = %error);
            tally.fail(id, 1);
        }
    }
}

struct Member {
    id: String,
    engine: String,
    project_id: String,
    project_trashed: bool,
    active_at: Option<String>,
    kept_reason: Option<String>,
}

/// The runs `trash_run_tree(root)` would move, as they are now.
async fn tree(db: &Db, root: &str) -> Result<Vec<Member>, String> {
    let sql = format!(
        "SELECT r.id, r.engine, r.project_id, p.deleted_at IS NOT NULL, {}, {} \
         FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE (r.id = ?1 OR r.conductor_run_id = ?1) AND r.deleted_at IS NULL",
        active_at_sql("r"),
        keep_reason_sql("r")
    );
    let rows: Vec<(String, String, String, bool, Option<String>, Option<String>)> =
        sqlx::query_as(&sql).bind(root).fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(id, engine, project_id, project_trashed, active_at, kept_reason)| Member { id, engine, project_id, project_trashed, active_at, kept_reason })
        .collect())
}

#[cfg(test)]
#[path = "clean_tests.rs"]
mod tests;
