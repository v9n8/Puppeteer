// What became of a steer, as the backend's `steer_run` answers it, and the
// rules for what the composer does next. A steer can find no turn left to join
// (the turn ended while the budget dialog was open, or just before the engine
// read it): the message must then go out as a normal follow-up or come back to
// the user, never be lost. Free of Vue / `@/` imports so it can be unit-tested
// with `node --test`.

/**
 * `steered`: the engine took it into the turn in flight. `no_turn`: the session
 * is up but no turn runs, nothing was sent. `ended`: the session is over,
 * nothing was sent. `refused`: the engine refused it (the turn had ended).
 */
export type SteerOutcome = 'steered' | 'no_turn' | 'ended' | 'refused'

const OUTCOMES: readonly string[] = ['steered', 'no_turn', 'ended', 'refused']

/** The backend's answer; anything else throws, so the send reads as failed and the message is kept. */
export function parseSteerOutcome(v: unknown): SteerOutcome {
  if (typeof v === 'string' && OUTCOMES.includes(v)) return v as SteerOutcome
  throw new Error(`unexpected steer outcome: ${JSON.stringify(v)}`)
}
