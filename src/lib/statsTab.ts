// The two tabs of the Stats screen (views/StatsView.vue): Usage, the default,
// and Storage. The tab rides in `?tab=` of `/stats` in the main window and of
// the Stats window's URL (lib/statsWindow), so links (Settings → Storage
// "Open Stats") can open Storage and the tab survives a move between windows.

export type StatsTab = 'usage' | 'storage'

/** The tab a `?tab=` value asks for; null when it names none (the caller keeps its own). */
export function statsTabFromQuery(value: unknown): StatsTab | null {
  return value === 'usage' || value === 'storage' ? value : null
}

/** The query that keeps a tab: Usage, the default, needs none. */
export function statsTabQuery(tab: StatsTab): Record<string, string> {
  return tab === 'storage' ? { tab: 'storage' } : {}
}

/** The `/stats` path (`path`, lib/statsWindow's STATS_PATH) that opens on `tab`. */
export function statsTabPath(path: string, tab: StatsTab): string {
  return tab === 'storage' ? `${path}?tab=storage` : path
}
