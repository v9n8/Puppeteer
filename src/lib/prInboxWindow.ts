// Opens THE PR Inbox window (views/PrInboxWindow.vue, `?prInboxWindow=1`): the
// PR review inbox on its own OS window, so it can sit beside a running session
// or on a second monitor. There is only ever ONE such window (fixed label);
// opening it again focuses it. Mirrors lib/slackWindow.ts.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { trackWindowForTray } from '@/lib/tray'
import type { ScreenTarget } from '@/lib/detachedScreens'
import { placementOptions, trackWindowBounds } from '@/lib/windowBounds'
import { awaitWindowCreated } from '@/lib/windowCreateGuard'
import { useFeaturesStore } from '@/stores/features'

/** Window label; src-tauri/capabilities/default.json grants it the app permissions. */
export const PR_INBOX_WINDOW_LABEL = 'pr-inbox'

/** The screen's route in the main window. */
export const PR_INBOX_PATH = '/pr-inbox'

/**
 * The PR Inbox has two homes (lib/windowPlacement keeps the choice, the main
 * window by default): the `/pr-inbox` screen of the main window, or this window.
 */
export const prInboxTarget: ScreenTarget = {
  screen: 'pr-inbox',
  path: PR_INBOX_PATH,
  openWindow: () => openPrInboxWindow(),
}

/**
 * Emitted by the PR Inbox window; the main window focuses itself and navigates
 * (the pop-out has no router of the app) — e.g. to /projects for "Add to
 * puppeteer". Handled in App.vue. Opening a review run goes through
 * WINDOW_OPEN_RUN of lib/sessionLinks instead, like the Slack window.
 */
export const PR_INBOX_WINDOW_OPEN_ROUTE = 'pr-inbox-window:open-route'

export interface PrInboxWindowOpenRoute {
  path: string
}

/**
 * Broadcast by the backend (src-tauri/src/pr_inbox) to every window after each
 * inbox round, with the `CachedPrInbox` (stores/prInbox): each window shows it
 * without calling GitHub itself.
 */
export const PR_INBOX_UPDATED_EVENT = 'pr-inbox://updated'

/**
 * Same, for the "My PRs" tab (stores/myPrs): the backend's `CachedMyPrs` of
 * each round.
 */
export const MY_PRS_UPDATED_EVENT = 'my-prs://updated'

/** Emitted by the backend when the user clicks a PR Inbox notification, with
 * the tab to show (`'review'` | `'mine'`, read with lib/myPrs `inboxTabOf`):
 * the main window opens the PR Inbox on it. */
export const PR_INBOX_NOTIFICATION_CLICKED = 'pr-inbox-notification-clicked'

// In-flight creation guard: two quick clicks / a
// click plus the Go menu item would otherwise both pass the getByLabel() null
// check before either window exists, and create 'pr-inbox' twice.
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

export async function openPrInboxWindow(): Promise<WebviewWindow | null> {
  // Off: no window, whichever entry asked.
  if (!(await useFeaturesStore().isOnAfterLoad('code_hosting.pr_inbox'))) return null
  // A creation started by another caller: wait for it, then just focus.
  if (creating) {
    const win = await creating
    await focusWindow(win)
    return win
  }
  const existing = await WebviewWindow.getByLabel(PR_INBOX_WINDOW_LABEL)
  if (existing) {
    await focusWindow(existing)
    return existing
  }
  // Re-check: another caller may have started creating while we awaited.
  if (creating) {
    const win = await creating
    await focusWindow(win)
    return win
  }

  creating = createPrInboxWindow()
  try {
    return await creating
  } finally {
    creating = null
  }
}

async function createPrInboxWindow(): Promise<WebviewWindow> {
  const win = new WebviewWindow(PR_INBOX_WINDOW_LABEL, {
    url: 'index.html?prInboxWindow=1',
    title: 'PR Inbox — Puppeteer',
    minWidth: 720,
    minHeight: 480,
    // Where it was last left; the first time 1100 × 780 centred on the current monitor.
    ...(await placementOptions('pr-inbox', { width: 1100, height: 780, minWidth: 720, minHeight: 480 })),
  })
  await awaitWindowCreated(win, 'prInboxWindow')
  trackWindowForTray(win)
  trackWindowBounds(win, 'pr-inbox')
  return win
}
