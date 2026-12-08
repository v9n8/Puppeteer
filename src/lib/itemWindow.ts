// Opens THE capture window — "New note" (views/ItemWindow.vue): one shared,
// always-on-top OS window (fixed label) that keeps taking captures until it's
// closed. Opening it again focuses it and re-points its project / run. Reading
// and editing an existing note happen on the Notes screen (lib/secretNotesWindow).
//
// A pre-filled capture ("save this selection as a note") has to travel to a
// window that may not exist yet, so it goes as an event behind a ready
// handshake: a freshly spawned webview isn't listening, and Tauri events are not
// buffered.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { emit, listen } from '@tauri-apps/api/event'
import { trackWindowForTray } from '@/lib/tray'
import { nextCascadePosition } from '@/lib/windowCascade'
import { popoutLabel, popoutUrl } from '@/lib/popout'

/** What the item link commands (`link_item_run` …) and ITEM_CHANGED name. */
export type ItemKind = 'note'

/** Project / run the capture should be filed under, when opened from one. */
export interface ItemContext {
  projectId?: string | null
  runId?: string | null
}

/** Text to start a capture with (e.g. the selected run output). */
export interface ItemPrefill {
  title?: string
  content?: string
}


const CREATE_WINDOW_LABEL = 'item-create'

export const ITEM_WINDOW_READY = 'item:window-ready'
/** Sent to the create window when reopened: re-point the context (an ItemContext). */
export const ITEM_WINDOW_SET_CONTEXT = 'item:window-set-context'
export const ITEM_WINDOW_PREFILL = 'item:window-prefill'

/**
 * Broadcast after any write to a note (create, save, delete, session links —
 * the backend emits it too), so every window showing them — a different
 * webview, with its own store — refetches instead of showing stale rows.
 * Payload: `{ kind }`; no kind = any.
 */
export const ITEM_CHANGED = 'item:changed'

// Generous: the window has to boot the SPA before it can listen. On timeout we
// send the prefill anyway; losing it is better than hanging the caller.
const READY_TIMEOUT_MS = 6000

function hasPrefill(prefill?: ItemPrefill): boolean {
  return !!(prefill?.title?.trim() || prefill?.content?.trim())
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
 * Wait for the window to say it is listening.
 *
 * Must be armed BEFORE the window is created, otherwise a fast start-up can ping
 * before we are listening and the prefill misses its slot.
 */
async function waitForReady(): Promise<() => Promise<void>> {
  let signal: () => void = () => {}
  const ready = new Promise<void>((resolve) => {
    signal = resolve
  })
  const unlisten = await listen(ITEM_WINDOW_READY, () => signal())
  const timer = setTimeout(signal, READY_TIMEOUT_MS)
  return async () => {
    await ready
    clearTimeout(timer)
    unlisten()
  }
}

/**
 * Open (or focus) the shared "new note" window.
 *
 * `prefill` starts the capture with text already in it; it only ever fills
 * fields that are still empty in the window, so it cannot clobber a capture the
 * user is already typing there.
 */
export async function openItemCreateWindow(
  context: ItemContext = {},
  prefill?: ItemPrefill,
): Promise<WebviewWindow> {
  const payload: ItemContext = {
    projectId: context.projectId ?? null,
    runId: context.runId ?? null,
  }

  const existing = await WebviewWindow.getByLabel(popoutLabel(CREATE_WINDOW_LABEL))
  if (existing) {
    if (await focusWindow(existing)) {
      // Already listening, so no handshake is needed.
      await emit(ITEM_WINDOW_SET_CONTEXT, payload)
      if (hasPrefill(prefill)) await emit(ITEM_WINDOW_PREFILL, prefill)
    }
    return existing
  }

  const params = new URLSearchParams({ itemWindow: '1', mode: 'create' })
  if (context.projectId) params.set('projectId', context.projectId)
  if (context.runId) params.set('runId', context.runId)

  const awaitReady = hasPrefill(prefill) ? await waitForReady() : null

  const win = new WebviewWindow(popoutLabel(CREATE_WINDOW_LABEL), {
    url: popoutUrl(`index.html?${params.toString()}`),
    title: 'New — Puppeteer',
    width: 420,
    height: 600,
    minWidth: 340,
    minHeight: 380,
    // Opens focused, so start on top; the window lowers itself on blur unless
    // pinned (see useFloatingWindow).
    alwaysOnTop: true,
    ...(await nextCascadePosition()),
  })
  win.once('tauri://error', (e) => {
    console.error('[itemWindow] failed to open create window', e)
  })
  trackWindowForTray(win)

  if (awaitReady) {
    await awaitReady()
    await emit(ITEM_WINDOW_PREFILL, prefill)
  }
  return win
}
