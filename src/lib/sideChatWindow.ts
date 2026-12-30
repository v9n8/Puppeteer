// The side chat in its own window (SE-41): the rules both halves follow.
//
// One main session's side chat lives in ONE place at a time: the main window's
// panel, or a window of its own (lib/sessionWindow `openSideChatWindow`). Moving
// it hands the panel's state over (tabs, picks, held messages, drafts) through
// `side-chat-window:*` events; the main window keeps only a read-only mirror
// (`SideChatAwayPanel`) for its notices, counts and references meanwhile.
// Pure: the Tauri wiring is lib/sideChatWindowHost (main window) and
// components/sessions/useSideChatWindow (the window).
import type { DraftQuote } from './quote.ts'
import type { SideChatPicks, SideChatTab } from './sideChat.ts'
import type { ChatDraft } from '../stores/chatDrafts.ts'

export const SIDE_CHAT_WINDOW_EVENTS = {
  ready: 'side-chat-window:ready',
  handoff: 'side-chat-window:handoff',
  handoffAck: 'side-chat-window:handoff-ack',
  action: 'side-chat-window:action',
  roster: 'side-chat-window:roster',
  rosterRequest: 'side-chat-window:roster-request',
  dock: 'side-chat-window:dock',
  dockAck: 'side-chat-window:dock-ack',
  kept: 'side-chat-window:kept',
  revealRequest: 'side-chat-window:reveal-request',
  reference: 'side-chat-window:reference',
  referenceDone: 'side-chat-window:reference-done',
} as const

/** The window waits this long for the main window's hand-off, then lists the tabs from the backend. */
export const HANDOFF_WAIT_MS = 3000
/** A close waits this long for a tab being opened or sent before it moves the panel back. */
export const MOVE_WAIT_MS = 3000
/** The window waits this long for the main window to take the panel back. */
export const DOCK_ACK_MS = 2000
/** A cross-window request (a reference) gives up after this long. */
export const REPLY_MS = 2000

/** A main session's panel as the main window mirrors it while it is in its own window. */
export interface SideChatAwayPanel {
  /** `side.title`: the user's name for it; a window from before it may leave it out (read as null). */
  tabs: { key: string; side: { id: string; from: number; prompt: string | null; title: string | null } | null }[]
  activeKey: string | null
  visible: boolean
  /** The side chat window has the focus. */
  focused: boolean
}

/** What the main window asks the side chat window to do (its entry points, forwarded); `id`: given by the host, once. */
export type SideChatWindowAction = (
  | { kind: 'ask'; text: string; picks?: SideChatPicks }
  | { kind: 'draft'; quote: DraftQuote; picks?: SideChatPicks }
  | { kind: 'reveal'; sideRunId: string }
) & { id?: string }

/** One main session's panel state, structurally `stores/sideChats` `SideChatState`. */
export interface SideChatPanelState {
  tabs: SideChatTab[]
  activeKey: string | null
  focusSeq: number
  visible: boolean
}

/** The panel's state as it moves between windows: plain JSON. */
export interface SideChatBundle {
  tabs: SideChatTab[]
  activeKey: string | null
  visible: boolean
  /** Side chat ids whose turn runs: the receiver listens to them. */
  running: string[]
  /** Every tab's draft by its storage key (images that did not fit storage travel too). */
  drafts: Record<string, ChatDraft>
}

function plain<T>(v: T): T {
  return JSON.parse(JSON.stringify(v)) as T
}

/** No tab is being opened or sent: the panel may move (either way). A tab waiting with a held message moves. */
export function sideChatCanMove(tabs: readonly Pick<SideChatTab, 'phase' | 'sending'>[]): boolean {
  return !tabs.some((tab) => tab.phase === 'opening' || tab.sending)
}

/**
 * The bundle of `st`: tabs still being opened are left out (their fork, once
 * made, is listed again by the receiver), `sending` reset, the active key kept
 * when its tab moves. `draftKeys` names the storage keys of a tab's draft.
 */
export function sideChatBundle(
  st: SideChatPanelState,
  o: {
    draftKeys: (tab: SideChatTab) => string[]
    draftOf: (key: string) => ChatDraft | null
    running: (tab: SideChatTab) => boolean
    visible?: boolean
  },
): SideChatBundle {
  const tabs = st.tabs.filter((tab) => tab.phase !== 'opening')
  const drafts: Record<string, ChatDraft> = {}
  for (const tab of tabs) {
    for (const key of o.draftKeys(tab)) {
      const d = o.draftOf(key)
      if (d) drafts[key] = d
    }
  }
  return plain({
    tabs: tabs.map((tab) => ({ ...tab, sending: false })),
    activeKey: tabs.some((tab) => tab.key === st.activeKey) ? st.activeKey : tabs[tabs.length - 1]?.key ?? null,
    visible: o.visible ?? st.visible,
    running: tabs.flatMap((tab) => (tab.side && o.running(tab) ? [tab.side.id] : [])),
    drafts,
  })
}

/** The panel state a bundle makes on arrival; it takes the focus. */
export function sideChatFromBundle(b: SideChatBundle): SideChatPanelState {
  return { tabs: b.tabs.map((tab) => ({ ...tab, sending: false })), activeKey: b.activeKey, focusSeq: 1, visible: b.visible }
}

/** What the main window mirrors of the window's panel: ids, titles and what is shown, nothing else. */
export function sideChatRoster(st: Omit<SideChatPanelState, 'focusSeq'> | null | undefined, focused: boolean): SideChatAwayPanel {
  return {
    tabs: (st?.tabs ?? []).map((tab) => ({
      key: tab.key, side: tab.side ? { id: tab.side.id, from: tab.side.from, prompt: tab.side.prompt, title: tab.side.title } : null,
    })),
    activeKey: st?.activeKey ?? null,
    visible: !!st?.visible,
    focused,
  }
}

/** The drafts of a bundle that differ from what the receiver has: only those are written (one writer per key). */
export function sideChatDraftsToApply(drafts: Record<string, ChatDraft>, current: (key: string) => ChatDraft): [string, ChatDraft][] {
  return Object.entries(drafts).filter(([key, d]) => JSON.stringify(d) !== JSON.stringify(current(key)))
}

/** The main window's book of one main session in its own window. */
export interface HostEntry {
  label: string
  /** Frozen at the click; sent once, at the window's first `ready`, and kept until its ack (a close before it gives it back). */
  bundle: SideChatBundle | null
  sent: boolean
  acked: boolean
  /** Actions asked for before the window took the panel. */
  queued: SideChatWindowAction[]
  /** Every action that went to the window (with the hand-off, at its ack, after it): a dock names those it ran. */
  out: SideChatWindowAction[]
}

export function hostEntry(label: string, bundle: SideChatBundle | null, queued: SideChatWindowAction[] = []): HostEntry {
  return { label, bundle, sent: false, acked: false, queued, out: [] }
}

/**
 * The window is ready: its first `ready` gets the bundle and what was asked
 * meanwhile; a later one (the window reloaded) gets no bundle (it lists the
 * tabs from the backend), nor does one this main window never opened (it
 * reloaded itself).
 */
export function hostOnReady(e: HostEntry | undefined, label: string): {
  entry: HostEntry; reply: { bundle: SideChatBundle | null; actions: SideChatWindowAction[] }
} {
  const bundle = e && !e.sent && e.label === label ? e.bundle : null
  const actions = e?.queued ?? []
  return {
    entry: { label, bundle, sent: true, acked: false, queued: [], out: actions },
    reply: { bundle, actions },
  }
}

/** An action for the window: sent now once it holds the panel, else queued. */
export function hostOnForward(e: HostEntry, a: SideChatWindowAction): { entry: HostEntry; send: boolean } {
  return e.acked ? { entry: { ...e, out: [...e.out, a] }, send: true } : { entry: { ...e, queued: [...e.queued, a] }, send: false }
}

/** The window took the panel: what was queued after the hand-off went out is sent now. */
export function hostOnAck(e: HostEntry): { entry: HostEntry; flush: SideChatWindowAction[] } {
  return { entry: { ...e, bundle: null, acked: true, queued: [], out: [...e.out, ...e.queued] }, flush: e.queued }
}

/**
 * What the main window takes back from a dock (or a window gone without one):
 * the window's own bundle, else, while it never took the panel, what was
 * frozen at the click (else nothing: listed from the backend). Actions: from a
 * dock, every one the window was sent or still owed but did not run (`ran`),
 * so a /btw sent while it closes runs here, once; from a window gone without
 * a word (`ran` null), every one while it never took the panel, else none.
 */
export function hostDockFallback(e: HostEntry | undefined, got: SideChatBundle | null, ran: readonly string[] | null): {
  bundle: SideChatBundle | null; actions: SideChatWindowAction[]
} {
  if (!e) return { bundle: got, actions: [] }
  const all = [...e.out, ...e.queued]
  const actions = ran ? all.filter((a) => !a.id || !ran.includes(a.id)) : e.acked ? [] : all
  return { bundle: got ?? (e.acked ? null : e.bundle), actions }
}

export type WindowArrivalState = 'waiting' | 'applied' | 'restored'

/**
 * The window on what arrived: apply a bundle, restore from the backend (none,
 * or too late), ignore a late one; `drop` it all, actions too, while the window
 * closes (the main window took back what it froze and runs those actions itself).
 */
export function windowArrival(
  state: WindowArrivalState, got: SideChatBundle | null | 'timeout', docking = false,
): 'apply' | 'restore' | 'ignore' | 'drop' {
  if (docking) return 'drop'
  if (state !== 'waiting') return 'ignore'
  return got && got !== 'timeout' ? 'apply' : 'restore'
}

/** A roster is mirrored while the session is away, or when it answers this window's roster request (a reload). */
export function acceptRoster(isAway: boolean, reply: boolean): boolean {
  return isAway || reply
}

/** The broadcast bus a request goes over (Tauri `emit` / `listen`). */
export interface SideChatBus {
  emit: (event: string, payload: unknown) => Promise<void>
  listen: (event: string, handler: (payload: unknown) => void) => Promise<() => void>
}

/** Emit `ask` with `requestId`, then wait for `replyEvent` carrying it; 'timeout' after `ms`. */
export async function requestReply<T>(
  bus: SideChatBus, ask: { event: string; payload: object }, replyEvent: string, requestId: string, ms: number,
): Promise<T | 'timeout'> {
  let done: (v: T | 'timeout') => void = () => {}
  const result = new Promise<T | 'timeout'>((resolve) => { done = resolve })
  const off = await bus.listen(replyEvent, (p) => {
    if (isObj(p) && p.requestId === requestId) done(p as T)
  })
  const timer = setTimeout(() => done('timeout'), ms)
  try {
    await bus.emit(ask.event, { ...ask.payload, requestId })
    return await result
  } finally {
    clearTimeout(timer)
    off()
  }
}

type Obj = Record<string, unknown>

function isObj(p: unknown): p is Obj {
  return !!p && typeof p === 'object' && !Array.isArray(p)
}

function str(v: unknown): v is string {
  return typeof v === 'string' && v.length > 0
}

function isBundle(b: unknown): b is SideChatBundle {
  return isObj(b) && Array.isArray(b.tabs) && b.tabs.every((tab) => isObj(tab) && str(tab.key))
    && Array.isArray(b.running) && isObj(b.drafts) && typeof b.visible === 'boolean'
    && (b.activeKey === null || typeof b.activeKey === 'string')
}

function isAction(a: unknown): a is SideChatWindowAction {
  if (!isObj(a) || !(a.id === undefined || str(a.id))) return false
  if (a.kind === 'ask') return typeof a.text === 'string'
  if (a.kind === 'draft') return isObj(a.quote) && typeof a.quote.excerpt === 'string'
  return a.kind === 'reveal' && str(a.sideRunId)
}

function isPanel(p: unknown): p is SideChatAwayPanel {
  return isObj(p) && Array.isArray(p.tabs)
    && p.tabs.every((tab) => isObj(tab) && str(tab.key) && (tab.side === null || (isObj(tab.side) && str(tab.side.id))))
    && (p.activeKey === null || typeof p.activeKey === 'string') && typeof p.visible === 'boolean' && typeof p.focused === 'boolean'
}

/** `{mainRunId, label}` of a `ready`. */
export function parseReady(p: unknown): { mainRunId: string; label: string } | null {
  return isObj(p) && str(p.mainRunId) && str(p.label) ? { mainRunId: p.mainRunId, label: p.label } : null
}

/** A hand-off for window `me`; null for another window or a malformed one. */
export function parseHandoff(p: unknown, me: string): { mainRunId: string; bundle: SideChatBundle | null; actions: SideChatWindowAction[] } | null {
  if (!isObj(p) || p.to !== me || !str(p.mainRunId) || !(p.bundle === null || isBundle(p.bundle))) return null
  return { mainRunId: p.mainRunId, bundle: p.bundle, actions: Array.isArray(p.actions) ? p.actions.filter(isAction) : [] }
}

/** An action for window `me`. */
export function parseAction(p: unknown, me: string): { mainRunId: string; action: SideChatWindowAction } | null {
  return isObj(p) && p.to === me && str(p.mainRunId) && isAction(p.action) ? { mainRunId: p.mainRunId, action: p.action } : null
}

/** `{mainRunId}` of a `handoff-ack`. */
export function parseMainRunId(p: unknown): string | null {
  return isObj(p) && str(p.mainRunId) ? p.mainRunId : null
}

export function parseRoster(p: unknown): { mainRunId: string; label: string; panel: SideChatAwayPanel; reply: boolean } | null {
  return isObj(p) && str(p.mainRunId) && str(p.label) && isPanel(p.panel)
    ? { mainRunId: p.mainRunId, label: p.label, panel: p.panel, reply: p.reply === true }
    : null
}

/** A roster request: for one main session, or every one (no id). */
export function parseRosterRequest(p: unknown): { mainRunId: string | null } | null {
  if (!isObj(p)) return null
  return { mainRunId: str(p.mainRunId) ? p.mainRunId : null }
}

export function parseDock(p: unknown): { requestId: string; mainRunId: string; bundle: SideChatBundle | null; ran: string[] } | null {
  return isObj(p) && str(p.requestId) && str(p.mainRunId) && (p.bundle === null || isBundle(p.bundle))
    ? { requestId: p.requestId, mainRunId: p.mainRunId, bundle: p.bundle, ran: Array.isArray(p.ran) ? p.ran.filter(str) : [] }
    : null
}

/** `kept` and `reveal-request` carry the same three ids. */
export function parseSideIds(p: unknown): { mainRunId: string; sideRunId: string; projectId: string } | null {
  return isObj(p) && str(p.mainRunId) && str(p.sideRunId) && str(p.projectId)
    ? { mainRunId: p.mainRunId, sideRunId: p.sideRunId, projectId: p.projectId }
    : null
}

/** A reference request the window `me` is the writer of. */
export function parseReference(p: unknown, me: string): { requestId: string; mainRunId: string; sideRunId: string; from: string } | null {
  return isObj(p) && p.writer === me && str(p.requestId) && str(p.mainRunId) && str(p.sideRunId) && str(p.from)
    ? { requestId: p.requestId, mainRunId: p.mainRunId, sideRunId: p.sideRunId, from: p.from }
    : null
}

export type SideChatRefResult = 'added' | 'already'

/** The writer's answer to a reference, for window `me`. */
export function parseReferenceDone(p: unknown, me: string): { requestId: string; result: SideChatRefResult } | null {
  return isObj(p) && p.to === me && str(p.requestId) && (p.result === 'added' || p.result === 'already')
    ? { requestId: p.requestId, result: p.result }
    : null
}
