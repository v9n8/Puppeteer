// Stats › Sessions tab: the sort ids, the paging, the selection model and the
// target of "Move to Trash". The shapes mirror `storage_cleanup::breakdown`
// (`list_storage_sessions`, `trash_storage_sessions`). Kept free of Vue and
// i18n so node --test runs it.
import { bucketWindow, type FilterControls, type StorageFilter } from './storageFilter.ts'

export const PAGE_SIZE = 50

/** The Storage tab's filter, plus a `runs.type` and a title search. */
export interface SessionListFilter extends StorageFilter {
  run_type: string | null
  search: string | null
}

export interface SessionSort {
  key: 'size' | 'activity'
  desc: boolean
}

export const SORTS = ['size_desc', 'size_asc', 'activity_desc', 'activity_asc'] as const
export type SortId = (typeof SORTS)[number]
export const DEFAULT_SORT: SortId = 'size_desc'

export function sortOf(id: SortId): SessionSort {
  return { key: id.startsWith('size') ? 'size' : 'activity', desc: id.endsWith('_desc') }
}

export interface SessionRow {
  id: string
  title: string | null
  project_id: string
  project_name: string
  engine: string
  run_type: string
  active_at: string | null
  /** What a purge of this run alone removes. */
  size_bytes: number
  /** `running` | `pinned` | `protected` | `archived` | `tree`: it cannot be picked. */
  kept_reason: string | null
  /** Synced from a CLI: once purged it leaves the CLI's resume list too. */
  mirrored: boolean
}

export interface SessionPage {
  rows: SessionRow[]
  /** Runs matching the filter, on every page. */
  total: number
  /** … with no kept reason. */
  selectable_total: number
  /** … of those, mirrored. */
  mirrored_selectable: number
  page: number
  page_size: number
  types: string[]
}

/** Both carry the filter the rows were read with: the backend keeps a conductor whose workers it does not match. */
export type SessionTarget = { mode: 'ids'; ids: string[]; filter: SessionListFilter } | { mode: 'filter'; filter: SessionListFilter }

export interface SessionTrashOutcome {
  moved: number
  kept: number
  failed: number
  moved_ids: string[]
}

/** What the filter controls hold: the Storage tab's, a type and a search. `''` = all. */
export interface SessionControls extends FilterControls {
  runType: string
  search: string
}

export function pageCount(total: number, size: number): number {
  return Math.max(1, Math.ceil(total / Math.max(1, size)))
}

/** The filter for `now`; null while the custom range is the wrong way round. */
export function sessionFilter(c: SessionControls, now: Date): SessionListFilter | null {
  const window = bucketWindow(c.bucket, now, { from: c.from, to: c.to })
  if ('error' in window) return null
  return {
    engine: c.engine || null,
    project_id: c.projectId || null,
    ...window,
    run_type: c.runType || null,
    search: c.search.trim() || null,
  }
}

/**
 * The controls that choose which sessions match: when it changes, the list goes
 * back to page 1 and the selection is dropped. A fixed bucket counts by name,
 * not by its bounds, which move with the clock.
 */
export function listKey(c: SessionControls): string {
  const custom = c.bucket === 'custom' ? [c.from, c.to] : []
  return JSON.stringify([c.engine, c.projectId, c.bucket, ...custom, c.runType, c.search.trim()])
}

// ── Selection ───────────────────────────────────────────────────────────────

/** Picked ids (each with its mirrored flag), kept across pages; or every match of the filter. */
export type Selection = { mode: 'ids'; ids: Map<string, boolean> } | { mode: 'all' }

export function emptySelection(): Selection {
  return { mode: 'ids', ids: new Map() }
}

/** "Select all matching the filter": the backend resolves the set when the action runs. */
export function selectAll(): Selection {
  return { mode: 'all' }
}

export function selectableOnPage(rows: SessionRow[]): string[] {
  return rows.filter((r) => !r.kept_reason).map((r) => r.id)
}

export function isPicked(row: SessionRow, sel: Selection): boolean {
  if (row.kept_reason) return false
  return sel.mode === 'all' || sel.ids.has(row.id)
}

export function toggleRow(row: SessionRow, sel: Selection, on: boolean): Selection {
  if (sel.mode === 'all' || row.kept_reason) return sel
  const ids = new Map(sel.ids)
  if (on) ids.set(row.id, row.mirrored)
  else ids.delete(row.id)
  return { mode: 'ids', ids }
}

export function pageSelectState(rows: SessionRow[], sel: Selection): 'none' | 'some' | 'all' {
  const selectable = rows.filter((r) => !r.kept_reason)
  const n = selectable.filter((r) => isPicked(r, sel)).length
  if (n === 0) return 'none'
  return n === selectable.length ? 'all' : 'some'
}

/** The page checkbox: every selectable row of the page, or none when all already are. */
export function togglePage(rows: SessionRow[], sel: Selection): Selection {
  if (sel.mode === 'all') return sel
  const on = pageSelectState(rows, sel) !== 'all'
  const ids = new Map(sel.ids)
  for (const r of rows.filter((x) => !x.kept_reason)) {
    if (on) ids.set(r.id, r.mirrored)
    else ids.delete(r.id)
  }
  return { mode: 'ids', ids }
}

export function selectionCount(sel: Selection, page: Pick<SessionPage, 'selectable_total'> | null): number {
  if (sel.mode === 'all') return page?.selectable_total ?? 0
  return sel.ids.size
}

/** What "Move to Trash" sends; null with nothing picked. */
export function trashTarget(sel: Selection, filter: SessionListFilter): SessionTarget | null {
  if (sel.mode === 'all') return { mode: 'filter', filter }
  return sel.ids.size ? { mode: 'ids', ids: [...sel.ids.keys()], filter } : null
}

/** What "Move to Trash" waits on. `search` is the box, `searched` the search the list was asked for. */
export interface MoveState {
  picked: number
  loading: boolean
  acting: boolean
  /** Rows on screen, with the filter they were read with. */
  listed: boolean
  search: string
  searched: string
}

/**
 * Whether "Move to Trash" may act: something picked, and the rows on screen are
 * the filter's now. A search still in its debounce is a filter not read yet:
 * "every match" would send the old one while the box shows the new one.
 */
export function canMove(s: MoveState): boolean {
  return s.picked > 0 && !s.loading && !s.acting && s.listed && s.search.trim() === s.searched.trim()
}

/** Whether the confirm warns that purged sessions leave the CLI's resume list. */
export function hasMirrored(sel: Selection, page: Pick<SessionPage, 'mirrored_selectable'> | null): boolean {
  if (sel.mode === 'all') return (page?.mirrored_selectable ?? 0) > 0
  return [...sel.ids.values()].some(Boolean)
}
