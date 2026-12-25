// AF-08: what a live run's per-frame flush (`liveRuns.flushEvents`) needs from
// the transcript, without walking all of it each frame: on a long session a
// burst of events used to cost a full pass over `entries` per flush.

import { isDebugLogLevel, pushStderrLine, type StreamEntry } from './streamEvents'

// Arrays already scanned in full once. Paging and a dropped echo swap the
// array (`liveRuns.replaceEntries`); a new one is scanned in full again.
const scanned = new WeakSet<readonly StreamEntry[]>()

/**
 * sessionId / model of the newest `system` entry this flush can have added.
 * A system entry is only ever pushed by a `system`/`init` event, so after the
 * first sight of `entries` the batch's own init events are all there is to
 * read; reading them, not the tail of `entries`, also holds when the fold
 * spliced inside the batch. Only the keys found are set.
 */
export function scanNewSystem(entries: readonly StreamEntry[], batch: readonly unknown[]): { sessionId?: string; model?: string } {
  const found: { sessionId?: string; model?: string } = {}
  if (!scanned.has(entries)) {
    scanned.add(entries)
    for (const e of entries) {
      if (e.kind !== 'system') continue
      if (e.sessionId) found.sessionId = e.sessionId
      if (e.model) found.model = e.model
    }
    return found
  }
  for (const p of batch) {
    const e = p as Record<string, unknown> | null
    if (e?.type !== 'system' || e.subtype !== 'init') continue
    if (typeof e.session_id === 'string' && e.session_id) found.sessionId = e.session_id
    if (typeof e.model === 'string' && e.model) found.model = e.model
  }
  return found
}

// No stream payload (plain JSON from the backend) can carry this key.
const OUTPUT = Symbol('run:output')

export interface QueuedOutput {
  [OUTPUT]: true
  line: string
  isStderr: boolean
  level?: string
}

/** A `run:output` line queued with the frame's stream events, so both fold in arrival order. */
export function queuedOutput(line: string, isStderr: boolean, level?: string): QueuedOutput {
  return { [OUTPUT]: true, line, isStderr, level }
}

/** Fold `payload` when it is a queued output line (true); anything else is left to the stream fold (false). */
export function applyQueuedOutput(entries: StreamEntry[], payload: unknown): boolean {
  if (!payload || typeof payload !== 'object' || !(OUTPUT in payload)) return false
  const { line, isStderr, level } = payload as QueuedOutput
  if (level && level !== 'error') {
    if (!isDebugLogLevel(level)) entries.push({ kind: 'log', level, text: line })
  } else if (isStderr) pushStderrLine(entries, line)
  return true
}
