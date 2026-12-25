// The main window's half of the side chat window (SE-41, lib/sideChatWindow):
// it gives a main session's panel to its window, mirrors it while it is away
// (`store.away`), forwards the main window's entry points to it, and takes the
// panel back on a dock or once the window is gone. Installed once per webview
// from main.ts (RunView is not mounted on every screen, yet a dock or a roster
// can arrive any time). Every webview also answers the window's references:
// the one that writes the main session's composer adds it (`composerWindowLabel`).
import { nextTick, watch } from 'vue'
import { emit, listen } from '@tauri-apps/api/event'
import { WebviewWindow, getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { composerWindowLabel } from '@/lib/quoteAppend'
import { focusSideChatWindow, openSideChatWindow, sideChatWindowLabel } from '@/lib/sessionWindow'
import { sideChatDraftKey, sideChatTabDraftKey } from '@/lib/sideChatComposer'
import { openKeptSession } from '@/lib/sideChatKeep'
import { clearSideOfPrompts } from '@/lib/sideChatNotify'
import { appendSideChatRef, openSideChatRef } from '@/lib/sideChatRefActions'
import {
  REPLY_MS, DOCK_ACK_MS, SIDE_CHAT_WINDOW_EVENTS as EV, acceptRoster, hostDockFallback, hostEntry, hostOnAck, hostOnForward, hostOnReady, parseDock,
  parseMainRunId, parseReady, parseReference, parseReferenceDone, parseRoster, parseSideIds, requestReply, sideChatBundle,
  sideChatCanMove, sideChatDraftsToApply, sideChatFromBundle, sideChatRoster, type HostEntry, type SideChatBundle, type SideChatBus,
  type SideChatPanelState, type SideChatRefResult, type SideChatWindowAction,
} from '@/lib/sideChatWindow'
import { WINDOWS_CHANGED } from '@/lib/windowsOverlay'
import { IS_POPOUT_WINDOW, IS_SESSION_WINDOW, IS_SIDE_CHAT_WINDOW } from '@/lib/windowMode'
import { useChatDraftsStore } from '@/stores/chatDrafts'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'
import { useSideChatsStore } from '@/stores/sideChats'

/** main run id → what the main window gave its window, and what waits for it. */
const entries = new Map<string, HostEntry>()
/** Main sessions whose window is being opened: a label lookup does not find it yet. */
const opening = new Set<string>()
/** Labels of windows that handed their panel back and are closing: no longer away. */
const docked = new Set<string>()
/** Labels whose `tauri://destroyed` is watched. */
const watched = new Set<string>()

const bus: SideChatBus = {
  emit: (event, payload) => emit(event, payload),
  listen: (event, handler) => listen(event, ({ payload }) => handler(payload)),
}

function myLabel(): string {
  try {
    return getCurrentWebviewWindow().label
  } catch {
    return ''
  }
}

function send(event: string, payload: object) {
  emit(event, payload).catch((e) => {
    console.error('side chat window: sending failed', event, JSON.stringify(payload).length, 'bytes', e)
  })
}

/** The bundle of a panel of this webview: its tabs, both draft keys of each, its running turns. */
export function sideChatBundleHere(st: SideChatPanelState, visible?: boolean): SideChatBundle {
  const drafts = useChatDraftsStore()
  const live = useLiveRunsStore()
  return sideChatBundle(st, {
    draftKeys: (tab) => [...new Set([sideChatTabDraftKey(tab), sideChatDraftKey(tab.key)])],
    draftOf: (key) => (key in drafts.drafts ? drafts.get(key) : null),
    running: (tab) => !!tab.side && (live.sessions.get(tab.side.id)?.status ?? tab.side.status) === 'running',
    visible,
  })
}

/**
 * Take a bundle into this webview: the drafts first (a composer reads its
 * draft once, when it mounts), then the panel; its running turns are listened to.
 */
export function takeSideChatBundle(mainRunId: string, b: SideChatBundle) {
  const drafts = useChatDraftsStore()
  const live = useLiveRunsStore()
  for (const [key, d] of sideChatDraftsToApply(b.drafts, drafts.get)) drafts.set(key, d)
  useSideChatsStore().byMain.set(mainRunId, sideChatFromBundle(b))
  for (const tab of b.tabs) {
    const s = tab.side
    if (!s || !b.running.includes(s.id) || live.isListening(s.id)) continue
    live.activate(s.id, s.project_id).catch((e) => console.warn('side chat window: listening to a running side chat failed', s.id, e))
  }
}

/**
 * S is back here: from a dock (its bundle), or its window went without one
 * (what was frozen at the click if it never took the panel, else listed from
 * the backend and shown). Actions it never ran are done here (useSideChatWindow).
 */
function takeBack(mainRunId: string, bundle: SideChatBundle | null, ran: readonly string[] | null) {
  const store = useSideChatsStore()
  const back = hostDockFallback(entries.get(mainRunId), bundle, ran)
  if (back.bundle) takeSideChatBundle(mainRunId, back.bundle)
  store.away.delete(mainRunId)
  entries.delete(mainRunId)
  const prev = store.returned.get(mainRunId)
  store.returned.set(mainRunId, { seq: (prev?.seq ?? 0) + 1, show: !back.bundle, actions: [...(prev?.actions ?? []), ...back.actions] })
}

function watchWindow(mainRunId: string, label: string) {
  if (watched.has(label)) return
  watched.add(label)
  WebviewWindow.getByLabel(label).then((win) => {
    if (!win) {
      watched.delete(label)
      return
    }
    return win.once('tauri://destroyed', () => {
      watched.delete(label)
      docked.delete(label)
      // Gone without handing its panel back (a crash, a trash of its session): listed from the backend here.
      if (useSideChatsStore().away.has(mainRunId) && entries.get(mainRunId)?.label === label) takeBack(mainRunId, null, null)
    })
  }).catch((e) => {
    watched.delete(label)
    console.warn('side chat window: watching the window failed', label, e)
  })
}

/** Mark S away with its window `label`, found without this main window opening it (a reload here). */
function adopt(mainRunId: string, label: string) {
  const store = useSideChatsStore()
  if (!store.away.has(mainRunId)) store.away.set(mainRunId, sideChatRoster(null, false))
  store.byMain.delete(mainRunId)
  if (!entries.has(mainRunId)) entries.set(mainRunId, { ...hostEntry(label, null), sent: true, acked: true })
  watchWindow(mainRunId, label)
}

/**
 * Whether S's side chat is in its own window, asked by label (the main window
 * switched to S, or a window came or went). Found unknown: away from now on,
 * its roster asked for. Gone while away: the panel comes back here.
 */
export async function recheckSideChatWindow(mainRunId: string): Promise<boolean> {
  if (opening.has(mainRunId)) return true
  const store = useSideChatsStore()
  const label = sideChatWindowLabel(mainRunId)
  let win: WebviewWindow | null = null
  try {
    win = await WebviewWindow.getByLabel(label)
  } catch (e) {
    console.warn('side chat window: lookup failed', mainRunId, e)
    return store.away.has(mainRunId)
  }
  if (win && !docked.has(label)) {
    if (!store.away.has(mainRunId)) {
      adopt(mainRunId, label)
      send(EV.rosterRequest, { mainRunId })
    }
    return true
  }
  if (!win && store.away.has(mainRunId) && !opening.has(mainRunId)) takeBack(mainRunId, null, null)
  return false
}

/**
 * Move S's panel into its own window (or bring that window forward), `reveal`
 * selecting a side chat there. False when it did not move: the window did not
 * open, or a tab is being opened or sent.
 */
export async function detachSideChat(mainRunId: string, projectId: string, reveal?: string): Promise<boolean> {
  const store = useSideChatsStore()
  if (store.away.has(mainRunId)) {
    if (reveal) await forwardSideChatAction(mainRunId, { kind: 'reveal', sideRunId: reveal })
    else await focusSideChatWindow(mainRunId)
    return true
  }
  if (opening.has(mainRunId)) return true
  const snap = store.byMain.get(mainRunId) ?? null
  if (snap && !sideChatCanMove(snap.tabs)) return false
  const label = sideChatWindowLabel(mainRunId)
  docked.delete(label)
  opening.add(mainRunId)
  let win: WebviewWindow | null = null
  try {
    store.away.set(mainRunId, sideChatRoster(snap, false))
    store.byMain.delete(mainRunId)
    // The panel's composer is gone: what it typed last is in the drafts store now.
    await nextTick()
    const queued: SideChatWindowAction[] = reveal ? [{ kind: 'reveal', sideRunId: reveal, id: crypto.randomUUID() }] : []
    entries.set(mainRunId, hostEntry(label, snap ? sideChatBundleHere(snap, true) : null, queued))
    win = await openSideChatWindow(projectId, mainRunId).catch((e) => {
      console.error('side chat window: opening failed', mainRunId, e)
      return null
    })
  } finally {
    opening.delete(mainRunId)
  }
  if (!win) {
    if (snap) store.byMain.set(mainRunId, snap)
    store.away.delete(mainRunId)
    entries.delete(mainRunId)
    return false
  }
  watchWindow(mainRunId, label)
  return true
}

/** One of the main window's entry points for S, done in S's window (queued until it holds the panel); it comes forward. */
export async function forwardSideChatAction(mainRunId: string, action: SideChatWindowAction): Promise<void> {
  // One id per action: a dock names the ones its window ran, the rest run here.
  const a = { ...action, id: action.id ?? crypto.randomUUID() }
  const e = entries.get(mainRunId)
  if (e) {
    const next = hostOnForward(e, a)
    entries.set(mainRunId, next.entry)
    if (next.send) send(EV.action, { to: e.label, mainRunId, action: a })
  }
  await focusSideChatWindow(mainRunId)
}

/** A click on a side chat reference: its tab shown where the side chat lives (SE-40; a pop-out asks the main window). */
export function openSideChatRefAnywhere(mainRunId: string, sideRunId: string, projectId: string): void {
  if (IS_SESSION_WINDOW && !IS_SIDE_CHAT_WINDOW) return send(EV.revealRequest, { mainRunId, sideRunId, projectId })
  if (useSideChatsStore().away.has(mainRunId)) void forwardSideChatAction(mainRunId, { kind: 'reveal', sideRunId })
  else openSideChatRef(mainRunId, sideRunId)
}

/** The window's "Add to session": done by the webview that writes S's composer; 'timeout' when none answered. */
export async function sendSideChatRef(mainRunId: string, sideRunId: string): Promise<SideChatRefResult | 'timeout'> {
  const me = myLabel()
  const writer = await composerWindowLabel(mainRunId)
  const ask = { event: EV.reference, payload: { mainRunId, sideRunId, writer, from: me } }
  const got = await requestReply<unknown>(bus, ask, EV.referenceDone, crypto.randomUUID(), REPLY_MS)
  return got === 'timeout' ? got : parseReferenceDone(got, me)?.result ?? 'timeout'
}

/** The window gives S's panel back; false when the main window did not take it. */
export async function handBackSideChat(mainRunId: string, bundle: SideChatBundle | null, ran: string[]): Promise<boolean> {
  try {
    const ask = { event: EV.dock, payload: { mainRunId, bundle, ran } }
    const got = await requestReply<unknown>(bus, ask, EV.dockAck, crypto.randomUUID(), DOCK_ACK_MS)
    return got !== 'timeout'
  } catch (e) {
    // Not sent (too large, IPC down): the window still closes; the main window lists the tabs once it is gone.
    console.error('side chat window: handing the panel back failed', mainRunId, JSON.stringify(bundle).length, 'bytes', e)
    return false
  }
}

async function installHost() {
  const store = useSideChatsStore()
  const bad = (event: string, payload: unknown) => console.warn('side chat window: malformed event', event, payload)
  await listen(EV.ready, ({ payload }) => {
    const p = parseReady(payload)
    if (!p) return bad(EV.ready, payload)
    const { entry, reply } = hostOnReady(entries.get(p.mainRunId), p.label)
    adopt(p.mainRunId, p.label)
    entries.set(p.mainRunId, entry)
    send(EV.handoff, { to: p.label, mainRunId: p.mainRunId, ...reply })
  })
  await listen(EV.handoffAck, ({ payload }) => {
    const id = parseMainRunId(payload)
    const e = id ? entries.get(id) : undefined
    if (!id || !e) return
    const { entry, flush } = hostOnAck(e)
    entries.set(id, entry)
    for (const action of flush) send(EV.action, { to: entry.label, mainRunId: id, action })
  })
  await listen(EV.roster, ({ payload }) => {
    const p = parseRoster(payload)
    if (!p) return bad(EV.roster, payload)
    if (!acceptRoster(store.away.has(p.mainRunId), p.reply) || docked.has(p.label)) return
    adopt(p.mainRunId, p.label)
    store.away.set(p.mainRunId, p.panel)
  })
  await listen(EV.dock, ({ payload }) => {
    const p = parseDock(payload)
    if (!p) return bad(EV.dock, payload)
    const label = sideChatWindowLabel(p.mainRunId)
    docked.add(label)
    watchWindow(p.mainRunId, label)
    takeBack(p.mainRunId, p.bundle, p.ran)
    send(EV.dockAck, { requestId: p.requestId })
  })
  // "Open as new session" in the window: this window's History and prompts follow, as in the panel,
  // and this window opens the session (SE-47): the side chat window may close with its last tab.
  await listen(EV.kept, async ({ payload }) => {
    const p = parseSideIds(payload)
    if (!p) return bad(EV.kept, payload)
    clearSideOfPrompts(useLiveRunsStore().sessions.get(p.sideRunId)?.permissionQueue ?? [])
    await useRunsStore().fetchRuns(p.projectId).catch((e) => console.warn('side chat window: refreshing History failed', e))
    // openRunFromTray takes the main session's own project first; the side chat's is only its hint.
    await openKeptSession({ projectId: p.projectId, runId: p.sideRunId }, { projectId: p.projectId, runId: p.mainRunId })
  })
  await listen(EV.revealRequest, ({ payload }) => {
    const p = parseSideIds(payload)
    if (!p) return bad(EV.revealRequest, payload)
    if (store.away.has(p.mainRunId)) void forwardSideChatAction(p.mainRunId, { kind: 'reveal', sideRunId: p.sideRunId })
    else void detachSideChat(p.mainRunId, p.projectId, p.sideRunId)
  })
  await listen(WINDOWS_CHANGED, () => {
    for (const id of [...store.away.keys()]) void recheckSideChatWindow(id)
  })
  // A notification click on an away side chat: its window shows the tab.
  watch(() => [...store.reveals].filter(([id]) => store.away.has(id)), (list) => {
    for (const [id, sideRunId] of list) {
      store.dropReveal(id)
      void forwardSideChatAction(id, { kind: 'reveal', sideRunId })
    }
  })
  // This window reloaded: the open side chat windows say what they hold.
  send(EV.rosterRequest, {})
}

/** Once per webview, after Pinia. */
export async function installSideChatWindowEvents(): Promise<void> {
  const me = myLabel()
  if (!me) return
  try {
    await listen(EV.reference, ({ payload }) => {
      const p = parseReference(payload, me)
      if (!p) return
      send(EV.referenceDone, { requestId: p.requestId, to: p.from, result: appendSideChatRef(p.mainRunId, p.sideRunId) })
    })
    if (!IS_SESSION_WINDOW && !IS_POPOUT_WINDOW) await installHost()
  } catch {
    /* running outside the Tauri shell */
  }
}
