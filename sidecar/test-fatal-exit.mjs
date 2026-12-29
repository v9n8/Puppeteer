#!/usr/bin/env node
// fatal-exit.mjs: the sidecar exits only once stdout / stderr wrote what they
// hold. A pipe write is asynchronous on macOS and Linux, so the old exit 50 ms
// after a fatal error dropped the `_puppeteer_error` line that says why the run
// died whenever Puppeteer read slower than that.
// Part A runs the module with fake streams and timers (every OS); part B runs
// the real sidecar under the mock SDK (test-fixtures/fatal-preload.mjs makes it
// fail) with a slow reader. The reader resumes on a timer, never on more
// output, so a synchronous writer (Windows) cannot deadlock the test.
//
// Run: node test-fatal-exit.mjs   (from the sidecar/ dir)
import './test-env.mjs'
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { EXIT_HARD_TIMEOUT_MS, createExitAfterDrain } from './fatal-exit.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

// ── Part A: the module alone ───────────────────────────────────────────────

// A writable whose writes stay queued until flush() calls them back.
function fakeStream() {
  const s = new EventEmitter()
  s.writes = []
  s.callbacks = []
  s.writableLength = 0
  s.write = (chunk, cb) => { s.writes.push(chunk); if (cb) s.callbacks.push(cb); return true }
  s.flush = (err) => { s.writableLength = 0; for (const cb of s.callbacks.splice(0)) cb(err) }
  return s
}
function harness(streams) {
  const exits = []
  const timers = []
  const exit = createExitAfterDrain({
    streams,
    exit: (c) => exits.push(c),
    setTimer: (fn, ms) => { const t = { fn, ms, cleared: false }; timers.push(t); return t },
    clearTimer: (t) => { if (t) t.cleared = true },
  })
  const fire = () => { for (const t of timers.filter((x) => !x.cleared)) { t.cleared = true; t.fn() } }
  return { exit, exits, timers, fire }
}

await check('idle streams: exits at once (synchronous pipe)', () => {
  const { exit, exits } = harness([fakeStream(), fakeStream()])
  exit(1)
  assert.deepEqual(exits, [1])
})
await check('pending stream: exits once its write called back', () => {
  const out = fakeStream()
  const err = fakeStream()
  const { exit, exits } = harness([out, err])
  out.writableLength = 10
  exit(1)
  assert.deepEqual(exits, [])
  assert.deepEqual(out.writes, [''])
  assert.deepEqual(err.writes, [], 'an idle stream is not waited for')
  out.flush()
  assert.deepEqual(exits, [1])
})
await check('never drains: exits after the hard limit', () => {
  const out = fakeStream()
  const { exit, exits, timers, fire } = harness([out])
  out.writableLength = 10
  exit(1)
  assert.deepEqual(timers.map((t) => t.ms), [EXIT_HARD_TIMEOUT_MS])
  assert.equal(EXIT_HARD_TIMEOUT_MS, 5_000)
  assert.deepEqual(exits, [])
  fire()
  assert.deepEqual(exits, [1])
  out.flush()
  assert.deepEqual(exits, [1], 'a late callback does not exit again')
})
await check('second fatal while draining: one exit, after its own line, one timer', () => {
  const out = fakeStream()
  const { exit, exits, timers, fire } = harness([out])
  out.writableLength = 10
  exit(1)
  out.writableLength = 20 // the second `_puppeteer_error` line
  exit(1)
  assert.equal(timers.length, 1, 'one hard timer')
  assert.equal(out.listenerCount('drain') + out.listenerCount('error'), 0, 'no listener added')
  const [first, second] = out.callbacks.splice(0)
  first()
  assert.deepEqual(exits, [], 'the first line alone must not exit')
  second()
  assert.deepEqual(exits, [1])
  assert.ok(timers[0].cleared, 'the hard timer is cleared on exit')
  fire()
  exit(1)
  assert.deepEqual(exits, [1])
})
await check('the first code stays: abort or session end during a fatal drain', () => {
  const out = fakeStream()
  const { exit, exits } = harness([out])
  out.writableLength = 10
  exit(1)
  exit(0)
  out.flush()
  assert.deepEqual(exits, [1])
})
await check('write error: no exit, the hard limit still ends it', () => {
  const out = fakeStream()
  const { exit, exits, fire } = harness([out])
  out.writableLength = 10
  exit(1)
  out.flush(Object.assign(new Error('write EPIPE'), { code: 'EPIPE' }))
  assert.deepEqual(exits, [])
  assert.equal(out.listenerCount('error'), 0, 'no error listener: main.mjs owns EPIPE')
  fire()
  assert.deepEqual(exits, [1])
})

// ── Part B: the real sidecar ───────────────────────────────────────────────

const preload = (f) => ['--import', pathToFileURL(join(here, 'test-fixtures', f)).href]
// `onStart(child)` sets up the reader and may write stdin. Resolves with the
// exit code ('timeout' after `limitMs`), the output, stderr and the time from
// spawn to exit.
function run(env, onStart, limitMs = 20_000) {
  return new Promise((resolve) => {
    const started = Date.now()
    const child = spawn(
      process.execPath,
      // URLs: `--import` reads a Windows path (C:\...) as a URL with scheme `c:`.
      [...preload('mock-sdk-register.mjs'), ...preload('fatal-preload.mjs'), join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'max-turns', ...env }, stdio: ['pipe', 'pipe', 'pipe'] },
    )
    let out = ''
    let err = ''
    let code = null
    let pending = 2
    const done = () => { if (--pending === 0) { clearTimeout(timer); resolve({ code, out, err, ms: Date.now() - started }) } }
    const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ code: 'timeout', out, err, ms: Date.now() - started }) }, limitMs)
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', (d) => { out += d })
    child.stdout.on('close', done)
    child.stderr.setEncoding('utf8')
    child.stderr.on('data', (d) => { err += d })
    child.on('exit', (c) => { code = c; done() })
    onStart(child)
  })
}
// Nothing read for `ms`, then everything.
const slowReader = (ms) => (child) => { child.stdout.pause(); setTimeout(() => child.stdout.resume(), ms) }
const parse = (buf) => buf.split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l) } catch { return { unparsed: l.length } } })
const errorsOf = (lines) => lines.filter((m) => m.type === '_puppeteer_error').map((m) => m.error)
const summary = {}

for (const [kind, context] of [['exception', 'Uncaught exception'], ['rejection', 'Unhandled rejection']]) {
  await check(`${kind}, slow reader: the whole _puppeteer_error arrives, exit 1`, async () => {
    const res = await run({ FATAL_KIND: kind }, slowReader(1000))
    const lines = parse(res.out)
    summary[kind] = { code: res.code, ms: res.ms, lines: lines.length }
    assert.notEqual(res.code, 'timeout')
    assert.ok(!lines.some((m) => m.unparsed), `torn line: ${JSON.stringify(lines.at(-1))}`)
    const [error, ...more] = errorsOf(lines)
    assert.ok(error?.startsWith(`${context}: Error: xxx`), `no ${context} line`)
    assert.ok(error.includes(`${kind}-END`), 'the message is cut')
    assert.equal(more.length, 0)
    assert.equal(res.code, 1)
  })
}

await check('two fatal errors, slow reader: both lines, exit 1, no listener warning', async () => {
  const res = await run({ FATAL_KIND: 'both' }, slowReader(1000))
  const lines = parse(res.out)
  summary.both = { code: res.code, ms: res.ms, lines: lines.length }
  assert.notEqual(res.code, 'timeout')
  assert.ok(!lines.some((m) => m.unparsed), 'torn line')
  const errors = errorsOf(lines)
  // On Windows the pipe write is synchronous: nothing drains, so the exception
  // (thrown first) exits before the rejection is reported.
  const kinds = process.platform === 'win32' ? ['exception'] : ['exception', 'rejection']
  assert.equal(errors.length, kinds.length)
  for (const kind of kinds) assert.ok(errors.some((e) => e.includes(`${kind}-END`)), `no ${kind} line`)
  assert.equal(res.code, 1)
  assert.doesNotMatch(res.err, /MaxListenersExceeded/)
})

await check('reader closed before the error: exits within the hard limit', async () => {
  const res = await run({ FATAL_KIND: 'exception', FATAL_PAD: '10', FATAL_DELAY_MS: '300' }, (child) => {
    child.stdout.once('data', () => child.stdout.destroy())
  })
  summary.closed = { code: res.code, ms: res.ms }
  assert.notEqual(res.code, 'timeout')
  assert.ok(res.ms < EXIT_HARD_TIMEOUT_MS + 3000, `exited after ${res.ms} ms`)
  assert.equal(res.code, 1)
})

await check('abort: exit 0 at once, no line after it', async () => {
  let sentAt = 0
  let linesAtAbort = 0
  let seen = ''
  const res = await run({}, (child) => {
    child.stdout.on('data', (d) => {
      seen += d
      if (sentAt || !seen.includes('_puppeteer_ready')) return
      linesAtAbort = parse(seen).length
      sentAt = Date.now()
      child.stdin.write(JSON.stringify({ type: 'abort' }) + '\n')
    })
  })
  const lines = parse(res.out)
  summary.abort = { code: res.code, lines: lines.length }
  assert.notEqual(res.code, 'timeout')
  assert.equal(res.code, 0)
  assert.ok(sentAt && Date.now() - sentAt < 3000, 'no quick exit after abort')
  assert.equal(lines.length, linesAtAbort, `extra lines: ${JSON.stringify(lines.slice(linesAtAbort)).slice(0, 200)}`)
})

await check('abort with 1 MB queued, slow reader: it still arrives whole, exit 0', async () => {
  const res = await run({ FATAL_PAD: String(1024 * 1024) }, (child) => {
    child.stdin.write(JSON.stringify({ type: 'abort' }) + '\n')
    slowReader(1000)(child)
  })
  const lines = parse(res.out)
  summary.abortQueued = { code: res.code, ms: res.ms, lines: lines.length }
  assert.notEqual(res.code, 'timeout')
  assert.ok(!lines.some((m) => m.unparsed), 'torn line')
  assert.equal(lines[0]?.pad?.length, 1024 * 1024)
  assert.ok(!lines.some((m) => m.type === '_puppeteer_error' || m.type === '_puppeteer_closed'))
  assert.equal(res.code, 0)
})

// The normal end with 1 MB still queued and a reader that stalls 2.5 s, longer
// than exitAfterSession's 2 s fallback timer.
await check('session end, slow reader: _puppeteer_closed is the last line, exit 0', async () => {
  const res = await run({ FATAL_PAD: String(1024 * 1024) }, (child) => {
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go', options: { permissionMode: 'default' } }) + '\n')
    child.stdin.end(JSON.stringify({ type: 'end_input' }) + '\n')
    slowReader(2500)(child)
  })
  const lines = parse(res.out)
  summary.session = { code: res.code, ms: res.ms, lines: lines.length }
  assert.notEqual(res.code, 'timeout')
  assert.ok(!lines.some((m) => m.unparsed), 'torn line')
  assert.ok(lines.some((m) => m.type === 'result'), 'no result line')
  assert.deepEqual(lines.at(-1), { type: '_puppeteer_closed', code: 0 })
  assert.equal(res.code, 0)
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, summary, pass }))
process.exit(pass ? 0 : 1)
