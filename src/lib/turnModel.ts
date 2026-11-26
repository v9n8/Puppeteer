// Where the turns of a chat log start and end — the one source both
// lib/turnActivity (fold blocks) and lib/turnActions (rows of buttons) build
// on, so the two cannot disagree. Kept free of Vue / DOM / `@/` imports so it
// can be unit-tested with `node --test`.
//
// A user turn opens at a `user` entry. Inside it the engine may answer several
// times: each `result` closes one engine turn, and whatever follows it before
// the next prompt (a conductor nudge, a background task waking the agent, a
// resume) is an engine turn of its own. Logs imported from the CLI carry no
// `result`, so there a user turn is a single engine turn, except that a
// background task's wake-up chip opens a new one, as it did when it was shown
// as a prompt. A session mark (resume, fork, stop) or an interrupt marker
// left after an engine turn's last entry belongs to none: rows of buttons
// stay under the answer.

export interface TurnModelEntry {
  kind: string
  text?: string
  streaming?: boolean
  /** Written by a subagent (see lib/streamEvents `StreamEntry`). */
  sub?: boolean
  /** Who injected an `injected` entry (see lib/streamEvents `StreamEntry`). */
  source?: string
  /** A session mark `log` line (see lib/streamEvents `stderrEntry`). */
  mark?: boolean
  /** Codex's `commentary` / `final_answer` on a text entry (see lib/streamEvents `StreamEntry`). */
  phase?: string
}

/** One engine turn: the entries from its first one to its `result`. */
export interface EngineTurn {
  /** The `user` entry of the user turn it belongs to; -1 when that is before the loaded window. */
  promptAt: number
  /**
   * The entry it follows: the prompt for the user turn's first engine turn,
   * the previous engine turn's `result` or a wake-up chip after that; -1 at
   * the window head.
   */
  openAt: number
  /** First and last entry, inclusive; `to` is the `result` when there is one. */
  from: number
  to: number
  /** The `result` that closed it; null while it is open (running) or in a log without results. */
  resultAt: number | null
  /** Its last step written by the main agent (see `isMainStep`); -1 when it has none. */
  lastStep: number
  /** It holds work of a subagent. */
  hasSub: boolean
  /** It is the open engine turn of a running log. */
  running: boolean
}

/**
 * A thinking block worth a line on screen: it has text, or is still streaming
 * (the "thinking" indicator). Most blocks arrive with only a signature and no
 * text; once settled they are kept in the entries (indices stay put) but shown
 * nowhere and not counted.
 */
export function hasThinkingText(e: TurnModelEntry): boolean {
  return e.kind === 'thinking' && (!!e.text?.trim() || !!e.streaming)
}

/** A step of the main agent's work: a tool call or a thinking block with text, not a subagent's. */
export function isMainStep(e: TurnModelEntry): boolean {
  return (e.kind === 'tool' || hasThinkingText(e)) && !e.sub
}

/**
 * Whether a main-agent text at `at` is its engine turn's answer rather than
 * commentary between steps. Codex says which (`phase`); otherwise, and for
 * Claude, text after the turn's last step is the answer.
 */
export function isAnswerText(e: TurnModelEntry, at: number, turn: Pick<EngineTurn, 'lastStep'>): boolean {
  if (e.phase === 'final_answer') return true
  if (e.phase === 'commentary') return false
  return at > turn.lastStep
}

/** A line that marks where a turn stopped, not part of it, when nothing of the turn follows it. */
function isTrailingMark(e: TurnModelEntry): boolean {
  return (e.kind === 'log' && !!e.mark) || (e.kind === 'injected' && e.source === 'interrupt' && !e.sub)
}

/** A background task waking the main agent: the work after it is a new engine turn. */
function isWakeUp(e: TurnModelEntry): boolean {
  return e.kind === 'injected' && e.source === 'task' && !e.sub
}

/**
 * The engine turns of a log, in order; an engine turn with no entries (a
 * prompt right after a `result`, or only marks) is left out. While `running`,
 * the last one is the running one unless a `result` already closed it or a
 * mark follows it.
 */
export function engineTurns(entries: readonly TurnModelEntry[], running: boolean): EngineTurn[] {
  const turns: EngineTurn[] = []
  let promptAt = -1
  let openAt = -1

  const close = (to: number, resultAt: number | null) => {
    const from = openAt + 1
    while (to >= from && isTrailingMark(entries[to])) to--
    if (to < from) return
    let lastStep = -1
    let hasSub = false
    for (let i = from; i <= to; i++) {
      if (isMainStep(entries[i])) lastStep = i
      if (entries[i].sub) hasSub = true
    }
    const isRunning = running && resultAt === null && to === entries.length - 1
    turns.push({ promptAt, openAt, from, to, resultAt, lastStep, hasSub, running: isRunning })
  }

  for (let i = 0; i < entries.length; i++) {
    const kind = entries[i].kind
    if (kind === 'user') {
      close(i - 1, null)
      promptAt = openAt = i
    } else if (kind === 'result') {
      close(i, i)
      openAt = i
    } else if (isWakeUp(entries[i])) {
      close(i - 1, null)
      openAt = i
    }
  }
  close(entries.length - 1, null)
  return turns
}
