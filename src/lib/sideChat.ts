// Side chat (TU-09): a quick question beside a session, on a hidden fork of it
// (`runs::side_chat` in Rust). Which sessions offer one, what its refusals mean,
// what the panel does next, and the "Bring back" quote it hands the main
// composer. Kept free of Vue / Tauri / `@/` imports so it can be unit-tested
// with `node --test`.
import { entryOrTextQuote, type DraftQuote } from './quote'
import { parseStreamLogWindow, type StreamEntry } from './streamEvents'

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

/** Menu action (View ▸ Side Chat): rebindable in the keymap, no default shortcut. */
export const SIDE_CHAT_ACTION = 'view.sideChat'

/** A side chat only reads until the user picks another mode in its panel. */
export const SIDE_CHAT_DEFAULT_MODE = 'plan'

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
 * nothing.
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

/** `items` without the side chats (`sideIds`): the dock and the tray list sessions. */
export function withoutSideChats<T extends { runId: string }>(items: Iterable<T>, sideIds: ReadonlySet<string>): T[] {
  return [...items].filter((i) => !sideIds.has(i.runId))
}
