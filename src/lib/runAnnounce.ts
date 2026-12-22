// What the run log's screen-reader live region says (RunStatusAnnouncer.vue):
// one short line when the run on screen changes state, never streamed text.
// Inputs are store fields both engines feed through the backend (run status,
// pending permission, message queue), so Claude and Codex read the same.
// Kept free of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.

export type RunPhase = 'idle' | 'running' | 'permission' | 'question' | 'done' | 'failed' | 'cancelled'
export type AnnounceKind = 'started' | 'permission' | 'question' | 'finished' | 'failed' | 'stopped' | 'queued'

export interface AnnounceSnapshot {
  runId: string | null
  phase: RunPhase
  /** Messages waiting in the run's queue. */
  queued: number
}

/** The run's phase from its status (`runs.ts` RunStatus) and the tool of its first pending permission. */
export function runPhase(o: { runStatus: string | null | undefined; pendingTool: string | null | undefined }): RunPhase {
  switch (o.runStatus) {
    case 'running':
      if (!o.pendingTool) return 'running'
      return o.pendingTool.toLowerCase() === 'askuserquestion' ? 'question' : 'permission'
    case 'done':
    case 'failed':
    case 'cancelled':
      return o.runStatus
    default:
      return 'idle'
  }
}

const ACTIVE = new Set<RunPhase>(['running', 'permission', 'question'])
const ENDED: Partial<Record<RunPhase, AnnounceKind>> = { done: 'finished', failed: 'failed', cancelled: 'stopped' }

/**
 * The line a change from `prev` to `next` says, or null. A first look or a
 * different run is a baseline: opening or switching runs says nothing. An
 * answered permission (back to running) says nothing either: the reader just
 * acted on it.
 */
export function announceFor(prev: AnnounceSnapshot | null, next: AnnounceSnapshot): AnnounceKind | null {
  if (!prev || prev.runId !== next.runId || !next.runId) return null
  if (prev.phase !== next.phase) {
    if (next.phase === 'running' && !ACTIVE.has(prev.phase)) return 'started'
    if (next.phase === 'permission' || next.phase === 'question') return next.phase
    const ended = ENDED[next.phase]
    if (ended && ACTIVE.has(prev.phase)) return ended
  }
  if (prev.queued === 0 && next.queued > 0) return 'queued'
  return null
}

/**
 * A per-kind throttle: the same kind passes at most once per `minGapMs`, later
 * ones in that window are dropped; kinds do not throttle each other.
 */
export function createAnnounceGate(minGapMs = 2000): (kind: AnnounceKind, now: number) => boolean {
  const last = new Map<AnnounceKind, number>()
  return (kind, now) => {
    const t = last.get(kind)
    if (t !== undefined && now - t < minGapMs) return false
    last.set(kind, now)
    return true
  }
}
