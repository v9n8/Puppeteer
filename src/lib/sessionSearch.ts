// Search across sessions (SessionSearchView): the backend contract of
// `search_sessions` (src-tauri/src/commands/session_search.rs), grouping its hits
// per run, the keyboard order of runs found by a pasted id and of text hits, and
// the route query that opens a run at a hit (read back by RunView).
// Kept free of Vue / Tauri / `@/` imports so it can be unit-tested with `node --test`.
import { flatHits } from './listCursor.ts'
import { findMatches } from './pageFind.ts'

/** Prop gating the index, `search_sessions` and the Search screen. */
export const SESSION_SEARCH_FEATURE = 'sessions.cross_session_search'

/** `{ query, projectId? }` → {@link SessionSearch}. Read-only. */
export const CMD_SEARCH_SESSIONS = 'search_sessions'

/** One matching log record, as `search_sessions` returns it. */
export interface SessionSearchHit {
  run_id: string
  project_id: string
  project_name: string
  title: string | null
  engine: string
  run_type: string
  /** The run's History sort key: last worked on, else created. */
  activity_at: string
  /** Byte offset the record starts at — a `get_run_log_forward` cursor. */
  offset: number
  snippet: string
}

/** A run whose id, session id or earlier session id starts with an id-shaped query. */
export interface SessionIdMatch {
  run_id: string
  project_id: string
  project_name: string
  title: string | null
  engine: string
  run_type: string
  /** The run's History sort key: last worked on, else created. */
  activity_at: string
  /** The id that matched, as stored. */
  matched_id: string
  /** How many leading characters of `matched_id` the query matched. */
  prefix_len: number
  /** Matched only through one of the run's side chats (the run shown is the main session). */
  via_side_chat: boolean
}

export interface SessionSearch {
  hits: SessionSearchHit[]
  /** More records matched than were returned. */
  truncated: boolean
  /** Runs found by id, most recently active first; empty for the Trash scope and non-id queries. */
  id_matches: SessionIdMatch[]
}

/** The hits of one run. */
export interface SessionHitGroup {
  runId: string
  projectId: string
  projectName: string
  title: string | null
  engine: string
  runType: string
  activityAt: string
  hits: { offset: number; snippet: string }[]
}

/**
 * Hits grouped per run. Runs keep the order they first appear in (the backend
 * sorts most recently active first); each run's hits keep theirs (log order).
 */
export function groupSessionHits(hits: readonly SessionSearchHit[]): SessionHitGroup[] {
  const groups = new Map<string, SessionHitGroup>()
  for (const h of hits) {
    let g = groups.get(h.run_id)
    if (!g) {
      g = {
        runId: h.run_id,
        projectId: h.project_id,
        projectName: h.project_name,
        title: h.title,
        engine: h.engine,
        runType: h.run_type,
        activityAt: h.activity_at,
        hits: [],
      }
      groups.set(h.run_id, g)
    }
    g.hits.push({ offset: h.offset, snippet: h.snippet })
  }
  return [...groups.values()]
}

/** One keyboard-reachable result row: an id match, or a text hit of a group. */
export type SearchRow = { kind: 'id'; index: number } | { kind: 'hit'; groupIndex: number; offset: number }

/** Every result row in on-screen order: id matches first, then each group's text hits. */
export function searchRows(
  idMatches: readonly SessionIdMatch[],
  groups: { hits: { offset: number }[] }[],
): SearchRow[] {
  const ids: SearchRow[] = idMatches.map((_, index) => ({ kind: 'id', index }))
  const hits: SearchRow[] = flatHits(groups).map((h) => ({ kind: 'hit', ...h }))
  return [...ids, ...hits]
}

/** How many runs are on screen: a run found by id that also has text hits counts once. */
export function distinctRunCount(idMatches: readonly SessionIdMatch[], groups: readonly SessionHitGroup[]): number {
  return new Set([...idMatches.map((m) => m.run_id), ...groups.map((g) => g.runId)]).size
}

/** `snippet` cut into plain and matching parts, to highlight `query` (case-insensitive, like the search). */
export function snippetParts(snippet: string, query: string): { text: string; match: boolean }[] {
  const parts: { text: string; match: boolean }[] = []
  let at = 0
  for (const m of findMatches([snippet], query)) {
    if (m.start > at) parts.push({ text: snippet.slice(at, m.start), match: false })
    parts.push({ text: snippet.slice(m.start, m.end), match: true })
    at = m.end
  }
  if (at < snippet.length) parts.push({ text: snippet.slice(at), match: false })
  return parts
}

/** Where a hit opens its run: the record (`offset`) and the text to highlight (`find`). */
export interface RouteHit {
  offset: number
  find: string
}

/** Query of a run route (`project-run-detail`) that opens the run at a hit. */
export function hitRouteQuery(hit: RouteHit): Record<string, string> {
  return { offset: String(hit.offset), find: hit.find }
}

/** The hit a run route asks to open at ({@link hitRouteQuery}), or `null`. */
export function hitFromRouteQuery(query: Record<string, unknown>): RouteHit | null {
  const { offset, find } = query
  if (typeof offset !== 'string' || typeof find !== 'string' || !/^\d+$/.test(offset)) return null
  const n = Number(offset)
  return Number.isSafeInteger(n) ? { offset: n, find } : null
}
