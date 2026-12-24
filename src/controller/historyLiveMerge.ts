/**
 * Live transcript events that reach the phone around a history load.
 *
 * A load replaces the run's entries with the replayed log at its `done` batch,
 * but the run keeps streaming meanwhile: events published while the Host read
 * the log, or between its batches, would be wiped. The store keeps them here
 * and, at `done`, puts back on top of the log the ones the log lacks, in the
 * order they arrived. The Host's replay also holds lines it had logged but not
 * flushed yet, so a frame published just after `done` may already be in the
 * log: the first such echoes are dropped.
 *
 * The drain logs a line, then publishes it, in log order. So the held copies of
 * logged lines come first and match the end of the replay in order, then come
 * the new events; the echoes after `done` are the replay's last lines.
 *
 * Matching uses keys that survive the Host's replay slimming (strings over
 * 64 KB cut, inline images replaced): tool ids, message ids, prompt text, and
 * as a last resort the event's JSON with sorted keys and every string cut to
 * {@link FP_STRING} units. The desktop's `mergeTailWithLive` joins entries on
 * the same kind of anchors. Pure: no Vue, the store owns one instance.
 */

/** Most events held per run during one load; the oldest go first (they are the likeliest to be logged). */
export const HOLD_CAP = 1000
/** Log lines at the end of a replay where a live copy may be. */
export const ECHO_TAIL = 50
/** Live frames after `done` checked for echoes, at most. */
export const ECHO_FRAMES = 50
/** Lines from the replay's end an echo without an id may be: one logged but not published yet, or two
 * when the forwarder lags. Further back, an identical event is a new one. */
export const ECHO_LAST = 2
/** String units kept by a fingerprint: slimming keeps the first 64 KB, which always cover them. */
const FP_STRING = 256
const PROMPT_CHARS = 1024

/** What identifies an event in the replayed log too. `unique`: an id, so the key matches
 * wherever its line is; any other key repeats and is matched in order at the replay's end. */
export interface EventKey {
  key: string
  unique: boolean
}

function cut(v: unknown): unknown {
  if (typeof v === 'string') return v.slice(0, FP_STRING)
  if (Array.isArray(v)) return v.map(cut)
  if (v && typeof v === 'object') {
    const o = v as Record<string, unknown>
    return Object.fromEntries(Object.keys(o).sort().map((k) => [k, cut(o[k])]))
  }
  return v
}

// The Host re-serializes a live event, so key order and escaping may differ from the log line.
const fingerprint = (v: unknown): string => JSON.stringify(cut(v)) ?? ''

function blockIds(content: unknown[] | null, type: string, idField: string): string | null {
  if (!content) return null
  const ids: string[] = []
  for (const b of content) {
    const block = b && typeof b === 'object' ? (b as Record<string, unknown>) : null
    if (block?.type === type && typeof block[idField] === 'string') ids.push(block[idField] as string)
  }
  return ids.length ? ids.join('\0') : null
}

function promptText(content: unknown): string | null {
  if (typeof content === 'string') return content
  if (!Array.isArray(content)) return null
  const texts = content
    .map((b) => (b && typeof b === 'object' && (b as Record<string, unknown>).type === 'text' ? (b as Record<string, unknown>).text : null))
    .filter((t): t is string => typeof t === 'string')
  return texts.length ? texts.join('\n') : null
}

/** The key of a live stream event (null: never matched). */
export function liveEventKey(event: unknown): EventKey | null {
  if (!event || typeof event !== 'object' || Array.isArray(event)) return null
  const e = event as Record<string, unknown>
  const message = e.message && typeof e.message === 'object' ? (e.message as Record<string, unknown>) : null
  const raw = message?.content
  const content = Array.isArray(raw) ? (raw as unknown[]) : null
  if (e.type === 'user') {
    const ids = blockIds(content, 'tool_result', 'tool_use_id')
    if (ids) return { key: `r\0${ids}`, unique: true }
  }
  if (e.type === 'assistant') {
    const ids = blockIds(content, 'tool_use', 'id')
    if (ids) return { key: `t\0${ids}`, unique: true }
  }
  // Claude's own event id; nothing depends on it being there.
  if (typeof e.uuid === 'string' && e.uuid) return { key: `i\0${e.uuid}`, unique: true }
  // Claude sends one block per event under a shared message id: the content tells them apart.
  if (e.type === 'assistant' && typeof message?.id === 'string') {
    return { key: `m\0${message.id}\0${fingerprint(raw)}`, unique: true }
  }
  if (e.type === 'user') {
    const text = promptText(raw)
    if (text !== null) return { key: `p\0${text.trim().slice(0, PROMPT_CHARS)}`, unique: false }
  }
  return { key: `c\0${fingerprint(e)}`, unique: false }
}

/** A replayed line's key, and whether the Host wrote it to the log only, never as a live event. */
interface LineKey extends EventKey {
  host: boolean
}

/** The Host's own log records: its marks (`_puppeteer_*`), a turn's `turn_timing`, written before
 * the turn's result goes out, and the prompts / steers it hands the engine (stamped `at`). */
function isHostLine(e: Record<string, unknown>): boolean {
  const type = typeof e.type === 'string' ? e.type : ''
  return type.startsWith('_puppeteer_') || type === 'turn_timing' || (type === 'user' && typeof e.at === 'number')
}

/** The key of a replayed log line (null: not a JSON event). */
export function lineKey(line: string): LineKey | null {
  const t = line.trim()
  if (!t.startsWith('{')) return null
  try {
    const e: unknown = JSON.parse(t)
    const k = liveEventKey(e)
    return k && { ...k, host: isHostLine(e as Record<string, unknown>) }
  } catch {
    return null
  }
}

/** Where a copy of `k` is in `tail`, in log order from `from` (-1: none). A key without
 * an id only among the last {@link ECHO_LAST} lines, with only ids after it. */
function echoIndex(tail: LineKey[], from: number, k: EventKey): number {
  let found = -1
  let later = 0
  let idsAfter = true
  for (let i = tail.length - 1; i >= from; i--) {
    const line = tail[i]
    if (line.key === k.key && (k.unique || (later < ECHO_LAST && idsAfter))) found = i
    if (line.host) continue
    later++
    idsAfter &&= line.unique
  }
  return found
}

interface RunHolds {
  /** Events kept during the open load; null when no load is open. */
  held: unknown[] | null
  /** The load's first batch cleared the run's entries (a reload). */
  reset: boolean
  /** The last replay's lines not seen live yet, in log order; null when the echo window is closed. */
  echo: LineKey[] | null
  /** The first of them that can still arrive. */
  echoAt: number
  echoLeft: number
}

export interface LiveHolds {
  /** A load of the run starts: keep its live events from now (no-op while one is open).
   * `reset`: its first batch cleared the run's entries. */
  open(runId: string, reset?: boolean): void
  /** Right after a load: whether `event` is a copy of a line the log already gave. */
  isEcho(runId: string, event: unknown): boolean
  /** Keep a live event of the open load (a `context_usage` record is not kept). */
  keep(runId: string, event: unknown): void
  /** The load's `done`: the kept events the log lacks, in arrival order, and whether the
   * load cleared the run's entries. Closes the load. */
  settle(runId: string, lines: string[]): { fresh: unknown[]; reset: boolean }
  clear(): void
}

export function createLiveHolds(): LiveHolds {
  const runs = new Map<string, RunHolds>()

  function closeEcho(s: RunHolds): void {
    s.echo = null
    s.echoLeft = 0
  }

  return {
    open(runId, reset = false) {
      const s = runs.get(runId)
      if (s?.held) {
        s.reset ||= reset
        return
      }
      runs.set(runId, { held: [], reset, echo: null, echoAt: 0, echoLeft: 0 })
    },
    isEcho(runId, event) {
      const s = runs.get(runId)
      if (!s?.echo) return false
      s.echoLeft--
      const k = liveEventKey(event)
      const at = k ? echoIndex(s.echo, s.echoAt, k) : -1
      if (at >= 0) s.echoAt = at + 1
      // A new message or turn means the copies, if any, are all past.
      const type = event && typeof event === 'object' ? (event as Record<string, unknown>).type : null
      const fresh = at < 0 && (type === 'assistant' || type === 'user' || type === 'result')
      if (fresh || s.echoLeft <= 0 || s.echoAt >= s.echo.length) closeEcho(s)
      return at >= 0
    },
    keep(runId, event) {
      const held = runs.get(runId)?.held
      if (!held) return
      // Its effect, folded live, is already carried over the log by `mergeCodexHistory`;
      // a Claude record never matches its log copy, and folding it again could move the window.
      if (event && typeof event === 'object' && (event as Record<string, unknown>).type === 'context_usage') return
      held.push(event)
      if (held.length > HOLD_CAP) held.splice(0, held.length - HOLD_CAP)
    },
    settle(runId, lines) {
      const s = runs.get(runId)
      const held = s?.held ?? []
      const n = lines.length
      const tailFrom = Math.max(0, n - ECHO_TAIL)
      // With nothing held, only the tail is keyed: a big replay is not parsed twice for nothing.
      const keys = lines.map((line, i) => (i >= tailFrom || held.length ? lineKey(line) : null))
      // An id matches wherever its line is.
      const byId = new Map<string, number[]>()
      keys.forEach((k, i) => {
        if (k?.unique) byId.set(k.key, [...(byId.get(k.key) ?? []), i])
      })
      const heldKeys = held.map(liveEventKey)
      const idAt = heldKeys.map((k) => (k?.unique ? byId.get(k.key)?.shift() ?? -1 : -1))
      // The held copies follow the lines the phone already had: a logged id that no held event
      // matched, before the first one that did, is one of those. The log's last line may be
      // logged but not published yet, so it does not count.
      let lastLine = n - 1
      while (lastLine >= 0 && (!keys[lastLine] || keys[lastLine]?.host)) lastLine--
      let pos = tailFrom
      for (let i = Math.min(n, ...idAt.filter((at) => at >= 0)) - 1; i >= tailFrom; i--) {
        if (keys[i]?.unique && !idAt.includes(i) && i !== lastLine) {
          pos = i + 1
          break
        }
      }
      const fresh: unknown[] = []
      let lastMatch = -1
      held.forEach((event, h) => {
        const k = heldKeys[h]
        // Without an id, only in order after the copies matched so far.
        const at = k && !k.unique ? keys.findIndex((line, i) => i >= pos && line?.key === k.key) : idAt[h]
        if (at < 0) {
          fresh.push(event)
          return
        }
        pos = Math.max(pos, at + 1)
        lastMatch = Math.max(lastMatch, at)
      })
      // Lines up to the last held copy were received live: no copy of them comes after `done`.
      const echo = keys.slice(Math.max(tailFrom, lastMatch + 1)).filter((k): k is LineKey => !!k)
      runs.set(runId, { held: null, reset: false, echo: echo.length ? echo : null, echoAt: 0, echoLeft: ECHO_FRAMES })
      return { fresh, reset: s?.reset ?? false }
    },
    clear() {
      runs.clear()
    },
  }
}

/** The session replays came under is gone: the rest of a replay cut there never arrives, and the next
 * request replays from the log's first line, so the batches kept would show twice. Drops them, and the
 * holds and echo windows of that session's requests: each new request opens its own. */
export function dropCutReplays(runs: Record<string, { historyBuffer: string[] }>, holds: LiveHolds): void {
  for (const run of Object.values(runs)) if (run.historyBuffer.length) run.historyBuffer = []
  holds.clear()
}
