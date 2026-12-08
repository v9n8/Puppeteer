// Addresses of the Notes and Slack screens in the main window
// (`/notes?scope=&project=&id=`, `/slack?id=&project=&add=1`). Pure (no Vue,
// Tauri or `@/` imports) so `node --test` can load it. The route guard, the
// "open this note / thread" helpers and Merge back all build and read them here.

export const NOTES_PATH = '/notes'
export const SLACK_PATH = '/slack'

export interface ItemScreenLocation {
  /** A project id, or `__none__` for items without one. */
  projectId?: string | null
  /** The note / thread to select. */
  id?: string | null
}

export interface NotesLocation extends ItemScreenLocation {
  /** Regular (the default, left out of the address), All or Secret (lib/notesScope). */
  scope?: 'regular' | 'all' | 'secret'
}

export interface SlackLocation extends ItemScreenLocation {
  /** Open the "Add thread" dialog. */
  add?: boolean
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

export function slackPath(loc: SlackLocation = {}): string {
  const q = itemQuery(loc)
  if (loc.add) q.add = '1'
  return withQuery(SLACK_PATH, q)
}

function first(v: unknown): string | null {
  const s = Array.isArray(v) ? v[0] : v
  return typeof s === 'string' && s !== '' ? s : null
}

/** Reads a router query back (`project`, `id`, `add`); anything missing is null / false. */
export function parseSlackQuery(query: Record<string, unknown>): Required<SlackLocation> {
  return { projectId: first(query.project), id: first(query.id), add: first(query.add) === '1' }
}

export function parseItemQuery(query: Record<string, unknown>): Required<ItemScreenLocation> {
  const { projectId, id } = parseSlackQuery(query)
  return { projectId, id }
}
