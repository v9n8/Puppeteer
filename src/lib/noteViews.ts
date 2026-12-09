// The Notes frame's three views (components/notes/NotesBrowser): which one shows (List,
// Table or Kanban, one value for every tab), the Table's columns (order + hidden, and the
// user's own default for them) and the Kanban's columns. Kept free of Vue / Tauri / `@/`
// imports so `node --test` can load it.
import { normalizeStatusOrder, type ListRow, type StatusKey } from './noteListView.ts'

export type ViewMode = 'list' | 'table' | 'kanban'

export const VIEW_MODES: readonly ViewMode[] = ['list', 'table', 'kanban']
export const VIEW_MODE_KEY = 'puppeteer.notesViewMode'

/** The stored view; anything missing or unknown is the List. */
export function readViewMode(storage: Pick<Storage, 'getItem'> | null): ViewMode {
  try {
    const v = storage?.getItem(VIEW_MODE_KEY)
    return VIEW_MODES.includes(v as ViewMode) ? (v as ViewMode) : 'list'
  } catch {
    return 'list' // storage unavailable
  }
}

export function writeViewMode(storage: Pick<Storage, 'setItem'> | null, v: ViewMode): void {
  try {
    storage?.setItem(VIEW_MODE_KEY, v)
  } catch {
    /* storage unavailable or full: the view lives for this window only */
  }
}

// ── Table columns ────────────────────────────────────────────────────────

export type ColumnKey = 'priority' | 'title' | 'status' | 'deadline' | 'project' | 'updated' | 'created' | 'session'

export const COLUMN_KEYS: readonly ColumnKey[] = [
  'priority', 'title', 'status', 'deadline', 'project', 'updated', 'created', 'session',
]

export interface TableColumns {
  /** Every column once, in display order. */
  order: ColumnKey[]
  /** Never holds 'title'. */
  hidden: ColumnKey[]
}

export const COLUMNS_KEY = 'puppeteer.notesTableColumns'
export const COLUMNS_DEFAULT_KEY = 'puppeteer.notesTableColumnsDefault'

export const FACTORY_COLUMNS: TableColumns = { order: [...COLUMN_KEYS], hidden: ['created', 'session'] }

/** A stored value made whole: known keys once each, missing ones appended, Title never hidden. */
export function normalizeColumns(raw: unknown): TableColumns {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { order: [...FACTORY_COLUMNS.order], hidden: [...FACTORY_COLUMNS.hidden] }
  }
  const { order, hidden } = raw as Record<string, unknown>
  const known = Array.isArray(order) ? [...new Set(order)].filter((k): k is ColumnKey => COLUMN_KEYS.includes(k as ColumnKey)) : []
  const hide = Array.isArray(hidden) ? hidden : FACTORY_COLUMNS.hidden
  return {
    order: [...known, ...COLUMN_KEYS.filter((k) => !known.includes(k))],
    hidden: COLUMN_KEYS.filter((k) => k !== 'title' && hide.includes(k)),
  }
}

/** The stored columns under `key`; null when none are stored or they are unreadable. */
export function readColumns(storage: Pick<Storage, 'getItem'> | null, key: string): TableColumns | null {
  try {
    const text = storage?.getItem(key)
    return text ? normalizeColumns(JSON.parse(text)) : null
  } catch {
    return null // storage unavailable or not JSON
  }
}

/** Store the columns under `key`; null removes them. */
export function writeColumns(
  storage: Pick<Storage, 'setItem' | 'removeItem'> | null,
  key: string,
  v: TableColumns | null,
): void {
  try {
    if (v) storage?.setItem(key, JSON.stringify(normalizeColumns(v)))
    else storage?.removeItem(key)
  } catch {
    /* storage unavailable or full: the columns live for this window only */
  }
}

/** Same order; hidden compared as a set. */
export function sameColumns(a: TableColumns, b: TableColumns): boolean {
  return a.order.join() === b.order.join()
    && a.hidden.length === b.hidden.length
    && a.hidden.every((k) => b.hidden.includes(k))
}

/** The columns the table shows, in order. */
export function shownColumns(c: TableColumns): ColumnKey[] {
  return c.order.filter((k) => !c.hidden.includes(k))
}

/** Show or hide one column; Title always stays. */
export function setColumnShown(c: TableColumns, key: ColumnKey, shown: boolean): TableColumns {
  const hidden = c.hidden.filter((k) => k !== key)
  if (!shown && key !== 'title') hidden.push(key)
  return { order: [...c.order], hidden }
}

/** `from` moved into the place of `to` (before it moving up, after it moving down); hidden ones stay put. */
export function moveColumn(c: TableColumns, from: ColumnKey, to: ColumnKey): TableColumns {
  const order = [...c.order]
  const at = order.indexOf(to)
  const was = order.indexOf(from)
  if (was < 0 || at < 0 || was === at) return { order, hidden: [...c.hidden] }
  order.splice(was, 1)
  order.splice(at, 0, from)
  return { order, hidden: [...c.hidden] }
}

// ── Kanban ───────────────────────────────────────────────────────────────

export interface KanbanColumn {
  status: StatusKey
  rows: ListRow[]
}

/**
 * One column per status in the rail's status order, empty ones kept (they are drop
 * targets); rows keep the order given (the list's sort), grouping is ignored. `moved`
 * (row key → status) places cards whose move is still being saved.
 */
export function kanbanColumns(
  sorted: ListRow[],
  statusOrder: StatusKey[],
  moved: Record<string, StatusKey> = {},
): KanbanColumn[] {
  const columns = normalizeStatusOrder(statusOrder).map((status) => ({ status, rows: [] as ListRow[] }))
  for (const row of sorted) {
    const status = moved[row.key] ?? row.status ?? 'none'
    columns.find((c) => c.status === status)?.rows.push(row)
  }
  return columns
}

/**
 * `moved` once the save of `key` → `status` has ended: the entry goes only while it is
 * still that move's, so a card dragged again before the first save answers keeps the
 * column of its latest drop.
 */
export function settleMove(
  moved: Record<string, StatusKey>,
  key: string,
  status: StatusKey,
): Record<string, StatusKey> {
  if (moved[key] !== status) return moved
  const rest = { ...moved }
  delete rest[key]
  return rest
}
