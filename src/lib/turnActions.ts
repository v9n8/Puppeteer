// The row of buttons under each chat turn (components/sessions/MsgActions.vue,
// placed by components/StreamLog.vue): where a row goes, what text it acts on,
// which buttons it shows. Kept free of Vue / Tauri / `@/` imports so it can be
// unit-tested with `node --test`.
import { engineTurns } from './turnModel.ts'

export type TurnSide = 'question' | 'answer'

export type TurnAction =
  | 'copy' | 'quote' | 'quoteMain' | 'bookmark' | 'fullscreen' | 'fullscreenTurn' | 'saveNote' | 'fork' | 'editResend' | 'resend' | 'rewind'

/** Features a gated button needs on; the others are always offered. */
export const TURN_ACTION_FEATURES = {
  quote: 'text_tools.selection.quote',
  quoteMain: 'text_tools.selection.quote',
  saveNote: 'productivity.notes',
  rewind: 'sessions.rewind',
  editResend: 'sessions.rewind',
  resend: 'sessions.rewind',
} as const

/** A row, keyed in `turnFooters` by the entry it is rendered under. */
export interface TurnFooter {
  side: TurnSide
  /**
   * Entries the row acts on, inclusive: the `user` entry itself for a
   * question, one engine turn (lib/turnModel) for an answer.
   */
  from: number
  to: number
  /**
   * The `user` entry of the row's user turn, which Fork and Bookmark act on
   * (a later engine turn's row too); -1 when it is before the loaded window.
   */
  promptAt: number
  /** There is text to copy / quote / show (an answer may be tool calls only). */
  hasText: boolean
  /**
   * Where "Rewind to here" goes: the turn of this question's prompt line, or
   * for an answer the one of the next question (the state the answer left).
   * Null when that prompt carries no `turn` or is not loaded, and for
   * an engine turn that another one of the same question follows.
   */
  rewindTurn: number | null
  /** A question's prompt time (epoch ms); absent in a log written before prompts carried one. */
  sentAt?: number
  /**
   * An answer's length: the `result`'s `duration_ms`, else the one a mirrored
   * log's end mark carries. Never worked out from two times.
   */
  durationMs?: number
  /** When an answer finished (epoch ms), from its end mark (lib/turnEndMarks). */
  endedAt?: number
}

interface EntryLike {
  kind: string
  text?: string
  is_error?: boolean
  turn?: number
  /** Written by a subagent (see lib/streamEvents `StreamEntry`). */
  sub?: boolean
  /** The engine's id of the message a text came from (see lib/streamEvents `StreamEntry`). */
  mid?: string
  /** A prompt's time (a turn-cut mark's `at` is a string); a result's length; an answer's end mark (see lib/streamEvents `StreamEntry`). */
  at?: unknown
  duration_ms?: number
  turnEndAt?: number
  turnDurationMs?: number
}

/** Entries folded into a turn's block (lib/turnActivity `memberOf`): not part of the answer. */
type Folded = { has(i: number): boolean }

const turnOf = (e: EntryLike | undefined): number | null =>
  e?.kind === 'user' && typeof e.turn === 'number' ? e.turn : null

// What an answer entry contributes to the turn's text: assistant prose, and a
// result's own text (the parser blanks it when it repeats the last message).
// Tool calls, thinking, failures and a subagent's prose are not part of the answer.
function answerText(e: EntryLike): string {
  if (e.sub) return ''
  if (e.kind === 'text' || (e.kind === 'result' && !e.is_error)) return e.text?.trim() ? e.text : ''
  return ''
}

/**
 * The turn's answer as the markdown it was rendered from: every answer text in
 * `[from, to]` that is not `folded` (the narration a closed block hides), one
 * blank line apart.
 */
export function turnAnswerText(entries: readonly EntryLike[], from: number, to: number, folded?: Folded): string {
  const parts: string[] = []
  for (let i = from; i <= to && i < entries.length; i++) {
    const text = folded?.has(i) ? '' : answerText(entries[i])
    if (text) parts.push(text.trim())
  }
  return parts.join('\n\n')
}

/**
 * The text a row's action works on: a question's prompt; an answer's text
 * outside the turn's block (`folded` left out), except for the whole-turn
 * view, which shows every entry and so needs every answer text as its Copy MD
 * source.
 */
export function turnActionText(entries: readonly EntryLike[], f: TurnFooter, action: TurnAction, folded?: Folded): string {
  if (f.side === 'question') {
    const e = entries[f.from]
    return e?.kind === 'user' ? e.text ?? '' : ''
  }
  return turnAnswerText(entries, f.from, f.to, action === 'fullscreenTurn' ? undefined : folded)
}

/**
 * Where a quote of the turn's answer points: the first answer text in
 * `[from, to]` that is not `folded` and carries a message id; -1 when none.
 */
export function answerAnchorAt(entries: readonly EntryLike[], from: number, to: number, folded?: Folded): number {
  for (let i = from; i <= to && i < entries.length; i++) {
    const e = entries[i]
    if (e.kind === 'text' && e.mid && !folded?.has(i) && answerText(e)) return i
  }
  return -1
}

/**
 * Where the rows go. The question row sits under each `user` entry; an answer
 * row sits under the last entry of each engine turn (lib/turnModel: a `result`
 * closes one, so a question answered several times gets several rows).
 * Compactions, injected messages and tool calls stay inside their engine turn.
 * Entries before the first `user` entry are the tail of a turn whose prompt is
 * outside the loaded window, so they get answer rows too. An answer with
 * neither text nor a tool call of the main agent has no row. While `running`,
 * the open engine turn is still being written: it gets no row. Its question
 * keeps its row; the buttons that change the run (Rewind, Edit and resend,
 * Resend, Fork) hide themselves while it runs.
 */
export function turnFooters(entries: readonly EntryLike[], running: boolean): Map<number, TurnFooter> {
  const footers = new Map<number, TurnFooter>()
  const turns = engineTurns(entries, running)
  let next = 0
  // The last answer row since the latest prompt: rewinding to the next prompt's
  // turn keeps the conversation up to this answer (an engine turn with no row, e.g. a lone resume marker,
  // may sit in between).
  let lastAnswer: TurnFooter | null = null
  // Rows in entry order: a question as its prompt comes, an answer as its engine turn ends.
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (e.kind === 'user') {
      if (lastAnswer) lastAnswer.rewindTurn = turnOf(e)
      lastAnswer = null
      const question: TurnFooter = { side: 'question', from: i, to: i, promptAt: i, hasText: !!e.text?.trim(), rewindTurn: turnOf(e) }
      if (typeof e.at === 'number') question.sentAt = e.at
      footers.set(i, question)
    }
    const turn = turns[next]
    if (turn?.to !== i) continue
    next++
    if (turn.running) continue
    let hasContent = false
    let hasText = false
    for (let k = turn.from; k <= i; k++) {
      if (answerText(entries[k])) hasText = hasContent = true
      else if (entries[k].kind === 'tool' && !entries[k].sub) hasContent = true
    }
    if (hasContent) {
      lastAnswer = { side: 'answer', from: turn.from, to: i, promptAt: turn.promptAt, hasText, rewindTurn: null, ...answerTimes(entries, turn.from, i) }
      footers.set(i, lastAnswer)
    }
  }
  return footers
}

/** The answer's length and finish time in `[from, to]`: only the keys that are known. */
function answerTimes(entries: readonly EntryLike[], from: number, to: number): Pick<TurnFooter, 'durationMs' | 'endedAt'> {
  let resultMs: number | undefined
  let markMs: number | undefined
  let endedAt: number | undefined
  for (let k = from; k <= to; k++) {
    const e = entries[k]
    if (e.kind === 'result' && typeof e.duration_ms === 'number') resultMs = e.duration_ms
    if (typeof e.turnDurationMs === 'number') markMs = e.turnDurationMs
    if (typeof e.turnEndAt === 'number') endedAt = e.turnEndAt
  }
  const durationMs = resultMs ?? markMs
  return { ...(durationMs !== undefined ? { durationMs } : {}), ...(endedAt !== undefined ? { endedAt } : {}) }
}

/**
 * The v-memo key of a row: where it is, what it shows and its times, so a
 * time that lands later (an end mark, a prompt echo) redraws it.
 */
export function footerMemoKey(f: TurnFooter | undefined): string {
  if (!f) return ''
  return `${f.side}:${f.from}:${f.to}:${f.hasText ? 1 : 0}:${f.rewindTurn ?? ''}:${f.sentAt ?? ''}:${f.durationMs ?? ''}:${f.endedAt ?? ''}`
}

/** Entry index of the prompt a row's turn starts with; -1 when it is before the loaded window. */
export function turnPromptAt(f: TurnFooter): number {
  return f.promptAt
}

export interface TurnActionContext {
  hasText: boolean
  /** The surface has a session to quote into right now. */
  hasQuoteTarget: boolean
  /** The surface has a second Quote target, the main session (the side chat's log). */
  hasQuoteMainTarget?: boolean
  /** The surface files notes (it declares a capture). */
  canSaveNote: boolean
  /** The surface can rewind to this row's turn now (a turn to go back to, session stopped). */
  canRewind?: boolean
  /** The surface can fork its session now (a stopped Claude / Codex session). */
  canFork?: boolean
  /** The surface can edit and resend this question now: it rewinds like Rewind (UX-30). */
  canEditResend?: boolean
  /** This side of the turn is bookmarked; null / absent = it cannot be bookmarked here. */
  bookmarked?: boolean | null
  /**
   * The session is synced from the CLI: the buttons that write into it show
   * disabled on every row, pointing to Fork (lib/mirroredSession).
   */
  mirrored?: boolean
}

/** What a synced session offers disabled instead of leaving out. */
const SYNCED_DISABLED: readonly TurnAction[] = ['editResend', 'resend', 'rewind']

interface TurnButtons {
  primary: TurnAction[]
  overflow: TurnAction[]
  /** Shown but not clickable; absent when none. */
  disabled?: TurnAction[]
}

/**
 * Buttons of a row: the frequent ones inline, the rare ones behind `⋯`. An
 * empty `overflow` means no `⋯` button. Rewind cuts the session, so it comes
 * last, below a divider. Bookmark sits inline on both sides, as in AWOG. Fork
 * is on the answer only: the fork keeps the whole turn. Edit and resend sits
 * inline on the question: clicking only fills the composer, the rewind waits
 * for its Send. Resend sits behind `⋯` of the question, above Rewind: same
 * conditions, but it rewinds and sends the old text at once. On a session
 * synced from the CLI those three show disabled (`disabled`), Fork stays.
 */
export function turnActions(
  side: TurnSide,
  isOn: (featureId: string) => boolean,
  ctx: TurnActionContext,
): TurnButtons {
  const buttons = turnButtons(side, isOn, ctx)
  if (!ctx.mirrored) return buttons
  const disabled = [...buttons.primary, ...buttons.overflow].filter((a) => SYNCED_DISABLED.includes(a))
  return disabled.length ? { ...buttons, disabled } : buttons
}

function turnButtons(side: TurnSide, isOn: (featureId: string) => boolean, ctx: TurnActionContext): TurnButtons {
  const synced = !!ctx.mirrored
  const rewind: TurnAction[] = (ctx.canRewind || synced) && isOn(TURN_ACTION_FEATURES.rewind) ? ['rewind'] : []
  const bookmark: TurnAction[] = typeof ctx.bookmarked === 'boolean' ? ['bookmark'] : []
  if (side === 'question') {
    const canEdit = ctx.canEditResend || synced
    const primary: TurnAction[] = ctx.hasText ? ['copy'] : []
    if (canEdit && isOn(TURN_ACTION_FEATURES.editResend)) primary.push('editResend')
    if (ctx.hasText) primary.push('fullscreen')
    const resend: TurnAction[] = canEdit && isOn(TURN_ACTION_FEATURES.resend) ? ['resend'] : []
    return { primary: [...primary, ...bookmark], overflow: [...resend, ...rewind] }
  }
  const primary: TurnAction[] = []
  if (ctx.hasText) {
    primary.push('copy')
    if (ctx.hasQuoteTarget && isOn(TURN_ACTION_FEATURES.quote)) primary.push('quote')
    if (ctx.hasQuoteMainTarget && isOn(TURN_ACTION_FEATURES.quoteMain)) primary.push('quoteMain')
  }
  primary.push(...bookmark)
  if (ctx.hasText) primary.push('fullscreen')
  primary.push('fullscreenTurn')
  const overflow: TurnAction[] =
    ctx.hasText && ctx.canSaveNote && isOn(TURN_ACTION_FEATURES.saveNote) ? ['saveNote'] : []
  if (ctx.canFork) overflow.push('fork')
  return { primary, overflow: [...overflow, ...rewind] }
}
