// What became of a steer, as the backend's `steer_run` answers it, and the
// rules for what the composer does next. A steer can find no turn left to join
// (the turn ended while the budget dialog was open, or just before the engine
// read it): the message must then go out as a normal follow-up or come back to
// the user, never be lost. Free of Vue / `@/` imports so it can be unit-tested
// with `node --test`.
import { sideChatsField } from './draftSideChats.ts'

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

/** What `steer_run` answers: the verdict, the id the steer went out under and the quote set its log record names. */
export interface SteerAck {
  outcome: SteerOutcome
  /** The id the steer went out under; absent from an older backend (a bare string answer). */
  steerId?: string
  /** The quote set its log record names; null when none was saved. */
  quoteSet: string | null
}

const nonEmpty = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined)

/** `{ outcome, steer_id?, quote_set? }`, or the bare outcome string of an older backend (no set). Anything else throws. */
export function parseSteerAck(v: unknown): SteerAck {
  if (v && typeof v === 'object' && !Array.isArray(v)) {
    const o = v as Record<string, unknown>
    return { outcome: parseSteerOutcome(o.outcome), steerId: nonEmpty(o.steer_id), quoteSet: nonEmpty(o.quote_set) ?? null }
  }
  return { outcome: parseSteerOutcome(v), steerId: undefined, quoteSet: null }
}

/**
 * Where a message that was not sent goes back. Typed in the composer: back
 * into it while this run is on screen and nothing new was typed, else the
 * run's first chip. From a chip: the same chip, first.
 */
export function returnPlace(at: { fromQueue: boolean; sameRunOnScreen: boolean; composerEmpty: boolean }): 'composer' | 'queue' {
  return !at.fromQueue && at.sameRunOnScreen && at.composerEmpty ? 'composer' : 'queue'
}

/** A message as the composer handed it over, as a draft again: file paths become attached files. */
export function returnedDraft<I, Q>(msg: { text: string; images: I[]; filePaths: string[]; quotes: Q[]; sideChats?: string[] }) {
  return {
    text: msg.text,
    images: [...msg.images],
    files: msg.filePaths.map((path) => ({ name: path.split(/[\\/]/).filter(Boolean).pop() ?? path, path })),
    quotes: [...msg.quotes],
    ...sideChatsField(msg.sideChats),
  }
}

/**
 * The composer holds nothing new. The sent message's own quote cards and side
 * chat chips don't count: they still show while it sends, until it is known to be sent.
 */
export function composerEmptyBesides(
  draft: { text: string; images: unknown[]; files: unknown[]; quotes: { id: string }[]; sideChats?: string[] },
  sentQuoteIds: ReadonlySet<string>,
  sentSideChats: ReadonlySet<string> = new Set(),
): boolean {
  return !draft.text.trim() && !draft.images.length && !draft.files.length && draft.quotes.every((q) => sentQuoteIds.has(q.id))
    && (draft.sideChats ?? []).every((id) => sentSideChats.has(id))
}

/**
 * Whether run `id` is running now: its live session's status, else the runs
 * list's, as `currentStatus` reads them for the run on screen. Read after the
 * budget dialog, not before: the turn may have ended while it was open.
 */
export function isRunningNow(liveStatus: string | undefined, runs: readonly { id: string; status: string }[], id: string): boolean {
  return (liveStatus ?? runs.find((r) => r.id === id)?.status) === 'running'
}

/**
 * A composer steer that was handed over (`taken`) but not sent comes back,
 * never lost: held `steer` when the engine refused it, `failed` when its
 * fallback follow-up failed. Null otherwise: sent, declined before it was
 * taken, or not a steer (a failed typed message goes back into the composer).
 */
export function unsentSteer<M>(result: string, steer: boolean, taken: M | undefined): { message: M; hold: 'steer' | 'failed' } | null {
  if (!steer || taken === undefined) return null
  if (result === 'returned') return { message: taken, hold: 'steer' }
  return result === 'failed' ? { message: taken, hold: 'failed' } : null
}

/**
 * A follow-up the budget dialog queued with a time ("Send at"): `sendMessage`
 * answers `declined` as for Cancel, but only "Send at" took the message
 * (every other decline comes before `take`). Handled, so "Send and next" moves on.
 */
export function wasScheduled(result: string, taken: unknown): boolean {
  return result === 'declined' && taken !== undefined
}
