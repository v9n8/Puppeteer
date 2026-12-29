// The Queue waits for background subagents (BG-05). A turn that ends while a
// subagent it launched still runs is not really over: the subagent's result
// comes back as a new turn the CLI opens by itself (a wake turn), so a chip sent
// at that turn end would race the work it depends on. Only subagents hold the
// Queue; a backgrounded Bash or a Monitor does not (BG-03 as before). Free of
// Vue / `@/` imports so the rules can be unit-tested with `node --test`.
import { turnBusy, turnJustEnded, type BackgroundState } from './backgroundTasks.ts'

/**
 * How long the Queue waits, after the last subagent ended with no turn, for a
 * wake turn or the session's end before it sends anyway. Longer than the
 * backend's 3 s close (DRAIN_CLOSE_GRACE): when nothing else keeps the session
 * up it has closed by then and `run:done` sends instead, never into a closing
 * process.
 */
export const AGENT_WAIT_GRACE_MS = 8000

/**
 * Where the Queue stands with background subagents: `agents` while some run
 * after the turn, `idle` once the last one ended with no turn running yet.
 */
export type AgentWait = 'none' | 'agents' | 'idle'

type Bg = BackgroundState | null | undefined

/** Background subagents of the session (a backgrounded main session counts too). */
export function runningAgentCount(bg: Bg): number {
  // A partial snapshot (no `tasks`) has none.
  return (bg?.tasks ?? []).filter((t) => t.taskType === 'local_agent').length
}

/** The turn is over but background subagents still run: the Queue waits. */
export function waitsOnAgents(status: string | undefined, bg: Bg): boolean {
  return status === 'running' && !!bg?.turnDone && runningAgentCount(bg) > 0
}

/**
 * Enter (and the primary button) queue the draft instead of sending it. `idle`
 * too: the head chip still waits for the wake turn, and a draft sent now would
 * overtake it or land inside that turn.
 */
export function queuesOnEnter(status: string | undefined, bg: Bg, wait: AgentWait = 'none'): boolean {
  return turnBusy(status, bg) || waitsOnAgents(status, bg) || (wait === 'idle' && status === 'running')
}

/**
 * The next wait state on a new snapshot (or status) of the run on screen, and
 * whether the Queue sends its first chip now. Snapshots can come in either order
 * around a wake turn (the last agent gone, then the turn; or the turn first), so
 * only a turn end ever sends, never the last agent's end alone. Subagents seen
 * after the turn wait from any state: a session opened (`prev` null) while they
 * run waits on them too, yet that first snapshot never sends on its own.
 */
export function agentWaitStep(
  state: AgentWait, status: string | undefined, prev: Bg, next: Bg,
): { state: AgentWait; drain: boolean } {
  if (turnJustEnded(prev, next)) {
    return waitsOnAgents(status, next) ? { state: 'agents', drain: false } : { state: 'none', drain: true }
  }
  // The process ended (`run:done` sends through the due path) or a turn runs (a
  // wake turn, a follow-up, or the backend closed the session's input).
  if (status !== 'running' || !next?.turnDone) return { state: 'none', drain: false }
  if (runningAgentCount(next) > 0) return { state: 'agents', drain: false }
  if (state === 'agents') return { state: 'idle', drain: false }
  return { state, drain: false }
}

/** The fallback wait ran out and still nothing came: the Queue sends now. */
export function agentWaitGraceDue(state: AgentWait, status: string | undefined, bg: Bg): boolean {
  return state === 'idle' && status === 'running' && !!bg?.turnDone && runningAgentCount(bg) === 0
}
