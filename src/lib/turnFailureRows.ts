// Which rows of components/StreamLog.vue a cut turn joins: a failed `result`
// and the turn's "Stopped mid-turn" mark (components/sessions/TurnCutMark.vue)
// read each other, so the result shows nothing and the mark carries its numbers.
// Kept free of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.
import type { TurnCutReason } from './turnCut.ts'

/** The numbers of a turn's `result` that its row shows. */
export interface ResultStatsLike {
  duration_ms?: number
  num_turns?: number
  total_tokens?: number
  cost_usd?: number
  cost_estimated?: boolean
}

interface EntryLike extends ResultStatsLike {
  kind: string
  is_error?: boolean
  reason?: TurnCutReason
  steer?: boolean
}

type Translate = (key: string, params?: Record<string, unknown>) => string

export interface FailureRows {
  /** Failed result index → the reason of its turn's mark. */
  cutOf: Map<number, TurnCutReason>
  /** Mark index → the failed result of its turn. */
  statsOf: Map<number, ResultStatsLike>
  /** What entry `i` reads from the other row, for its v-memo; '' when it reads nothing. */
  key: (i: number) => string
}

/**
 * Pair each `turn_cut` mark with the failed result of the same turn (entries
 * between two prompts; a steer has no turn of its own). The backend writes the
 * mark when the cut happens, so it may land before or after the result: the
 * whole turn is scanned.
 */
export function failureRows(entries: readonly EntryLike[]): FailureRows {
  const cutOf = new Map<number, TurnCutReason>()
  const statsOf = new Map<number, ResultStatsLike>()
  const keys = new Map<number, string>()
  let mark = -1
  let failed = -1
  const link = () => {
    if (mark >= 0 && failed >= 0) {
      cutOf.set(failed, entries[mark].reason ?? '')
      statsOf.set(mark, entries[failed])
      keys.set(failed, `cut:${entries[mark].reason ?? ''}`)
      keys.set(mark, `stats:${failed}`)
    }
    mark = failed = -1
  }
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (e.kind === 'user' && !e.steer) link()
    else if (e.kind === 'turn_cut') mark = i
    else if (e.kind === 'result' && e.is_error) failed = i
  }
  link()
  return { cutOf, statsOf, key: (i) => keys.get(i) ?? '' }
}

export function formatDuration(ms?: number): string {
  if (!ms) return ''
  if (ms < 1000) return `${ms}ms`
  return `${(ms / 1000).toFixed(1)}s`
}

export function formatTokens(n?: number): string {
  if (!n) return '0'
  if (n < 1000) return String(n)
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)}k`
  return `${(n / 1_000_000).toFixed(2)}M`
}

/** A result's numbers as its header prints them: time, engine turns, tokens, cost; missing ones left out. */
export function resultStatParts(e: ResultStatsLike, t: Translate): string[] {
  const parts: string[] = []
  if (e.duration_ms) parts.push(formatDuration(e.duration_ms))
  if (e.num_turns) parts.push(t('streamLog.turns', { count: e.num_turns }))
  if (e.total_tokens) parts.push(t('streamLog.tokensSuffix', { tokens: formatTokens(e.total_tokens) }))
  if (e.cost_usd) parts.push(`${e.cost_estimated ? '~' : ''}$${e.cost_usd.toFixed(4)}`)
  return parts
}
