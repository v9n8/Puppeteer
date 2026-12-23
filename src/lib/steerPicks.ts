// A steer goes into the turn in flight, which keeps the model and effort it
// started with; a message always runs with the picks it was sent or queued
// with (UX-172). So picks that name another model or effort wait for the turn
// to end instead of steering it (UX-179).
// Relative imports only: node --test loads this file as is.
import type { QueuedPicks } from './queuedPicks.ts'
import { EFFORT_LEVELS } from './engineOptions.ts'
import { tierLabel } from './subagentModel.ts'

/** The turn in flight as its run row names it (`RunRecord.model` / `.effort`). */
export interface RunningTurn {
  model?: string | null
  effort?: string | null
}

const differs = (a: string | null | undefined, b: string | null | undefined) => !!a && !!b && a !== b

/** False when `picks` name a model or an effort other than the turn's. A value
 *  missing on either side is not compared (exact strings: `[1m]` counts). */
export function steerFits(
  turn: RunningTurn | null | undefined,
  picks: Pick<QueuedPicks, 'model' | 'effort'> | null | undefined,
): boolean {
  return !picks || (!differs(turn?.model, picks.model) && !differs(turn?.effort, picks.effort))
}

/** A queued chip's `opus-4-5 · High`; '' without picks (a legacy item). */
export function picksLabel(picks: QueuedPicks | null | undefined, t: (key: string) => string): string {
  if (!picks) return ''
  const level = picks.effort
  const effort = level && (EFFORT_LEVELS as readonly string[]).includes(level) ? t(`settings.ai.effort.${level}`) : level
  return tierLabel({ model: picks.model, effort })
}
