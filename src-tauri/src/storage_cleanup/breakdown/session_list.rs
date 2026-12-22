//! The Stats page's Sessions tab: sessions in History one by one, with what a
//! purge of each would remove, filtered, sorted and cut into pages here. The
//! size is the Sessions rows' own ([`sessions::purge_paths`]) for one run.
//! Read only, but local-only for Remote Control (`remote::guard`): it walks
//! every transcript store of this machine.

use super::filter::{Scope, StorageFilter};
use super::sessions::{self, SessionRun, Sessions, Stores};
use super::unlinked::Rollouts;
use super::{claude_accounts, claude_stores, codex_roots, ENGINE_CODEX};
use crate::db::Db;
use crate::storage_cleanup::fs_safe::size_of;
use crate::storage_cleanup::{Ctx, DEFAULT_DAYS};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use tauri::{AppHandle, State};

/// The largest page the tab may ask for.
pub const MAX_PAGE_SIZE: u32 = 200;
/// A page size outside `1..=MAX_PAGE_SIZE`.
pub const BAD_PAGE_SIZE: &str = "page_size";

/// What the frontend sends: the Storage tab's filter, plus a type and a title search.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SessionListFilter {
    #[serde(flatten)]
    pub storage: StorageFilter,
    /// `runs.type`, exact; blank is any.
    #[serde(default)]
    pub run_type: Option<String>,
    /// Part of the title, any case; blank is any.
    #[serde(default)]
    pub search: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    Size,
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct SessionSort {
    pub key: SortKey,
    pub desc: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionRow {
    pub id: String,
    pub title: Option<String>,
    pub project_id: String,
    pub project_name: String,
    pub engine: String,
    pub run_type: String,
    pub active_at: Option<String>,
    /// What a purge of this run alone removes; 0 when its files are gone.
    pub size_bytes: u64,
    /// `running` | `pinned` | `protected` | `archived` | `tree`: it cannot be picked.
    pub kept_reason: Option<String>,
    pub mirrored: bool,
}

#[derive(Debug, Serialize)]
pub struct SessionPage {
    pub rows: Vec<SessionRow>,
    /// Runs matching the filter, on every page.
    pub total: u64,
    /// … of those, with no kept reason.
    pub selectable_total: u64,
    /// … of those, synced from a CLI.
    pub mirrored_selectable: u64,
    /// 1-based, clamped to the last page.
    pub page: u32,
    pub page_size: u32,
    /// Every `runs.type` of the sessions in History, a→z.
    pub types: Vec<String>,
}

/// A parsed [`SessionListFilter`].
#[derive(Debug, Clone)]
pub(super) struct Query {
    pub(super) scope: Scope,
    run_type: Option<String>,
    /// Lower case.
    search: Option<String>,
}

impl Query {
    pub(super) fn parse(filter: &SessionListFilter) -> Result<Self, String> {
        let given = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        Ok(Self {
            scope: Scope::parse(&filter.storage)?,
            run_type: given(&filter.run_type),
            search: given(&filter.search).map(|s| s.to_lowercase()),
        })
    }

    /// The same engine, project and window test as the Sessions rows (`sessions::in_row`).
    pub(super) fn matches(&self, run: &SessionRun) -> bool {
        self.scope.wants_engine(&run.engine)
            && self.scope.wants_project(&run.project_id)
            && self.scope.window.contains_stamp(run.active_at.as_deref())
            && self.run_type.as_deref().is_none_or(|t| t == run.kind)
            && self.search.as_deref().is_none_or(|s| run.title.as_deref().is_some_and(|title| title.to_lowercase().contains(s)))
    }
}

/// The live workers of each conductor: what `trash_run_tree` takes along with it.
pub(super) fn workers(sessions: &Sessions) -> HashMap<&str, Vec<&SessionRun>> {
    let mut by_conductor: HashMap<&str, Vec<&SessionRun>> = HashMap::new();
    for run in &sessions.runs {
        if let Some(conductor) = run.conductor_run_id.as_deref().filter(|c| *c != run.id) {
            by_conductor.entry(conductor).or_default().push(run);
        }
    }
    by_conductor
}

/// Why `run` cannot be picked: the bulk keep rule (`run_keep`), or `tree` when
/// moving it would take a worker the filter does not show. The Storage tab
/// keeps such a tree the same way (`clean::trash_tree`), so neither place
/// moves a session the user did not see.
pub(super) fn kept_reason(run: &SessionRun, query: &Query, workers: &HashMap<&str, Vec<&SessionRun>>) -> Option<String> {
    if run.kept_reason.is_some() {
        return run.kept_reason.clone();
    }
    let outside = workers.get(run.id.as_str()).is_some_and(|ws| ws.iter().any(|w| !query.matches(w)));
    outside.then(|| sessions::KEPT_TREE.to_string())
}

/// One page of the sessions matching `filter`. Local-only for Remote Control.
#[tauri::command]
pub async fn list_storage_sessions(
    app: AppHandle,
    db: State<'_, Db>,
    filter: SessionListFilter,
    sort: SessionSort,
    page: u32,
    page_size: u32,
) -> Result<SessionPage, String> {
    let ctx = crate::storage_cleanup::commands::context(&app, db.inner(), DEFAULT_DAYS)?;
    list(&ctx, &filter, sort, page, page_size).await
}

pub(super) async fn list(ctx: &Ctx, filter: &SessionListFilter, sort: SessionSort, page: u32, page_size: u32) -> Result<SessionPage, String> {
    if !(1..=MAX_PAGE_SIZE).contains(&page_size) {
        return Err(BAD_PAGE_SIZE.into());
    }
    let query = Query::parse(filter)?;
    let loaded = sessions::load(&ctx.db).await?;
    let accounts = claude_accounts(&ctx.db).await?;
    let codex_homes = crate::commands::codex_accounts::account_homes(&ctx.db).await;
    let (app_data, home) = (ctx.app_data.clone(), ctx.home.clone());
    // Sizing walks folders: off the async runtime.
    tokio::task::spawn_blocking(move || {
        let types: Vec<String> = loaded.runs.iter().map(|r| r.kind.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        let matched: Vec<&SessionRun> = loaded.runs.iter().filter(|r| query.matches(r)).collect();
        let workers = workers(&loaded);
        let reasons: HashMap<&str, Option<String>> = matched.iter().map(|r| (r.id.as_str(), kept_reason(r, &query, &workers))).collect();
        let selectable = matched.iter().filter(|r| reasons[r.id.as_str()].is_none());
        let (selectable_total, mirrored_selectable) = (selectable.clone().count() as u64, selectable.filter(|r| r.mirrored).count() as u64);
        let to_row = |run: &SessionRun| row_of(run, reasons[run.id.as_str()].clone());
        let claude = claude_stores(home.as_ref(), &accounts);
        let sizer = Sizer { sessions: &loaded, app_data: &app_data, claude: &claude, codex: codex_roots(home.as_ref(), &codex_homes), rollouts: None };
        let (rows, page) = match sort.key {
            // Every match is sized before the cut: the largest may be on any page.
            SortKey::Size => {
                let mut sizer = sizer;
                let mut rows: Vec<SessionRow> = matched.iter().map(|r| to_row(r)).collect();
                sizer.size(&matched, &mut rows);
                sort_rows(&mut rows, sort);
                let (page, range) = cut_page(rows.len(), page, page_size);
                (rows.drain(range).collect(), page)
            }
            // Only the page is sized.
            SortKey::Activity => {
                let mut rows: Vec<SessionRow> = matched.iter().map(|r| to_row(r)).collect();
                sort_rows(&mut rows, sort);
                let (page, range) = cut_page(rows.len(), page, page_size);
                let mut rows: Vec<SessionRow> = rows.drain(range).collect();
                let by_id: HashMap<&str, &SessionRun> = matched.iter().map(|r| (r.id.as_str(), *r)).collect();
                let runs: Vec<&SessionRun> = rows.iter().map(|row| by_id[row.id.as_str()]).collect();
                let mut sizer = sizer;
                sizer.size(&runs, &mut rows);
                (rows, page)
            }
        };
        SessionPage { rows, total: matched.len() as u64, selectable_total, mirrored_selectable, page, page_size, types }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Sizes runs, reading the Codex stores only when a Codex run is sized.
struct Sizer<'a> {
    sessions: &'a Sessions,
    app_data: &'a std::path::Path,
    claude: &'a [std::path::PathBuf],
    codex: Vec<std::path::PathBuf>,
    rollouts: Option<Rollouts>,
}

impl Sizer<'_> {
    /// Fill `rows[i].size_bytes` for `runs[i]`.
    fn size(&mut self, runs: &[&SessionRun], rows: &mut [SessionRow]) {
        if self.rollouts.is_none() && runs.iter().any(|r| r.engine == ENGINE_CODEX) {
            self.rollouts = Some(Rollouts::read(&self.codex));
        }
        let stores = Stores { app_data: self.app_data, claude: self.claude, rollouts: self.rollouts.as_ref() };
        for (run, row) in runs.iter().zip(rows.iter_mut()) {
            let id = run.id.as_str();
            row.size_bytes = sessions::purge_paths(run, self.sessions, &stores, |u| u == id).iter().map(|p| size_of(p).0).sum();
        }
    }
}

/// The row of `run`, sized later.
fn row_of(run: &SessionRun, kept_reason: Option<String>) -> SessionRow {
    SessionRow {
        id: run.id.clone(),
        title: run.title.clone(),
        project_id: run.project_id.clone(),
        project_name: run.project_name.clone(),
        engine: run.engine.clone(),
        run_type: run.kind.clone(),
        active_at: run.active_at.clone(),
        size_bytes: 0,
        kept_reason,
        mirrored: run.mirrored,
    }
}

fn stamp(row: &SessionRow) -> Option<DateTime<Utc>> {
    row.active_at.as_deref().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|at| at.with_timezone(&Utc))
}

/// Newest first; a stamp that does not parse last.
fn newest_first(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Size: by size, then newest first. Activity: by time, a stamp that does
/// not parse last either way. Ties by id, so pages never overlap.
pub(super) fn sort_rows(rows: &mut [SessionRow], sort: SessionSort) {
    rows.sort_by(|a, b| {
        let (sa, sb) = (stamp(a), stamp(b));
        let first = match sort.key {
            SortKey::Size => {
                let by_size = a.size_bytes.cmp(&b.size_bytes);
                (if sort.desc { by_size.reverse() } else { by_size }).then_with(|| newest_first(sa, sb))
            }
            SortKey::Activity => match (sa, sb) {
                (Some(x), Some(y)) if sort.desc => y.cmp(&x),
                (Some(x), Some(y)) => x.cmp(&y),
                _ => newest_first(sa, sb),
            },
        };
        first.then_with(|| a.id.cmp(&b.id))
    });
}

/// The 1-based page clamped to `1..=last`, and its rows' range in `total`.
pub(super) fn cut_page(total: usize, page: u32, page_size: u32) -> (u32, Range<usize>) {
    let size = page_size.max(1) as usize;
    let last = total.div_ceil(size).max(1);
    let page = (page as usize).clamp(1, last);
    let start = (page - 1) * size;
    (page as u32, start..(start + size).min(total))
}

#[cfg(test)]
#[path = "session_list_tests.rs"]
mod tests;
