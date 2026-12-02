// A running sub-agent that has shown no change for a while (UX-113): its row
// stops spinning and says how long it has been quiet. Quiet is not stuck — a
// long build or test run is one tool call with no news either — so the row
// says "no news", not "hung". The time is counted from the last change the
// panel saw, so a reload of the webview counts again from zero. Free of Vue /
// `@/` imports so it can be unit-tested with `node --test`.
import type { SubagentRow } from './subagentList.ts'

export const QUIET_AFTER_MS = 5 * 60_000

export interface Seen {
  /** What the row showed (steps, tools, tokens, doing). */
  sig: string
  /** Epoch ms it last changed. */
  at: number
}

const sigOf = (r: SubagentRow) => [r.steps, r.toolUses ?? '', r.tokens ?? '', r.doing?.text ?? ''].join('|')

/** Running rows by key with the time each last changed; finished or gone rows drop out. */
export function nextSeen(prev: ReadonlyMap<string, Seen>, rows: readonly SubagentRow[], now: number): Map<string, Seen> {
  const next = new Map<string, Seen>()
  for (const r of rows) {
    if (r.state !== 'running') continue
    const sig = sigOf(r)
    const was = prev.get(r.key)
    next.set(r.key, was && was.sig === sig ? was : { sig, at: now })
  }
  return next
}

/**
 * Rows running with no change for `QUIET_AFTER_MS` become `stale`, with how
 * long. A row that differs from what `seen` holds has just changed, also
 * before `seen` is brought up to date.
 */
export function withQuiet(rows: SubagentRow[], seen: ReadonlyMap<string, Seen>, now: number): SubagentRow[] {
  return rows.map((r) => {
    const was = r.state === 'running' ? seen.get(r.key) : undefined
    return was && was.sig === sigOf(r) && now - was.at >= QUIET_AFTER_MS ? { ...r, state: 'stale', quietMs: now - was.at } : r
  })
}
