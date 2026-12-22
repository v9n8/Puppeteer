// The SQLite renderer's paging and cell display (fileViewer/renderers/SqliteRenderer.vue).
// Pure, no '@/' imports, so node --test loads it directly. Cells come from the
// backend's sqlite_rows (src-tauri/src/commands/files_sqlite.rs): numbers as
// strings, text already cut, blobs as their size.

export type SqliteCell =
  | { t: 'null' }
  | { t: 'int' | 'real'; v: string }
  | { t: 'text'; v: string; cut: boolean }
  | { t: 'blob'; n: number }

/** Rows asked per page (the backend allows 1…500). */
export const SQLITE_PAGE = 100

/** 1-based rows a page shows; 0–0 when it is empty. */
export function pageRange(offset: number, count: number): { from: number; to: number } {
  return count === 0 ? { from: 0, to: 0 } : { from: offset + 1, to: offset + count }
}

/** Where the next page starts: after the last row shown (a reply cut by size can be short). */
export function nextOffset(offset: number, count: number, hasMore: boolean): number | null {
  return hasMore && count > 0 ? offset + count : null
}

/** Characters of a table / column name shown; the file decides names, a hostile one can be megabytes. */
export const NAME_MAX = 200

/** `name` cut to `NAME_MAX` characters with `…` (never inside a surrogate pair). Display only: requests keep the full name. */
export function shortName(name: string): string {
  if (name.length <= NAME_MAX) return name
  const cut = name.slice(0, NAME_MAX)
  return (/[\uD800-\uDBFF]$/.test(cut) ? cut.slice(0, -1) : cut) + '…'
}

export function prevOffset(offset: number): number | null {
  return offset > 0 ? Math.max(0, offset - SQLITE_PAGE) : null
}

export interface CellView {
  kind: 'null' | 'blob' | 'value'
  text: string
  cut: boolean
  n?: number
}

/** NULL is its own kind, never an empty string. */
export function cellView(cell: SqliteCell): CellView {
  switch (cell.t) {
    case 'null': return { kind: 'null', text: 'NULL', cut: false }
    case 'blob': return { kind: 'blob', text: '', cut: false, n: cell.n }
    case 'text': return { kind: 'value', text: cell.v, cut: cell.cut }
    default: return { kind: 'value', text: cell.v, cut: false }
  }
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

/** SQLite's own message (after `open_failed: `), or the error as it came. */
function reasonOf(msg: string): string {
  return msg.startsWith('open_failed: ') ? msg.slice('open_failed: '.length) : msg
}

export type OpenErrorKey = 'notSqlite' | 'fileChanged' | 'openFailed'

/**
 * The schema call failed. `notSqlite`: the fallback screen alone. Our own codes get
 * their own wording; `reason` (for `openFailed`) is SQLite's message or a path refusal.
 */
export function openError(err: unknown): { key: OpenErrorKey; reason: string } {
  const msg = messageOf(err)
  if (msg === 'not_sqlite') return { key: 'notSqlite', reason: '' }
  if (msg === 'file_changed') return { key: 'fileChanged', reason: '' }
  return { key: 'openFailed', reason: reasonOf(msg) }
}

export type RowsErrorKey = 'rowsTimeout' | 'unknownTable' | 'notSqlite' | 'fileChanged' | 'rowsFailed'

/** A page that failed to read: the file did open, so the wording is about the table, never "cannot open". */
export function rowsError(err: unknown): { key: RowsErrorKey; reason: string } {
  const msg = messageOf(err)
  if (msg === 'timeout') return { key: 'rowsTimeout', reason: '' }
  if (msg === 'unknown_table') return { key: 'unknownTable', reason: '' }
  if (msg === 'not_sqlite') return { key: 'notSqlite', reason: '' }
  if (msg === 'file_changed') return { key: 'fileChanged', reason: '' }
  return { key: 'rowsFailed', reason: reasonOf(msg) }
}
