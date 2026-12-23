// Side chat (TU-09): a quick question beside a session, on a hidden fork of it
// (`runs::side_chat` in Rust). Which sessions offer one, what its refusals mean,
// what the panel does next, and the "Bring back" quote it hands the main
// composer. Kept free of Vue / Tauri / `@/` imports so it can be unit-tested
// with `node --test`.
import { effectiveEffort } from './composerChips'
import type { EffortLevel } from './engineOptions'
import { isHooksOffLog } from './hooksOffNotice'
import { CONTINUED_ELSEWHERE } from './mirroredSession'
import { entryOrTextQuote, type DraftQuote } from './quote'
import { resumeStyleFor } from './slashCommand'
import { isContextLostMark, parseStreamLogWindow, type StreamEntry } from './streamEvents'

/** The open side chat of a main session (`side_chat_get` / `side_chat_open`). */
export interface SideChat {
  id: string
  main_run_id: string
  project_id: string
  engine: string
  status: string
  session_id: string | null
  title: string | null
  /** Byte offset of its log where its own turns start (before: the copied main session). */
  from: number
  /** False: the history is shown, but the model starts afresh. */
  conversation: boolean
}

interface SideChatSource {
  status: string
  engine: string
  role?: string | null
  conductor_run_id?: string | null
}

/** Why a session offers no side chat (Fork's codes, `run.fork.errors.*`); null = it does. Running is fine. */
export function sideChatBlockReason(run: SideChatSource): 'engine' | 'fork_worker' | 'not_started' | null {
  if (run.engine !== 'claude' && run.engine !== 'codex') return 'engine'
  if (run.role === 'worker' || run.conductor_run_id) return 'fork_worker'
  if (run.status === 'fetched') return 'not_started'
  return null
}

export function canSideChat(run: SideChatSource): boolean {
  return sideChatBlockReason(run) === null
}

/** Why a typed `/btw` cannot use the side chat here (message key); null = it can. */
export function sideChatAskBlock(run: SideChatSource | null | undefined, isSessionWindow: boolean): string | null {
  if (isSessionWindow) return 'run.sideChat.errors.popout'
  const reason = run ? sideChatBlockReason(run) : 'not_started'
  return reason ? `run.sideChat.errors.${reason}` : null
}

/**
 * What `/btw` does with its question once the panel is open or opening: `send`
 * it, `hold` it for the main turn's end (Codex opens then, and sends it), tell
 * the user the side chat is `busy` (a side turn, a send or a held message
 * already), or nothing because the open `failed` (the panel shows why).
 */
export function sideChatAskStep(s: {
  phase: string | null; hasSide: boolean; held: boolean; sending: boolean; sideRunning: boolean
}): 'send' | 'hold' | 'busy' | 'failed' {
  if (s.phase === null || s.phase === 'error') return 'failed'
  if (s.held || s.sending || s.sideRunning || s.phase === 'opening') return 'busy'
  return s.hasSide ? 'send' : 'hold'
}

/** Menu action (View ▸ Side Chat): rebindable in the keymap, no default shortcut. */
export const SIDE_CHAT_ACTION = 'view.sideChat'

/** A side chat only reads until the user picks another mode in its panel. */
export const SIDE_CHAT_DEFAULT_MODE = 'plan'

/** The side chat's own picks (its panel's picker); '' = none, the side run keeps its own. */
export interface SideChatPicks {
  model: string
  effort: string
  /** The account pick as a run row stores it: '' = the project / global default. */
  account: string
  style: string
}

/**
 * A new side chat starts on what the main composer shows when it opens, unsent
 * picks included: its model (the run's own while the selection is not ready),
 * the effort level its chip shows, the account of its engine and its style
 * pick. Never the permission mode: a side chat starts in plan.
 */
export function sideChatSeed(main: {
  engine: string
  model: string
  runModel?: string | null
  effort: string
  claudeAccountId?: string | null
  codexAccountId?: string | null
  stylePick: string
}): SideChatPicks {
  const account = main.engine === 'codex' ? main.codexAccountId : main.claudeAccountId
  return {
    model: main.model || main.runModel?.trim() || '',
    effort: main.effort,
    account: account?.trim() || '',
    style: main.stylePick.trim(),
  }
}

/**
 * What a side turn resumes with. The side run is hidden from every run list, so
 * the panel cannot read what it stored: it sends what its picker shows, the
 * effort level included (a pick the model does not take falls back to
 * `defaultEffort`, as the picker shows it). No level at all, and a style on a
 * slash command, are left out.
 */
export function sideChatResumeArgs(
  st: SideChatPicks & { mode: string },
  levels: readonly EffortLevel[],
  defaultEffort: string,
  prompt: string,
): { permissionMode: string; model?: string; effort?: string; style?: string } {
  return {
    permissionMode: st.mode,
    model: st.model || undefined,
    effort: effectiveEffort(st.effort, levels, defaultEffort) || undefined,
    style: resumeStyleFor(prompt, st.style || undefined),
  }
}

/** Refusals of the side chat commands, each with its own message (`run.sideChat.errors.*`). */
export const SIDE_CHAT_ERRORS = [
  'run_active',
  'run_trashed',
  'engine',
  'fork_worker',
  'not_started',
  'no_log',
  'fork_point_unknown',
  'source_busy',
  'side_of_side',
  'not_side_chat',
] as const

/** The message key of a refusal; null for any other error (shown as is). */
export function sideChatErrorKey(error: unknown): string | null {
  const code = String(error)
  // A synced session the CLI went on with elsewhere: Fork's own message.
  if (code === CONTINUED_ELSEWHERE) return 'mirroredSession.continued.message'
  return (SIDE_CHAT_ERRORS as readonly string[]).includes(code) ? `run.sideChat.errors.${code}` : null
}

export interface SideChatStepState {
  /** The main session's engine. */
  engine: string
  mainRunning: boolean
  side: Pick<SideChat, 'status' | 'session_id'> | null
  /** A message waits to go to the side chat. */
  held: boolean
}

/**
 * What the panel does now: `open` the side chat, `wait` for the main turn to
 * end (Codex refuses to fork a thread that runs a turn), send the `held`
 * message, or nothing. A Codex side chat forks its thread at its first send,
 * so that send waits too while the main session runs.
 */
export function sideChatStep(s: SideChatStepState): 'open' | 'wait' | 'send-held' | 'none' {
  const codexBusy = s.engine === 'codex' && s.mainRunning
  if (!s.side) return codexBusy ? 'wait' : 'open'
  if (!s.held) return 'none'
  return codexBusy && !s.side.session_id ? 'wait' : 'send-held'
}

/** "Keep as session" waits while a message is held for the main turn: keeping now would drop it unsent. */
export function sideChatCanKeep(st: { held: unknown } | null | undefined): boolean {
  return !st || st.held == null
}

/** Whether the panel sends now (the button and Enter alike): never while a side turn runs or a send is in flight. */
export function sideChatCanSend(p: { hasSide: boolean; text: string; sending: boolean; sideRunning: boolean }): boolean {
  return p.hasSide && !!p.text.trim() && !p.sending && !p.sideRunning
}

/** The draft once a send settled: what was typed meanwhile, with the message back in front when it did not go out. */
export function draftAfterSend(sent: string, accepted: boolean, draftNow: string): string {
  if (accepted) return draftNow
  return draftNow.trim() ? `${sent}\n${draftNow}` : sent
}

/**
 * What a refused open does next. `source_busy` while the main turn runs waits
 * for its end (nothing finished to copy yet). With the main idle it is a Rewind
 * cutting the log for a few ms, and no turn end would wake a wait up: try once
 * more, then show the refusal.
 */
export function sideChatOpenFailure(error: unknown, mainRunning: boolean, retried: boolean): 'wait' | 'retry' | 'error' {
  if (String(error) !== 'source_busy') return 'error'
  if (mainRunning) return 'wait'
  return retried ? 'error' : 'retry'
}

/**
 * Coming back to a session: `fetch` the side chat the backend keeps (none known
 * here yet), reload the panel's `history`, `send-held` a message whose main turn
 * ended while another session was on screen, `open` one that waited for it, or
 * nothing. A side chat shown or hidden alike: this never shows a hidden panel.
 */
export function sideChatRestore(
  known: { side: Pick<SideChat, 'status' | 'session_id'> | null; phase: string; held: string | null } | undefined,
  engine: string,
  mainRunning: boolean,
): 'fetch' | 'history' | 'send-held' | 'open' | 'none' {
  if (!known) return 'fetch'
  if (known.side) {
    const held = known.held !== null
    return held && sideChatStep({ engine, mainRunning, side: known.side, held }) === 'send-held' ? 'send-held' : 'history'
  }
  return known.phase === 'wait' && !mainRunning ? 'open' : 'none'
}

/**
 * What a Side chat request does: the button toggles (`hide` a shown panel), the
 * menu (and /btw) never hides: it shows, focuses, or `retry`s an open that failed.
 */
export function sideChatOpenStep(
  known: { visible: boolean; side: unknown; phase: string } | undefined,
  from: 'button' | 'menu',
): 'begin' | 'show' | 'hide' | 'focus' | 'retry' {
  if (!known) return 'begin'
  if (!known.visible) return 'show'
  if (from === 'button') return 'hide'
  return !known.side && known.phase === 'error' ? 'retry' : 'focus'
}

/** X (or the button) on a shown panel: a side chat is kept, hidden; with none made yet there is nothing to keep. */
export function sideChatHideStep(known: { side: unknown }): 'hide' | 'drop' {
  return known.side ? 'hide' : 'drop'
}

/** Side chat run ids of every panel state, shown or hidden: the dock, the tray and notifications skip them. */
export function sideChatIds(states: Iterable<{ side: Pick<SideChat, 'id'> | null }>): Set<string> {
  return new Set([...states].flatMap((s) => (s.side ? [s.side.id] : [])))
}

/** A side chat answer brought back to the main composer: a quote of the side chat's message, marked as such. */
export function sideChatQuote(
  id: string,
  excerpt: string,
  sideRunId: string,
  anchor: { entryId?: string; block?: number; start: number; end: number } | null | undefined,
  note?: string,
): DraftQuote {
  const ref = anchor?.entryId ? { entryId: anchor.entryId, block: anchor.block ?? 0, start: anchor.start, end: anchor.end } : null
  return { ...entryOrTextQuote(id, excerpt, sideRunId, ref, note), origin: 'side_chat' }
}

/** The panel's entries: the side chat's own log records, either engine. */
export function sideChatEntries(records: string[]): StreamEntry[] {
  return parseStreamLogWindow(records).entries
}

// Rows of the side chat's log the panel leaves out: the init banner, the info
// notes and session marks written again at every resume, and the context-lost
// marks (the panel's fixed warning says that instead), and the hooks-off
// notice (the session bar's chip says that). Other warnings, errors and the
// account-switch stop mark stay.
function isSideChatInternal(e: StreamEntry): boolean {
  if (e.kind === 'system') return true
  return e.kind === 'log' && (e.level === 'info' || isContextLostMark(e) || isHooksOffLog(e))
}

/** The entries the panel shows: its turns, without the internal rows. */
export function sideChatVisibleEntries(entries: StreamEntry[]): StreamEntry[] {
  return entries.filter((e) => !isSideChatInternal(e))
}

/**
 * Whether the panel shows its fixed no-conversation warning: nothing was
 * carried over at open, or the log (`entries`, before the panel's filter) says
 * the context was lost. The log is what survives a restart, where
 * `conversation` reads true again once a turn saved a session id.
 */
export function sideChatContextLost(conversation: boolean, entries: StreamEntry[]): boolean {
  return !conversation || entries.some(isContextLostMark)
}

/** The panel's fixed "Context from" line: its message key, with the main session's title when it has one. */
export function sideChatContextLine(
  title: string | null | undefined,
): { key: 'run.sideChat.contextFrom'; params: { title: string } } | { key: 'run.sideChat.contextFromUntitled' } {
  const name = title?.trim()
  return name ? { key: 'run.sideChat.contextFrom', params: { title: name } } : { key: 'run.sideChat.contextFromUntitled' }
}

/** `items` without the side chats (`sideIds`): the dock and the tray list sessions. */
export function withoutSideChats<T extends { runId: string }>(items: Iterable<T>, sideIds: ReadonlySet<string>): T[] {
  return [...items].filter((i) => !sideIds.has(i.runId))
}
