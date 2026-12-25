// Opens ONE session (run) in its own standalone OS window, so several
// conversations can be watched/driven side by side while the main window stays
// on whatever it was showing.
//
// The window loads the same SPA at `index.html?sessionWindow=1&projectId=…&runId=…`;
// App.vue detects the flag, hides the app chrome (sidebar / nav / docks /
// notifiers) and routes straight to that run — so it reuses the full RunView
// without any duplication.
//
// There is only ever ONE window PER run (deterministic label): popping the same
// session again — or clicking the same worker in a conductor's sidebar — focuses
// the window already showing it rather than opening a rival copy.
//
// The run itself lives in the backend registry keyed by run_id, not in any
// webview, so closing this window merely detaches its listeners: the sidecar
// keeps streaming and the main window (or another popout) stays in sync via the
// per-run events. Quitting the app (`lifecycle::request_app_quit`) tears every
// popout down and stops the sidecars.
import { emit } from '@tauri-apps/api/event'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { closeThisWindow } from '@/lib/windowClose'
import { trackWindowForTray } from '@/lib/tray'
import { centerOnCurrentMonitor } from '@/lib/windowCascade'
import { whenWindowCreated } from '@/lib/windowCreated'
import { useToast } from '@/composables/useToast'
import { useChatDraftsStore } from '@/stores/chatDrafts'
import { i18n } from '@/i18n'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'

// Small deterministic string hash (djb2) → a stable, label-safe window id per run.
// The agents window's label keeps the `session-` prefix so the capability's
// `session-*` (src-tauri/capabilities/default.json) covers it too.
function hashLabel(s: string, prefix = 'session-'): string {
  let h = 5381
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) >>> 0
  return `${prefix}${h.toString(36)}`
}

/** The window label of a run's pop-out (whether or not it is currently open). */
export function sessionWindowLabel(runId: string): string {
  return hashLabel(runId)
}

/** The window label of a run's agents window (UX-119), open or not. */
export function agentsWindowLabel(runId: string): string {
  return hashLabel(runId, 'session-agents-')
}

/** The window label of a run's side chat window (SE-41), open or not. */
export function sideChatWindowLabel(runId: string): string {
  return hashLabel(runId, 'session-sidechat-')
}

/** Bring an existing window to the front. Returns false if it's mid-teardown. */
async function focusWindow(win: WebviewWindow): Promise<boolean> {
  try {
    await win.unminimize()
    await win.show()
    await win.setFocus()
    return true
  } catch {
    return false
  }
}

/**
 * Bring the run's pop-out to the front if it has one. Returns false when the run
 * isn't popped out (or its window is mid-teardown), so the caller can fall back
 * to showing it in the main window.
 */
export async function focusSessionWindow(runId: string): Promise<boolean> {
  // A failed lookup must not leave the click doing nothing: the caller falls back.
  const existing = await WebviewWindow.getByLabel(hashLabel(runId)).catch((e) => {
    console.warn('[sessionWindow] cannot look up the window of run', runId, e)
    return null
  })
  return existing ? focusWindow(existing) : false
}

/** Bring a run's side chat window (SE-41) to the front; false when it has none. */
export async function focusSideChatWindow(runId: string): Promise<boolean> {
  const existing = await WebviewWindow.getByLabel(sideChatWindowLabel(runId)).catch((e) => {
    console.warn('[sessionWindow] cannot look up the side chat window of run', runId, e)
    return null
  })
  return existing ? focusWindow(existing) : false
}

/**
 * Open (or focus) the standalone window for one run. Safe to call repeatedly for
 * the same run: the second call just focuses the first window.
 */
export async function openSessionWindow(
  projectId: string,
  runId: string,
): Promise<WebviewWindow | null> {
  if (!projectId || !runId) return null
  // The new webview reads the drafts from storage.
  useChatDraftsStore().flush()
  return openRunWindow(hashLabel(runId), { sessionWindow: '1', projectId, runId }, {
    title: 'Session — Puppeteer', width: 1000, height: 720, minWidth: 600, minHeight: 420,
  })
}

/**
 * Open (or focus) the window that shows only one run's agents panel (UX-119):
 * the session window with `agentsWindow=1`. While it is open the run's own
 * screen leaves the panel out (useRunSubagents).
 */
export async function openAgentsWindow(projectId: string, runId: string): Promise<WebviewWindow | null> {
  if (!projectId || !runId) return null
  return openRunWindow(agentsWindowLabel(runId), { sessionWindow: '1', agentsWindow: '1', projectId, runId }, {
    title: 'Agents — Puppeteer', width: 380, height: 720, minWidth: 300, minHeight: 320,
  })
}

/**
 * Open (or focus) the window that shows only one run's side chat panel (SE-41):
 * the session window with `sideChatWindow=1`. While it is open the run's own
 * screen leaves the panel out (lib/sideChatWindowHost).
 */
export async function openSideChatWindow(projectId: string, runId: string): Promise<WebviewWindow | null> {
  if (!projectId || !runId) return null
  useChatDraftsStore().flush()
  return openRunWindow(sideChatWindowLabel(runId), { sessionWindow: '1', sideChatWindow: '1', projectId, runId }, {
    title: 'Side chat — Puppeteer', width: 420, height: 720, minWidth: 320, minHeight: 400,
  })
}

async function openRunWindow(
  label: string,
  query: Record<string, string>,
  size: { title: string; width: number; height: number; minWidth: number; minHeight: number },
): Promise<WebviewWindow | null> {
  const existing = await WebviewWindow.getByLabel(label)
  if (existing) {
    await focusWindow(existing)
    return existing
  }

  const params = new URLSearchParams(query)
  const win = new WebviewWindow(label, {
    url: `index.html?${params.toString()}`,
    ...size,
    // Open on the monitor the user is working on, not the primary screen.
    ...(await centerOnCurrentMonitor(size.width, size.height)),
  })
  try {
    await whenWindowCreated(win)
  } catch (e) {
    console.error('[sessionWindow] failed to open window', e)
    useToast().toast.error(i18n.global.t('nav.windowOpenFailed', { error: String(e) }))
    return null
  }
  // Keep the menu-bar switcher in sync as this window comes and goes. The window
  // also sets its own OS title from the run name (App.vue), which refreshes the
  // tray again once that lands — this just covers the open/close edges.
  trackWindowForTray(win, { projectId: query.projectId, runId: query.runId })
  return win
}

/**
 * "Back to main window" in a session's own window: the main window comes forward
 * on this session (`preferMain`, so it does not raise this very window), then this
 * window closes.
 */
export async function dockSessionToMain(runId: string, projectId: string): Promise<void> {
  // The main window gets this run's draft through storage, not from this webview.
  useChatDraftsStore().flush()
  await emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId, runId, preferMain: true })
  await closeThisWindow()
}

/** Emitted when an agents window moves back (UX-121): the screen that shows `runId` opens its panel. */
export const AGENTS_WINDOW_DOCKED = 'agents-window:docked'
export interface AgentsWindowDocked {
  runId: string
}

/**
 * "Back to main window" in a run's agents window: the main window comes forward
 * on the run with its agents panel open, then this window closes.
 */
export async function dockAgentsToMain(runId: string, projectId: string): Promise<void> {
  await emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId, runId, preferMain: true })
  await emit<AgentsWindowDocked>(AGENTS_WINDOW_DOCKED, { runId })
  await closeThisWindow()
}
