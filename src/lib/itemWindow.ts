// Opens THE capture window — "New note" (views/ItemWindow.vue): one shared,
// always-on-top OS window (fixed label) that keeps taking captures until it's
// closed. Opening it again focuses it and re-points its project / run. Reading
// and editing an existing note happen on the Notes screen (lib/secretNotesWindow).
//
// A pre-filled capture ("save this selection as a note") has to travel to a
// window that may not exist yet, so it goes as an event behind a ready
// handshake: a freshly spawned webview isn't listening, and Tauri events are not
// buffered. A window that already asked the OS to close can't keep it, so the
// existing window answers each request, prefill or not (lib/itemPrefillAck), and,
// when it is closing or silent, the request goes to a fresh window once the old
// one is gone.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { emit, listen } from '@tauri-apps/api/event'
import { trackWindowForTray } from '@/lib/tray'
import { nextCascadePosition } from '@/lib/windowCascade'
import { popoutLabel, popoutUrl } from '@/lib/popout'
import { needsFreshWindow, prefillAckWaiter, waitUntilGone, type PrefillAnswer } from '@/lib/itemPrefillAck'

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

/**
 * ITEM_WINDOW_PREFILL's payload; `requestId` asks for an ITEM_WINDOW_PREFILL_ACK (a PrefillAck).
 * Without text it only asks whether the window stays open (a plain reopen).
 */
export interface ItemPrefillRequest extends ItemPrefill {
  requestId?: string
}

const CREATE_WINDOW_LABEL = 'item-create'

export const ITEM_WINDOW_READY = 'item:window-ready'
/** Sent to the create window when reopened: re-point the context (an ItemContext). */
export const ITEM_WINDOW_SET_CONTEXT = 'item:window-set-context'
export const ITEM_WINDOW_PREFILL = 'item:window-prefill'
export const ITEM_WINDOW_PREFILL_ACK = 'item:window-prefill-ack'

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
// A live window answers within milliseconds; silence means it is going away.
const ACK_TIMEOUT_MS = 1000
// Bounded: a window that neither takes the prefill nor closes must not hang the caller.
const GONE_TIMEOUT_MS = 3000
const GONE_POLL_MS = 50

function hasPrefill(prefill?: ItemPrefill): prefill is ItemPrefill {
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

function newRequestId(): string {
  return typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `p-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
}

/** Send a request to the open window and wait for its answer (null: none in time). */
async function sendPrefill(prefill: ItemPrefill): Promise<PrefillAnswer | null> {
  const requestId = newRequestId()
  const { onAck, answer } = prefillAckWaiter(requestId, ACK_TIMEOUT_MS)
  // Armed before the emit: events are not buffered.
  const unlisten = await listen(ITEM_WINDOW_PREFILL_ACK, (e) => onAck(e.payload))
  try {
    await emit(ITEM_WINDOW_PREFILL, { ...prefill, requestId } satisfies ItemPrefillRequest)
    return await answer
  } finally {
    unlisten()
  }
}

// One open at a time from this window: two captures replacing a closing window at once
// would both create the label (the second fails) and both take the one READY.
let openQueue: Promise<unknown> = Promise.resolve()

/**
 * Open (or focus) the shared "new note" window.
 *
 * `prefill` starts the capture with text already in it; it only ever fills
 * fields that are still empty in the window, so it cannot clobber a capture the
 * user is already typing there.
 */
export function openItemCreateWindow(context: ItemContext = {}, prefill?: ItemPrefill): Promise<WebviewWindow> {
  const run = openQueue.then(() => openOrCreate(context, prefill))
  openQueue = run.catch(() => {})
  return run
}

async function openOrCreate(context: ItemContext, prefill?: ItemPrefill): Promise<WebviewWindow> {
  const payload: ItemContext = {
    projectId: context.projectId ?? null,
    runId: context.runId ?? null,
  }

  const label = popoutLabel(CREATE_WINDOW_LABEL)
  const existing = await WebviewWindow.getByLabel(label)
  if (existing) {
    // Already listening, so no ready handshake is needed.
    if (await focusWindow(existing)) await emit(ITEM_WINDOW_SET_CONTEXT, payload)
    // Asked even without text (and when focus failed): a closing window would take the
    // request down with it, leaving the user with no window at all.
    const request: ItemPrefill = hasPrefill(prefill) ? prefill : {}
    if (!needsFreshWindow(await sendPrefill(request))) return existing
    // Closing (or mid-teardown, or silent): the request goes to a fresh window once
    // this one is gone; the label can't be reused before.
    const gone = await waitUntilGone(async () => !(await WebviewWindow.getByLabel(label)), GONE_TIMEOUT_MS, GONE_POLL_MS)
    if (!gone) {
      // Still there: its close() failed (it takes requests again) or it hangs. Ask once more.
      if (needsFreshWindow(await sendPrefill(request))) {
        console.warn('[itemWindow] the new-note window neither took the request nor closed')
      }
      return existing
    }
  }

  const params = new URLSearchParams({ itemWindow: '1', mode: 'create' })
  if (context.projectId) params.set('projectId', context.projectId)
  if (context.runId) params.set('runId', context.runId)

  const awaitReady = hasPrefill(prefill) ? await waitForReady() : null

  const win = new WebviewWindow(label, {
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
