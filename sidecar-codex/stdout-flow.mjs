// How the sidecar writes its lines to Puppeteer and how it exits.
//
// A write to a pipe is asynchronous on macOS and Linux: what Node still queues
// when process.exit() runs is dropped, so a slow reader lost the last lines
// (the turn result, `_puppeteer_closed`). On Windows the pipe is synchronous,
// nothing stays queued, and every path below falls back to today's behaviour.
// The sidecars ship as separate packages, so this does not import
// sidecar-proxy/exit-after-drain.mjs; it also must not add an 'error' listener
// (main.mjs decides what an EPIPE means) and needs a hard limit.

export const TOOL_OUTPUT_MAX_CHARS = 30_000
export const EXIT_HARD_TIMEOUT_MS = 5_000
export const SOURCE_END_WAIT_MS = 1_000

/** `s` cut to `max` chars plus a `…truncated N chars` line; never splits a surrogate pair. */
export function capText(s, max = TOOL_OUTPUT_MAX_CHARS) {
  if (typeof s !== 'string' || s.length <= max) return s
  let cut = max
  const c = s.charCodeAt(cut - 1)
  if (c >= 0xd800 && c <= 0xdbff) cut--
  return `${s.slice(0, cut)}\n…truncated ${s.length - cut} chars`
}

const capBlock = (b, max) => (b?.type === 'text' && typeof b.text === 'string' && b.text.length > max ? { ...b, text: capText(b.text, max) } : b)

/**
 * An `mcpToolCall` result's content (a string, or MCP content blocks as
 * Claude's tool_result carries them) with each over-long text block capped.
 * Returns `content` itself when nothing is too long; never mutates it.
 */
export function capBlocks(content, max = TOOL_OUTPUT_MAX_CHARS) {
  if (!Array.isArray(content)) return capText(content, max)
  return content.some((b) => capBlock(b, max) !== b) ? content.map((b) => capBlock(b, max)) : content
}

/** A `dynamicToolCall`'s `contentItems` as one capped text (`[image]` for anything but text). */
export function dynamicToolText(items, max = TOOL_OUTPUT_MAX_CHARS) {
  return capText((items ?? []).map((c) => (c?.type === 'inputText' ? c.text : '[image]')).join('\n'), max)
}

const capChange = (c, max) => (typeof c?.diff === 'string' && c.diff.length > max ? { ...c, diff: capText(c.diff, max) } : c)

/**
 * A codex `fileChange` item whose over-long `changes[].diff` are capped (array,
 * or object keyed by path). Returns `item` itself when nothing is too long; never
 * mutates it (other consumers read the original).
 */
export function capFileChange(item, max = TOOL_OUTPUT_MAX_CHARS) {
  const changes = item?.changes
  if (!changes || typeof changes !== 'object') return item
  const entries = Array.isArray(changes) ? changes.map((c, i) => [i, c]) : Object.entries(changes)
  if (!entries.some(([, c]) => capChange(c, max) !== c)) return item
  const capped = Array.isArray(changes) ? changes.map((c) => capChange(c, max)) : Object.fromEntries(entries.map(([k, c]) => [k, capChange(c, max)]))
  return { ...item, changes: capped }
}

/**
 * `out` / `ctrl` write one line; `exit(code)` exits once stdout and stderr
 * wrote what they hold (a hard limit ends a wait that never ends).
 * `paused()` / `pausedMs()` / `whenFlowing(cb)` tell a request timer how long
 * codex's stdout was held back, so a reply waiting behind it is not timed out.
 * @returns {{ out: (obj: unknown) => void, ctrl: (type: string, extra?: object) => void,
 *   setSource: <S extends import('node:stream').Readable>(s: S) => S,
 *   afterSource: (cb: () => void) => void, exit: (code: number, final?: unknown) => void,
 *   paused: () => boolean, pausedMs: () => number, whenFlowing: (cb: () => void) => void }}
 */
export function createStdoutFlow({
  stdout = process.stdout,
  streams = [stdout, process.stderr],
  exit = (c) => process.exit(c),
  hardTimeoutMs = EXIT_HARD_TIMEOUT_MS,
  sourceWaitMs = SOURCE_END_WAIT_MS,
  setTimer = setTimeout,
  clearTimer = clearTimeout,
  now = Date.now,
} = {}) {
  let source = null
  let draining = false
  let hardTimer = null
  let seq = 0
  let latest = 0
  let finalCode = null
  let pausedAt = 0
  let pausedTotal = 0
  const flowing = []

  // Backpressure: while our stdout holds more than its buffer, stop reading
  // codex. One flag and one listener, however many writes return false.
  function out(obj) {
    const ok = stdout.write(JSON.stringify(obj) + '\n')
    if (ok || draining || !source) return
    draining = true
    pausedAt = now()
    source.pause()
    stdout.once('drain', () => {
      draining = false
      pausedTotal += now() - pausedAt
      source?.resume()
      for (const cb of flowing.splice(0)) cb()
    })
  }

  // Run `cb` once codex's stdout was read to its end: lines still waiting in a
  // paused stream must go out before `_puppeteer_closed`. Not paused, or already
  // read to its end → as before.
  function afterSource(cb) {
    const s = source
    if (!draining || !s || s.readableEnded) { setImmediate(cb); return }
    source = null
    let done = false
    const once = () => { if (done) return; done = true; clearTimer(timer); cb() }
    // A grandchild may hold the pipe open: do not wait for 'end' forever.
    const timer = setTimer(once, sourceWaitMs)
    s.once('end', once)
    s.resume()
  }

  // Exit with `code` once every stream wrote what it holds, or after the hard
  // limit. The latest call wins: shutdown() calls first, then codex's 'exit'
  // queues `_puppeteer_closed` and calls again; exiting on the first callback
  // would drop that line. The code is the one of the call marked `final` (made
  // after `_puppeteer_closed`), whichever order the calls come in. A write
  // error does not exit: the EPIPE handler in main.mjs or the hard limit decides.
  function exitAfterDrain(code, final) {
    const my = ++seq
    if (final) finalCode = code
    code = finalCode ?? code
    latest = code
    const finish = (c) => { clearTimer(hardTimer); exit(c) }
    hardTimer ??= setTimer(() => finish(latest), hardTimeoutMs)
    const busy = streams.filter((s) => s.writableLength > 0)
    if (!busy.length) { finish(code); return }
    let left = busy.length
    // An empty write calls back once every earlier write completed; 'drain'
    // would miss a small pending write (it fires only after write() returned false).
    for (const s of busy) {
      s.write('', (err) => {
        if (err) return
        if (--left === 0 && my === seq) finish(code)
      })
    }
  }

  // setSource returns the stream, so the line that sets it up can name it.
  return {
    out,
    ctrl: (type, extra = {}) => out({ type, ...extra }),
    setSource: (s) => (source = s),
    afterSource,
    exit: exitAfterDrain,
    paused: () => draining,
    pausedMs: () => pausedTotal + (draining ? now() - pausedAt : 0),
    whenFlowing: (cb) => { if (draining) flowing.push(cb); else cb() },
  }
}
