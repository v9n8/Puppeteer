// RT-06: the backend emits the log line of every prompt it hands the engine
// (`runs::live_records::push_prompt`) to each window following the run, so a
// prompt sent from one window shows in the others. The window that sent it
// already shows it (`liveRuns.pushUser`, marked `echoPending`): there the echo
// only hands its Rewind turn and its time to that entry and adds nothing. An accepted steer
// is echoed too: by its `steer_id`, with the quote set its record
// names; a steer whose echo finds no entry (its sender stopped waiting, or
// another window) shows as a new one.

import { applyStreamEvent, createStreamState, type StreamEntry, type StreamState } from './streamEvents'

type UserEntry = Extract<StreamEntry, { kind: 'user' }>

// Pending echoes per entry list: a window following a run it did not send to
// gets every prompt echo with nothing pending and must not walk the list for
// each (AF-08). A list not seen yet (a new session, a page swapped in by
// `liveRuns.replaceEntries`) is counted once.
const pendingEchoes = new WeakMap<readonly StreamEntry[], number>()

function pendingCount(entries: readonly StreamEntry[]): number {
  let n = pendingEchoes.get(entries)
  if (n === undefined) {
    n = 0
    for (const e of entries) if (e.kind === 'user' && e.echoPending) n++
    pendingEchoes.set(entries, n)
  }
  return n
}

/** Push a prompt this window sent (`echoPending`), counted so its echo is looked for. */
export function pushSentPrompt(entries: StreamEntry[], entry: UserEntry): void {
  const n = pendingCount(entries)
  entries.push(entry)
  pendingEchoes.set(entries, n + 1)
}

/** The user entry a prompt's log line renders as, or null for any other event. */
function echoEntry(evt: unknown): UserEntry | null {
  if (!evt || typeof evt !== 'object' || (evt as Record<string, unknown>).type !== 'user') return null
  // A tool's result is never a prompt; skipping it keeps result bursts cheap.
  if (onlyToolResults(evt as Record<string, unknown>)) return null
  const tmp = createStreamState()
  applyStreamEvent(tmp, evt)
  const only = tmp.entries.length === 1 ? tmp.entries[0] : null
  return only?.kind === 'user' ? only : null
}

function onlyToolResults(evt: Record<string, unknown>): boolean {
  const content = (evt.message as Record<string, unknown> | undefined)?.content
  return Array.isArray(content) && content.length > 0
    && content.every((b) => (b as Record<string, unknown> | null)?.type === 'tool_result')
}

/**
 * The oldest entry this window pushed itself that `echo` repeats. A steer echo
 * names its `steerId`: only the entry sent under that id. Otherwise: same text
 * (trimmed, as the backend logs it), no other turn already given, and not an
 * entry sent as a steer. -1 if none.
 */
export function findEchoedEntry(entries: StreamEntry[], echo: UserEntry): number {
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (e.kind !== 'user' || !e.echoPending) continue
    if (echo.steerId) {
      if (e.steerId === echo.steerId) return i
      continue
    }
    if (e.steerId) continue
    if (e.text.trim() !== echo.text.trim()) continue
    if (e.turn !== undefined && echo.turn !== undefined && e.turn !== echo.turn) continue
    if ((e.images?.length ?? 0) !== (echo.images?.length ?? 0)) continue
    return i
  }
  return -1
}

/**
 * Apply a live `run:event` payload: a prompt this window already shows is
 * dropped (its entry takes the echo's turn and quote set); everything else goes to
 * `applyStreamEvent` as before.
 */
export function applyPromptEcho(state: Pick<StreamState, 'entries' | 'toolIndex'>, evt: unknown): void {
  // Only a prompt's log line can be an echo, and telling one reads no entry:
  // the list is searched for its pending copy only then, and only when one is.
  const echo = echoEntry(evt)
  const pending = echo ? pendingCount(state.entries) : 0
  const at = echo && pending ? findEchoedEntry(state.entries, echo) : -1
  if (echo && at >= 0) {
    const mine = state.entries[at] as UserEntry
    delete mine.echoPending
    pendingEchoes.set(state.entries, pending - 1)
    if (mine.turn === undefined && echo.turn !== undefined) mine.turn = echo.turn
    if (mine.at === undefined && echo.at !== undefined) mine.at = echo.at
    // The steer flag places it once the engine took it (lib/streamSteer).
    if (echo.steer) mine.steer = true
    // The record's set is the one rows were saved under; a steer record without one
    // saved none, so its text with the blockquote stays readable, as after a reload.
    if (echo.quoteSet) mine.quoteSet = echo.quoteSet
    else if (echo.steer) delete mine.quoteSet
    return
  }
  applyStreamEvent(state, evt)
}
