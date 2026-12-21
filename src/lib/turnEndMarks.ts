// Reading the backend's `_puppeteer_turn_end` log records (src-tauri/src/runs/turn_marks.rs):
// when an answer finished, stamped on the answer's last entry so the row under it
// (lib/turnActions) can show the time on hover. A live run writes one right after
// each `result`; a session mirrored from an engine transcript, which has no
// `result`, gets one carrying the transcript's own `duration_ms`. The record is not
// an entry of its own. Kept free of Vue / DOM / `@/` imports so it can be
// unit-tested with `node --test`.

export const TURN_END_TYPE = '_puppeteer_turn_end'

interface EntryLike {
  kind: string
  steer?: boolean
  turnEndAt?: number
  turnDurationMs?: number
}

const finite = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined)

/**
 * Stamp the answer the mark ends: the last entry, past any steer the result
 * moved after itself (lib/streamSteer). A mark right after a prompt (nothing
 * answered it in the loaded log) is ignored. A new object replaces the entry
 * (the log's v-memo keys on identity).
 */
export function applyTurnEnd(state: { entries: EntryLike[] }, e: Record<string, unknown>): void {
  const at = finite(e.at)
  if (at === undefined) return
  const duration = finite(e.duration_ms)
  for (let i = state.entries.length - 1; i >= 0; i--) {
    const entry = state.entries[i]
    if (entry.kind === 'user' && entry.steer) continue
    if (entry.kind === 'user') return
    state.entries[i] = { ...entry, turnEndAt: at, ...(duration !== undefined ? { turnDurationMs: duration } : {}) }
    return
  }
}
