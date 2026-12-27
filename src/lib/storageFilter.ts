// Stats › Storage tab: the filter (engine, project, age bucket), the row
// selection and the wording ids of the selective cleanup. The shapes mirror
// `storage_cleanup::breakdown` (`get_storage_breakdown`,
// `clean_storage_selection`). Kept free of Vue and i18n so node --test runs it.

/** The filter both commands take. RFC 3339 bounds; the backend applies `[from, to)`. */
export interface StorageFilter {
  engine: string | null
  project_id: string | null
  from: string | null
  to: string | null
}

export interface BreakdownRow {
  id: string
  size_bytes: number
  file_count: number
  /** False while a filter is set that the row's data has no dimension for. */
  enabled: boolean
  disabled_reason: 'no_project' | 'no_engine' | null
  estimated: boolean
  /** Items that match the filter but a cleanup keeps; not in the size. */
  kept_items: number
  /** Reason ids, a→z, joined by commas. */
  kept_reason: string | null
}

export interface BreakdownGroup {
  id: string
  rows: BreakdownRow[]
}

/**
 * Where run logs and fetched issue / PR files are (`DataRoot::storage_locations`):
 * the project folders, or the home root once the data moved there.
 */
export interface StorageLocations {
  runs: string
  tasks: string
  /** The tasks location as the orphaned-files row names it in its sentence. */
  tasks_in_text: string
}

export interface StorageBreakdown {
  groups: BreakdownGroup[]
  total_bytes: number
  total_files: number
  data_root?: StorageLocations
}

export interface SelectionOutcome {
  trashed_sessions: number
  purged_sessions: number
  deleted_files: number
  /** Sessions moved to the Trash free nothing yet, so they are not in it. */
  freed_bytes: number
  kept: { row_id: string; items: number; reason: string }[]
  errors: { row_id: string; items: number }[]
}

/** Sessions in History: cleaning them moves them to the Trash. */
export const GROUP_SESSIONS = 'sessions'
/** Shown for context only: never selectable. */
export const GROUP_SHOWN_ONLY = 'shown_only'

/**
 * The rows of the "View only" block, read unfiltered from the Storage stats.
 * The breakdown's shown-only group holds the same data, so the tree leaves it
 * out rather than show the database (and the rest) twice.
 */
export const VIEW_ONLY_ROWS = ['database', 'account_other', 'codex_accounts', 'worktrees']

/**
 * What cleaning a row gives back on disk now, `null` while it is disabled. Its
 * size leaves out what a cleanup keeps; Sessions only move to the Trash, so
 * they free nothing until the Trash is emptied.
 */
export function rowFreedBytes(group: string, row: BreakdownRow): number | null {
  if (!row.enabled) return null
  return group === GROUP_SESSIONS ? 0 : row.size_bytes
}

/** Rows of CLI transcripts no session owns: `claude --resume` / Codex lose them. */
export const RESUME_WARNING_ROWS = new Set(['claude_unlinked', 'codex_unlinked'])

/** Where each row's data lives, as a hint under its label. */
export const ROW_PATHS: Record<string, string> = {
  claude_sessions: '~/.claude/projects · <app data>',
  codex_sessions: '~/.codex/sessions · <app data>',
  claude_unlinked: '~/.claude/projects · <app data>/claude-accounts/*/projects',
  codex_unlinked: '~/.codex/sessions · <Codex account>/sessions',
  orphan_attachments: '<app data>/pastes · <project>/.puppeteer/runs',
  puppeteer_task_orphans: '<project>/.puppeteer/tasks',
  sidecar_junk: '~/.claude/projects/<temp dir>',
  deleted_accounts: '<app data>/claude-accounts',
  azure_orphans: '<app data>/azure-accounts',
  app_logs: '<app data>/logs',
  trash: '<app data>',
  database: '<app data>/data.db',
  account_other: '<app data>/claude-accounts',
  codex_accounts: '<app data>/codex-accounts',
  worktrees: '<app data>/worktrees',
}

/** [`ROW_PATHS`] with the run and task rows naming the backend's locations. */
export function rowPaths(loc?: StorageLocations | null): Record<string, string> {
  if (!loc) return ROW_PATHS
  return {
    ...ROW_PATHS,
    orphan_attachments: `<app data>/pastes · ${loc.runs}`,
    puppeteer_task_orphans: loc.tasks,
  }
}

// ── Time buckets ────────────────────────────────────────────────────────────

export const TIME_BUCKETS = ['all', 'within_7', 'days_7_15', 'days_15_30', 'over_30', 'custom'] as const
export type TimeBucket = (typeof TIME_BUCKETS)[number]
export const DEFAULT_BUCKET: TimeBucket = 'over_30'
/** The time menu's sections: "All time" | the day ranges | "Custom"; a divider opens each later one. */
export const BUCKET_SECTION_STARTS = new Set<TimeBucket>(['within_7', 'custom'])

/** Age bounds in days of each fixed bucket: last activity `age >= min` and `< max`. */
const BUCKET_DAYS: Record<Exclude<TimeBucket, 'custom'>, [number | null, number | null]> = {
  within_7: [null, 7],
  days_7_15: [7, 15],
  days_15_30: [15, 30],
  over_30: [30, null],
  all: [null, null],
}

export type WindowResult = { from: string | null; to: string | null } | { error: 'order' }

/** `days` calendar days before `now`, same local clock time (a DST day counts as one day). */
function daysBefore(now: Date, days: number): Date {
  const d = new Date(now.getTime())
  d.setDate(d.getDate() - days)
  return d
}

/** Local midnight of a `YYYY-MM-DD` day, `null` when it is empty or not a date. */
function localDay(ymd: string | null | undefined): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd ?? '')
  if (!m) return null
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]))
  return Number.isNaN(d.getTime()) ? null : d
}

/**
 * The `[from, to)` window of a bucket. Adjacent buckets share a bound, so none
 * overlap. "Custom" covers both picked days whole, in local time; an empty
 * side is open; from after to is refused.
 */
export function bucketWindow(
  bucket: TimeBucket,
  now: Date,
  custom: { from?: string | null; to?: string | null } = {},
): WindowResult {
  if (bucket === 'custom') {
    const from = localDay(custom.from)
    const toDay = localDay(custom.to)
    if (from && toDay && from > toDay) return { error: 'order' }
    const to = toDay ? new Date(toDay.getFullYear(), toDay.getMonth(), toDay.getDate() + 1) : null
    return { from: from?.toISOString() ?? null, to: to?.toISOString() ?? null }
  }
  const [min, max] = BUCKET_DAYS[bucket]
  // `age >= min` means "at or before the bound", but the backend's `to` is
  // exclusive: each bound moves 1 ms later so exactly N days old falls in the
  // older bucket, and the next bucket's `from` starts right after it.
  const bound = (days: number) => new Date(daysBefore(now, days).getTime() + 1).toISOString()
  return {
    from: max === null ? null : bound(max),
    to: min === null ? null : bound(min),
  }
}

/** What the filter controls hold. `''` = all; the custom days only count under "custom". */
export interface FilterControls {
  engine: string
  projectId: string
  bucket: TimeBucket
  from: string
  to: string
}

/**
 * Whether two control states ask for the same rows. Compared on the controls,
 * not on the bounds: a fixed bucket's bounds move with the clock, yet the table
 * it built still answers it.
 */
export function sameControls(a: FilterControls, b: FilterControls): boolean {
  if (a.engine !== b.engine || a.projectId !== b.projectId || a.bucket !== b.bucket) return false
  return a.bucket !== 'custom' || (a.from === b.from && a.to === b.to)
}

/**
 * Whether the table on screen may be cleaned from: it was read with exactly
 * the controls shown now, and no newer read is running or has failed.
 * Otherwise a cleanup would take rows of a filter the user no longer sees.
 */
export function tableIsCurrent(s: {
  controls: FilterControls
  shown: FilterControls | null
  loading: boolean
  loadFailed: boolean
}): boolean {
  if (s.loading || s.loadFailed || !s.shown) return false
  if (s.controls.bucket === 'custom' && 'error' in bucketWindow('custom', new Date(), s.controls)) return false
  return sameControls(s.controls, s.shown)
}

// ── Selection ───────────────────────────────────────────────────────────────

/** Rows a cleanup may take: enabled, outside the shown-only group. */
export function selectableIds(groups: BreakdownGroup[]): string[] {
  return groups
    .filter((g) => g.id !== GROUP_SHOWN_ONLY)
    .flatMap((g) => g.rows.filter((r) => r.enabled).map((r) => r.id))
}

export type SelectAllState = 'none' | 'some' | 'all'

export function selectAllState(selectable: string[], selected: Iterable<string>): SelectAllState {
  const chosen = new Set(selected)
  const n = selectable.filter((id) => chosen.has(id)).length
  if (n === 0) return 'none'
  return n === selectable.length ? 'all' : 'some'
}

/** Select-all clicked: everything selectable, or nothing when all already are. */
export function toggleAll(selectable: string[], selected: Iterable<string>): string[] {
  return selectAllState(selectable, selected) === 'all' ? [] : [...selectable]
}

/** A group's checkbox clicked: all its selectable rows, or none when all already are; other groups keep theirs. */
export function toggleGroup(group: BreakdownGroup, selected: Iterable<string>): string[] {
  const ids = selectableIds([group])
  const before = [...selected]
  const rest = before.filter((id) => !ids.includes(id))
  return selectAllState(ids, before) === 'all' ? rest : [...rest, ...ids]
}

/** The selection still valid after a rescan (a filter may have disabled a row). */
export function keepSelectable(selectable: string[], selected: Iterable<string>): string[] {
  const ok = new Set(selectable)
  return [...selected].filter((id) => ok.has(id))
}

// ── Wording ids ─────────────────────────────────────────────────────────────

/** Reason ids the UI has words for; others read as the generic "kept". */
export const KEPT_REASONS = new Set(['running', 'pinned', 'protected', 'archived', 'tree', 'recent', 'transcript', 'held', 'in_use'])

/** `"pinned,running"` → known reason ids, each once, in the given order. */
export function keptReasons(reason: string | null | undefined): string[] {
  const out: string[] = []
  for (const id of (reason ?? '').split(',').map((s) => s.trim())) {
    if (KEPT_REASONS.has(id) && !out.includes(id)) out.push(id)
  }
  return out
}

/** A refused `clean_storage_selection` as an i18n key under `storageCleanup.selection.error` and its params. */
export function cleanErrorKey(error: unknown): { key: string; row?: string; reason?: string; error?: string } {
  const text = String(error ?? '')
  if (text === 'busy') return { key: 'busy' }
  if (text === 'no_rows') return { key: 'noRows' }
  const [code, row, reason] = text.split(':')
  if (code === 'unknown_row' && row) return { key: 'unknownRow', row }
  if (code === 'not_cleanable' && row) return { key: 'notCleanable', row }
  if (code === 'row_disabled' && row && (reason === 'no_project' || reason === 'no_engine')) return { key: 'rowDisabled', row, reason }
  return { key: 'failed', error: text }
}
