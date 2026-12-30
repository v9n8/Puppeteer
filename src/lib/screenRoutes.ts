// Address of the Notes screen in the main window (`/notes?scope=&project=&id=`).
// Pure (no Vue, Tauri or `@/` imports) so `node --test` can load it. The route
// guard, the "open this note" helpers and Merge back all build and read it here.

export const NOTES_PATH = '/notes'

export interface ItemScreenLocation {
  /** A project id, or `__none__` for items without one. */
  projectId?: string | null
  /** The note to select. */
  id?: string | null
}

export interface NotesLocation extends ItemScreenLocation {
  /** Regular (the default, left out of the address), All or Secret (lib/notesScope). */
  scope?: 'regular' | 'all' | 'secret'
}

function withQuery(path: string, query: Record<string, string>): string {
  const qs = new URLSearchParams(query).toString()
  return qs ? `${path}?${qs}` : path
}

function itemQuery(loc: ItemScreenLocation): Record<string, string> {
  const q: Record<string, string> = {}
  if (loc.projectId) q.project = loc.projectId
  if (loc.id) q.id = loc.id
  return q
}

export function notesPath(loc: NotesLocation = {}): string {
  const scope: Record<string, string> = loc.scope && loc.scope !== 'regular' ? { scope: loc.scope } : {}
  return withQuery(NOTES_PATH, { ...scope, ...itemQuery(loc) })
}

function first(v: unknown): string | null {
  const s = Array.isArray(v) ? v[0] : v
  return typeof s === 'string' && s !== '' ? s : null
}

/** Reads a router query back (`project`, `id`); anything missing is null. */
export function parseItemQuery(query: Record<string, unknown>): Required<ItemScreenLocation> {
  return { projectId: first(query.project), id: first(query.id) }
}
