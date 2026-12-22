// The tabs of the Stats screen (views/StatsView.vue): Usage, the default,
// Storage and Sessions. The tab rides in `?tab=` of `/stats` in the main window
// and of the Stats window's URL (lib/statsWindow), so links (Settings → Storage
// "Open Stats") can open Storage and the tab survives a move between windows.
// The Sessions tab also takes `?project=`: a project's "Manage sessions…" link
// opens it filtered to that project.

export type StatsTab = 'usage' | 'storage' | 'sessions'

/** The tab a `?tab=` value asks for; null when it names none (the caller keeps its own). */
export function statsTabFromQuery(value: unknown): StatsTab | null {
  return value === 'usage' || value === 'storage' || value === 'sessions' ? value : null
}

/** The query that keeps a tab: Usage, the default, needs none. */
export function statsTabQuery(tab: StatsTab): Record<string, string> {
  return tab === 'usage' ? {} : { tab }
}

/** The `/stats` path (`path`, lib/statsWindow's STATS_PATH) that opens on `tab`. */
export function statsTabPath(path: string, tab: StatsTab): string {
  return tab === 'usage' ? path : `${path}?tab=${tab}`
}

/** The project a `?project=` value asks the Sessions tab for; null when none. */
export function statsProjectFromQuery(value: unknown): string | null {
  return typeof value === 'string' && value !== '' ? value : null
}

/**
 * The Sessions tab filtered to `projectId` (a project's "Manage sessions…").
 * `open` makes each link a new URL: the same project asked again after the
 * filter was changed by hand is a navigation, so the filter is set again.
 */
export function statsSessionsPath(projectId: string, open: string = Date.now().toString(36)): string {
  return `/stats?tab=sessions&project=${encodeURIComponent(projectId)}&open=${encodeURIComponent(open)}`
}

/**
 * One "Manage sessions…" request: `project` asked by request `open` (the link's
 * `?open=`, or the Stats window's count of requests). A new request for the
 * same project is a new key, so the Sessions tab re-applies the filter. Null
 * when no project is asked.
 */
export function sessionsOpenKey(project: string | null, open: unknown): string | null {
  return project ? JSON.stringify([project, String(open ?? '')]) : null
}

/** What an open Stats window is told to show. */
export interface StatsOpen {
  tab: StatsTab
  project: string | null
}

/** The STATS_WINDOW_OPEN_TAB payload, read defensively; null when it names no tab. */
export function statsOpenFromPayload(payload: unknown): StatsOpen | null {
  if (typeof payload !== 'object' || payload === null) return null
  const { tab, project } = payload as Record<string, unknown>
  const known = statsTabFromQuery(tab)
  return known ? { tab: known, project: statsProjectFromQuery(project) } : null
}
