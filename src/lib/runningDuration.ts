// How a running counter shows a duration: a ticking clock (agents panel,
// background tasks, the cards of a live run) or a running value the engine
// reported. Whole seconds, floored like a clock, in the spaced style of
// lib/turnActivity formatActivityDuration. From one minute on a row of whole
// seconds reads the same before and after it finishes; otherwise the finished
// label rounds, so the two are at most 1 s apart. Free of Vue / `@/` imports so
// it can be unit-tested with `node --test`.

/** A running duration as a ticking counter shows it: "9s", "2m 10s", "1h 05m"; never negative. */
export function formatRunningDuration(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000))
  const pad = (n: number) => String(n).padStart(2, '0')
  if (secs < 60) return `${secs}s`
  const mins = Math.floor(secs / 60)
  if (mins < 60) return `${mins}m ${pad(secs % 60)}s`
  return `${Math.floor(mins / 60)}h ${pad(mins % 60)}m`
}

/** The fields of a run-log entry the tool-card clock reads (lib/streamEvents StreamEntry). */
export interface ToolLike {
  kind: string
  result?: unknown
  /** Epoch ms from the call's step marks; engine-agnostic (Claude and Codex). */
  startedAt?: number
  endedAt?: number
  /** The engine's own `tool_progress` count (Claude only). */
  elapsedSecs?: number
}

/**
 * A tool card counts up each second: the run is live and the call has a start
 * mark but no result or end mark yet. History and a dead log never tick.
 */
export function toolTicks(e: ToolLike, live: boolean): boolean {
  return live && e.kind === 'tool' && !e.result && e.endedAt === undefined && typeof e.startedAt === 'number'
}

/**
 * Seconds a running tool card shows: from its start mark while it ticks, else
 * the engine's progress; undefined (the card's idle word) when there is neither.
 */
export function toolRunningSecs(e: ToolLike, live: boolean, now: number): number | undefined {
  if (toolTicks(e, live) && e.startedAt !== undefined) return Math.max(0, Math.floor((now - e.startedAt) / 1000))
  return e.elapsedSecs || undefined
}

/**
 * An Agent card's subtitle shows its duration only once the card's tool clock
 * stops: while it ticks, the right-hand "running · X" span carries the one live
 * time (also between the sub-agent's done and its tool result).
 */
export function subtitleShowsDuration(e: ToolLike, live: boolean): boolean {
  return !toolTicks(e, live)
}
