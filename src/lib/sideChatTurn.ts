// What a side chat's live process is doing (SE-55): a turn, or nothing but
// waiting on background tasks its turn left behind. The run stays `running`
// while one lives (BG-01), so the panel must not read `running` as "a turn is
// in progress": that showed a spinner and Stop on a side chat whose answer was
// done. Reads the backend's snapshot through `backgroundTasks.ts`, like the main
// composer. Free of Vue / `@/` imports so it can be unit-tested with `node --test`.
import { waitsOnBackground, type BackgroundState } from './backgroundTasks.ts'

/** idle: no live process · turn: a turn runs (or unknown) · waiting: turn over, only background tasks keep it live */
export type SideTurn = 'idle' | 'turn' | 'waiting'

/**
 * No snapshot yet counts as a turn (the safe side: never Send into one that may
 * still run). A turn over with no task left is a turn too: the backend is about
 * to close the process, and a message then could race that close.
 */
export function sideTurn(status: string | undefined, bg: BackgroundState | null | undefined): SideTurn {
  if (status !== 'running') return 'idle'
  return waitsOnBackground(status, bg) ? 'waiting' : 'turn'
}

/** What the send gate (`sideChatCanSend`'s `sideRunning`) and the Stop/Send swap read. */
export function sideTurnBusy(t: SideTurn): boolean {
  return t === 'turn'
}

/** Background tasks still running in the waiting state (the composer's count), else 0. */
export function sideBgCount(status: string | undefined, bg: BackgroundState | null | undefined): number {
  return sideTurn(status, bg) === 'waiting' ? (bg?.tasks.length ?? 0) : 0
}

/**
 * The turn-end effects (log re-read, `@` list refresh) run now: a turn ended
 * (turn → waiting | idle), or the process closed after waiting (waiting → idle).
 */
export function sideTurnSettled(was: SideTurn | undefined, now: SideTurn): boolean {
  return (was === 'turn' && now !== 'turn') || (was === 'waiting' && now === 'idle')
}
