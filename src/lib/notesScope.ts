// The scope of the Notes screen (`/notes?scope=all|secret&project=&id=`): Regular
// (no `scope`), All (regular and secret notes in one list) or Secret. The scope is
// never stored: every open starts on Regular unless the address names another, and
// what the features allow has the last word — no vault means Regular only, no
// regular notes (the vault alone, DEC-8) means Secret only. Pure (no Vue, Tauri or
// `@/` imports) so `node --test` can load it.
import type { NotesScope } from './noteWork.ts'
import { notesPath, parseItemQuery } from './screenRoutes.ts'

/** The two features the Notes screen shows. */
export interface NotesFeatures {
  /** `productivity.notes`: regular notes. */
  notesOn: boolean
  /** `productivity.secret_vault`: secret notes. */
  vaultOn: boolean
}

export interface NotesScopeLocation {
  scope: NotesScope
  projectId: string | null
  id: string | null
}

/** Where the screen is asked to go (an opener, a link, the switch); unset = keep. */
export interface NotesSelect {
  scope?: NotesScope
  projectId?: string | null
  id?: string | null
}

/** The old Secret notes screen; its links land on the Notes screen in scope Secret. */
export const LEGACY_SECRET_NOTES_PATH = '/secret-notes'

/** `scope` as the features allow it. */
export function allowedScope(scope: NotesScope, on: NotesFeatures): NotesScope {
  if (!on.vaultOn) return 'regular'
  if (!on.notesOn) return 'secret'
  return scope
}

/** The scopes the switch offers; none (no switch) when only one is possible. */
export function scopeOptions(on: NotesFeatures): NotesScope[] {
  return on.notesOn && on.vaultOn ? ['all', 'regular', 'secret'] : []
}

function first(v: unknown): string | null {
  const s = Array.isArray(v) ? v[0] : v
  return typeof s === 'string' && s !== '' ? s : null
}

/** A router query read back: a missing or unknown `scope` is Regular; `project` and `id` are kept. */
export function parseNotesQuery(query: Record<string, unknown>, on: NotesFeatures): NotesScopeLocation {
  const raw = first(query.scope)
  const scope: NotesScope = raw === 'all' || raw === 'secret' ? raw : 'regular'
  return { scope: allowedScope(scope, on), ...parseItemQuery(query) }
}

/** Where an old `/secret-notes?project=&id=` link goes now. */
export function secretNotesRedirect(query: Record<string, unknown>): string {
  return notesPath({ scope: 'secret', ...parseItemQuery(query) })
}

/**
 * Where the screen is, for its address, Open in new window and Move back: the scope,
 * the project filter (in every scope) and the selected note in Regular only — a
 * secret note's id is never written into an address.
 */
export function notesAddress(
  scope: NotesScope,
  loc: { projectId: string | null; id: string | null },
): NotesScopeLocation {
  return { scope, projectId: loc.projectId || null, id: scope === 'regular' ? loc.id || null : null }
}
