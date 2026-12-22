// Opens THE Stats window (views/StatsWindow.vue, `?statsWindow=1`): the Stats
// screen on its own OS window, so usage can stay in view beside a running
// session or on a second monitor. There is only ever ONE such window (fixed
// label); opening it again focuses it. Mirrors lib/prInboxWindow.ts.
import { emit } from '@tauri-apps/api/event'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { trackWindowForTray } from '@/lib/tray'
import type { ScreenTarget } from '@/lib/detachedScreens'
import { placementOptions, trackWindowBounds } from '@/lib/windowBounds'
import { popoutLabel, popoutUrl } from '@/lib/popout'
import { awaitWindowCreated } from '@/lib/windowCreateGuard'
import { useFeaturesStore } from '@/stores/features'
import { statsTabQuery, type StatsOpen, type StatsTab } from '@/lib/statsTab'

/** Window label; src-tauri/capabilities/default.json grants it the app permissions. */
export const STATS_WINDOW_LABEL = 'stats'

/** The screen's route in the main window. */
export const STATS_PATH = '/stats'

/** Sent to an open Stats window: show this tab, and for Sessions this project (a StatsOpen). */
export const STATS_WINDOW_OPEN_TAB = 'stats-window:open-tab'

/**
 * Stats has two homes (lib/windowPlacement keeps the choice, the main window by
 * default): the `/stats` screen of the main window, or this window. Every entry,
 * the Storage settings link included, goes through the route guard to it.
 */
export const statsTarget: ScreenTarget = {
  screen: 'stats',
  path: STATS_PATH,
  openWindow: () => openStatsWindow(),
}

// In-flight creation guard: two entries in quick succession would otherwise both
// pass the getByLabel() null check and create 'stats' twice.
let creating: Promise<WebviewWindow> | null = null

async function focusWindow(win: WebviewWindow) {
  try {
    await win.unminimize()
    await win.show()
    await win.setFocus()
  } catch {
    /* window may be mid-teardown */
  }
}

/**
 * `tab`: the tab to show; null keeps the one an open window shows (Usage in a new one).
 * `project`: the Sessions tab's project filter, with `tab` only.
 */
export async function openStatsWindow(tab: StatsTab | null = null, project: string | null = null): Promise<WebviewWindow | null> {
  // Off: no window, whichever entry asked.
  if (!(await useFeaturesStore().isOnAfterLoad('usage.stats'))) return null
  // A creation started by another caller: wait for it, then just focus.
  if (creating) {
    const win = await creating
    await showTab(tab, project)
    await focusWindow(win)
    return win
  }
  const existing = await WebviewWindow.getByLabel(popoutLabel(STATS_WINDOW_LABEL))
  if (existing) {
    await showTab(tab, project)
    await focusWindow(existing)
    return existing
  }
  // Re-check: another caller may have started creating while we awaited.
  if (creating) {
    const win = await creating
    await showTab(tab, project)
    await focusWindow(win)
    return win
  }

  creating = createStatsWindow(tab, project)
  try {
    return await creating
  } finally {
    creating = null
  }
}

async function showTab(tab: StatsTab | null, project: string | null) {
  if (tab) await emit<StatsOpen>(STATS_WINDOW_OPEN_TAB, { tab, project }).catch(() => {})
}

async function createStatsWindow(tab: StatsTab | null, project: string | null): Promise<WebviewWindow> {
  // A new window reads its first tab from its URL: it listens for nothing yet.
  const query = new URLSearchParams({
    statsWindow: '1',
    ...(tab ? statsTabQuery(tab) : {}),
    ...(tab && project ? { project } : {}),
  })
  const win = new WebviewWindow(popoutLabel(STATS_WINDOW_LABEL), {
    url: popoutUrl(`index.html?${query.toString()}`),
    title: 'Stats — Puppeteer',
    minWidth: 720,
    minHeight: 480,
    // Where it was last left; the first time 1100 × 800 centred on the current monitor.
    ...(await placementOptions('stats', { width: 1100, height: 800, minWidth: 720, minHeight: 480 })),
  })
  await awaitWindowCreated(win, 'statsWindow')
  trackWindowForTray(win)
  trackWindowBounds(win, 'stats')
  return win
}
