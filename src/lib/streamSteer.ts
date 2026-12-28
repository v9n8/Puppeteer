// Where a steer sits in a chat log. A steer is a message sent while the agent
// runs (`runs::steer_run`); Claude folds it into the running turn between tool
// calls, but one that lands after the last tool call is taken as the prompt of
// a next engine turn. Its log line then sits above the answer the running turn
// was already writing, which would fold that answer into the steer's turn.
// Kept free of Vue / DOM / `@/` imports so it can be unit-tested with
// `node --test`.
import type { StreamEntry, StreamState } from './streamEvents'

// What an engine turn the engine ran on its own (after a steer) is made of. A
// prompt, an injected nudge, worker results or anything else means something
// else started it.
const ENGINE_TURN_KINDS = new Set(['system', 'text', 'thinking', 'tool', 'log', 'error', 'model-fallback', 'notice'])
// What may sit between a steer the engine did not use and its turn's result.
const UNUSED_STEER_TAIL_KINDS = new Set(['text', 'thinking', 'log', 'error', 'system', 'model-fallback', 'notice'])

/**
 * Call right after a `result` is pushed. When the engine turn it closes was
 * started by no prompt (the engine ran a steer as its next prompt), and the
 * previous engine turn holds a steer after its last main tool call, move that
 * steer below the previous result, where the engine took it. Waiting for this
 * second result keeps a steer the engine folded into its turn (answered in
 * that turn's only result) in place. Moved entries get their `toolIndex` back.
 */
export function moveLateSteers(state: Pick<StreamState, 'entries' | 'toolIndex'>): void {
  const { entries } = state
  const prevResult = previousResult(entries, entries.length - 1)
  if (prevResult < 0) return
  const at = unusedSteer(entries, prevResult)
  if (at < 0) return
  const [steer] = entries.splice(at, 1)
  entries.splice(prevResult, 0, steer)
  for (let i = at; i < prevResult; i++) {
    const e = entries[i]
    if (e.kind === 'tool' && e.id) state.toolIndex.set(e.id, i)
  }
}

/** The `result` before the engine turn that ends at `end`, when nothing but engine output sits between them; else -1. */
function previousResult(entries: readonly StreamEntry[], end: number): number {
  for (let i = end - 1; i >= 0; i--) {
    const e = entries[i]
    if (e.kind === 'result') return i
    if (!isSub(e) && !ENGINE_TURN_KINDS.has(e.kind)) return -1
  }
  return -1
}

/**
 * A steer in the engine turn ending at `resultAt`, after the turn's first
 * output and with no main tool call after it; else -1. A steer that opens its
 * turn (right after the prompt, or one already moved below a result) stays.
 */
function unusedSteer(entries: readonly StreamEntry[], resultAt: number): number {
  for (let i = resultAt - 1; i >= 0; i--) {
    const e = entries[i]
    if (e.kind === 'user') return e.steer && !opensTurn(entries, i) ? i : -1
    if (!isSub(e) && !UNUSED_STEER_TAIL_KINDS.has(e.kind)) return -1
  }
  return -1
}

/** No output of the main agent sits between the turn's start and `at`. */
function opensTurn(entries: readonly StreamEntry[], at: number): boolean {
  for (let i = at - 1; i >= 0; i--) {
    const e = entries[i]
    if (e.kind === 'user' || e.kind === 'result') return true
    if (!isSub(e) && (e.kind === 'text' || e.kind === 'thinking' || e.kind === 'tool')) return false
  }
  return true
}

function isSub(e: StreamEntry): boolean {
  return 'sub' in e && !!e.sub
}
