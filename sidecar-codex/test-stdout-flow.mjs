// stdout-flow.mjs: how the sidecar writes its lines and exits.
//   - exit() waits until stdout / stderr wrote what they hold (a pipe
//     write is asynchronous on macOS and Linux, so a bare process.exit() lost
//     the tail), with a hard limit, the latest call winning;
//   - out() pauses codex's stdout while ours needs to drain (one listener);
//   - capText / capFileChange / capBlocks / dynamicToolText shorten the copy
//     of a big tool output we emit.
// Part A runs the module with fake streams and timers (every OS); part B is a
// child process writing 4 MB to a slow reader. The reader resumes on a timer,
// never on more output, so a synchronous writer (Windows) cannot deadlock.
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { EXIT_HARD_TIMEOUT_MS, TOOL_OUTPUT_MAX_CHARS, capBlocks, capFileChange, capText, createStdoutFlow, dynamicToolText } from './stdout-flow.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

// A writable whose writes stay queued until flush() calls them back.
function fakeStream({ ok = true } = {}) {
  const s = new EventEmitter()
  s.writes = []
  s.callbacks = []
  s.writableLength = 0
  s.write = (chunk, cb) => {
    s.writes.push(chunk)
    if (cb) s.callbacks.push(cb)
    return typeof ok === 'function' ? ok() : ok
  }
  s.flush = (err) => { s.writableLength = 0; for (const cb of s.callbacks.splice(0)) cb(err) }
  return s
}
function fakeSource() {
  const s = new EventEmitter()
  s.paused = 0
  s.resumed = 0
  s.pause = () => { s.paused++ }
  s.resume = () => { s.resumed++ }
  return s
}
function harness(streams, opts = {}) {
  const exits = []
  const timers = []
  const flow = createStdoutFlow({
    stdout: streams[0],
    streams,
    exit: (c) => exits.push(c),
    setTimer: (fn, ms) => { const t = { fn, ms, cleared: false }; timers.push(t); return t },
    clearTimer: (t) => { if (t) t.cleared = true },
    ...opts,
  })
  const fire = (ms) => { for (const t of timers.filter((x) => x.ms === ms && !x.cleared)) { t.cleared = true; t.fn() } }
  return { flow, exits, timers, fire }
}

// ── Part A: the module alone ───────────────────────────────────────────────
await check('cap: 30000 unchanged', () => {
  const s = 'x'.repeat(TOOL_OUTPUT_MAX_CHARS)
  assert.equal(capText(s), s)
  assert.equal(capText(''), '')
  assert.equal(capText(null), null)
})
await check('cap: 30001 → truncated 1 chars', () => {
  assert.equal(capText('x'.repeat(30_001)), `${'x'.repeat(30_000)}\n…truncated 1 chars`)
})
await check('cap: 100000 → 30000 + truncated 70000 chars', () => {
  const got = capText('y'.repeat(100_000))
  assert.equal(got, `${'y'.repeat(30_000)}\n…truncated 70000 chars`)
})
await check('cap: emoji at the boundary keeps no lone surrogate', () => {
  const s = 'a'.repeat(9) + '😀' + 'b'.repeat(20)
  const got = capText(s, 10)
  assert.equal(got, `${'a'.repeat(9)}\n…truncated 22 chars`)
  assert.ok(!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(got))
})

const bigDiff = 'd'.repeat(100_000)
await check('fileChange: original item untouched', () => {
  const item = { id: 'f1', type: 'fileChange', status: 'completed', changes: [{ path: 'a.txt', kind: 'update', diff: bigDiff }] }
  const snapshot = structuredClone(item)
  const capped = capFileChange(item)
  assert.deepEqual(item, snapshot)
  assert.notEqual(capped, item)
  const small = { id: 'f2', type: 'fileChange', changes: [{ path: 'b.txt', kind: 'add', diff: 'x' }] }
  assert.equal(capFileChange(small), small)
  assert.equal(capFileChange({ id: 'f3', type: 'fileChange' }).id, 'f3')
})
await check('fileChange: path/kind/status kept', () => {
  const item = { id: 'f1', type: 'fileChange', status: 'completed', changes: [{ path: 'a.txt', kind: { type: 'update' }, diff: bigDiff }, { path: 'b.txt', kind: 'add', diff: 'ok' }] }
  const capped = capFileChange(item)
  assert.equal(capped.id, 'f1')
  assert.equal(capped.type, 'fileChange')
  assert.equal(capped.status, 'completed')
  assert.deepEqual(capped.changes[0].kind, { type: 'update' })
  assert.equal(capped.changes[0].path, 'a.txt')
  assert.equal(capped.changes[0].diff, capText(bigDiff))
  assert.deepEqual(capped.changes[1], item.changes[1])
})
await check('fileChange: object-shaped changes capped', () => {
  const item = { id: 'f1', type: 'fileChange', changes: { 'a.txt': { kind: 'update', diff: bigDiff }, 'b.txt': { kind: 'add', diff: 'ok' } } }
  const capped = capFileChange(item)
  assert.equal(capped.changes['a.txt'].diff, capText(bigDiff))
  assert.equal(capped.changes['a.txt'].kind, 'update')
  assert.deepEqual(capped.changes['b.txt'], { kind: 'add', diff: 'ok' })
  assert.equal(item.changes['a.txt'].diff, bigDiff)
})

await check('mcp blocks: a long text block is cut, the rest kept as is', () => {
  const blocks = [{ type: 'text', text: 'y'.repeat(40_000) }, { type: 'image', data: 'AAAA', mimeType: 'image/png' }, { type: 'text', text: 'short' }]
  const snapshot = structuredClone(blocks)
  const capped = capBlocks(blocks)
  assert.deepEqual(blocks, snapshot)
  assert.notEqual(capped, blocks)
  assert.equal(capped[0].text, `${'y'.repeat(30_000)}\n…truncated 10000 chars`)
  assert.equal(capped[0].type, 'text')
  assert.equal(capped[1], blocks[1])
  assert.equal(capped[2], blocks[2])
})
await check('mcp blocks: nothing long, a string or no blocks', () => {
  const small = [{ type: 'text', text: 'ok' }, { type: 'image', data: 'x'.repeat(40_000) }]
  assert.equal(capBlocks(small), small)
  assert.equal(capBlocks('x'.repeat(30_001)), capText('x'.repeat(30_001)))
  assert.equal(capBlocks(''), '')
  assert.equal(capBlocks(null), null)
  const obj = { text: 'x'.repeat(40_000) }
  assert.equal(capBlocks(obj), obj)
})
await check('dynamic tool: text items joined and cut, an image named', () => {
  assert.equal(dynamicToolText([{ type: 'inputText', text: 'a' }, { type: 'inputImage', imageUrl: 'u' }, null]), 'a\n[image]\n[image]')
  assert.equal(dynamicToolText(undefined), '')
  assert.equal(dynamicToolText([{ type: 'inputText', text: 'z'.repeat(30_001) }]), capText('z'.repeat(30_001)))
})

await check('idle streams: exit is synchronous', () => {
  const { flow, exits } = harness([fakeStream(), fakeStream()])
  flow.exit(4)
  assert.deepEqual(exits, [4])
})
await check('pending stream: exit waits for the write callback', () => {
  const out = fakeStream()
  const err = fakeStream()
  const { flow, exits } = harness([out, err])
  out.writableLength = 10
  flow.exit(2)
  assert.deepEqual(exits, [])
  assert.deepEqual(out.writes, [''])
  assert.deepEqual(err.writes, [])
  out.flush()
  assert.deepEqual(exits, [2])
})
await check('never drains: exits after hardTimeoutMs', () => {
  const out = fakeStream()
  const { flow, exits, timers, fire } = harness([out])
  out.writableLength = 10
  flow.exit(1)
  assert.equal(timers.filter((t) => t.ms === EXIT_HARD_TIMEOUT_MS).length, 1)
  assert.deepEqual(exits, [])
  fire(EXIT_HARD_TIMEOUT_MS)
  assert.deepEqual(exits, [1])
})
await check('two exit calls: only the latest callback exits', () => {
  const out = fakeStream()
  const { flow, exits, timers, fire } = harness([out])
  out.writableLength = 10
  flow.exit(0)
  // A line queued between the calls (`_puppeteer_closed`).
  flow.out({ type: 'late' })
  out.writableLength = 20
  flow.exit(5, true)
  assert.equal(timers.filter((t) => t.ms === EXIT_HARD_TIMEOUT_MS).length, 1, 'one hard timer')
  const [first, second] = out.callbacks
  out.callbacks = []
  first()
  assert.deepEqual(exits, [], 'the first callback must not exit')
  second()
  assert.deepEqual(exits, [5])
  fire(EXIT_HARD_TIMEOUT_MS)
  assert.deepEqual(exits, [5], 'the hard timer is cleared on exit')
})
// Stop mid-turn: codex dies (closed → 1) and shutdown's timer asks for 0, in
// either order. The code of the call made after `_puppeteer_closed` stays.
for (const order of ['final first', 'final last']) {
  await check(`exit code: the final call's code wins (${order})`, () => {
    const calls = (flow) => (order === 'final first' ? [flow.exit(1, true), flow.exit(0)] : [flow.exit(0), flow.exit(1, true)])
    const drained = fakeStream()
    const a = harness([drained])
    drained.writableLength = 10
    calls(a.flow)
    drained.flush()
    assert.deepEqual(a.exits, [1])
    const stuck = fakeStream()
    const b = harness([stuck])
    stuck.writableLength = 10
    calls(b.flow)
    b.fire(EXIT_HARD_TIMEOUT_MS)
    assert.deepEqual(b.exits, [1], 'the hard limit uses the final code too')
  })
}
await check('write error: no exit, hard timer still armed', () => {
  const out = fakeStream()
  const { flow, exits, fire } = harness([out])
  out.writableLength = 10
  flow.exit(0)
  out.flush(Object.assign(new Error('write EPIPE'), { code: 'EPIPE' }))
  assert.deepEqual(exits, [])
  assert.equal(out.listenerCount('error'), 0, 'no new error listener')
  fire(EXIT_HARD_TIMEOUT_MS)
  assert.deepEqual(exits, [0])
})

await check('write false: source paused once', () => {
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow } = harness([out])
  flow.out({ a: 1 })
  assert.equal(source.paused, 0, 'no source yet: nothing to pause')
  assert.equal(flow.setSource(source), source)
  flow.ctrl('_x', { a: 2 })
  assert.equal(source.paused, 1)
  assert.deepEqual(out.writes, ['{"a":1}\n', '{"type":"_x","a":2}\n'])
  const ok = fakeStream()
  const src2 = fakeSource()
  const h2 = harness([ok])
  h2.flow.setSource(src2)
  h2.flow.out({ b: 1 })
  assert.equal(src2.paused, 0)
  assert.equal(ok.listenerCount('drain'), 0)
})
await check('three false writes: one drain listener, one pause; drain → one resume, zero listeners', () => {
  const warnings = []
  const onWarning = (w) => warnings.push(w)
  process.on('warning', onWarning)
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow } = harness([out])
  flow.setSource(source)
  for (let i = 0; i < 3; i++) flow.out({ i })
  assert.equal(out.listenerCount('drain'), 1)
  assert.equal(source.paused, 1)
  out.emit('drain')
  assert.equal(source.resumed, 1)
  assert.equal(out.listenerCount('drain'), 0)
  for (let i = 0; i < 20; i++) flow.out({ i })
  assert.equal(out.listenerCount('drain'), 1)
  assert.equal(source.paused, 2)
  process.off('warning', onWarning)
  assert.ok(!warnings.some((w) => w.name === 'MaxListenersExceededWarning'))
})
// A request timer (late-turns.mjs) must not count the time codex's stdout was
// paused: its reply may be waiting behind that pause.
await check('paused / pausedMs / whenFlowing follow the pause', () => {
  let clock = 1000
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow } = harness([out], { now: () => clock })
  flow.setSource(source)
  assert.equal(flow.paused(), false)
  assert.equal(flow.pausedMs(), 0)
  let ran = 0
  flow.whenFlowing(() => { ran++ })
  assert.equal(ran, 1, 'not paused: runs at once')
  flow.out({ a: 1 })
  assert.equal(flow.paused(), true)
  clock += 40
  assert.equal(flow.pausedMs(), 40, 'grows while paused')
  flow.whenFlowing(() => { ran++ })
  flow.whenFlowing(() => { ran++ })
  assert.equal(ran, 1, 'paused: waits for drain')
  clock += 10
  out.emit('drain')
  assert.equal(flow.paused(), false)
  assert.equal(ran, 3, 'drain runs each waiting callback once')
  assert.equal(source.resumed, 1)
  clock += 500
  assert.equal(flow.pausedMs(), 50, 'stops growing after drain')
  flow.out({ a: 2 })
  clock += 5
  assert.equal(flow.pausedMs(), 55, 'a second pause adds up')
  out.emit('drain')
  assert.equal(ran, 3, 'callbacks already run stay run')
})

await check('idle source: afterSource is setImmediate', async () => {
  const { flow, timers } = harness([fakeStream()])
  flow.setSource(fakeSource())
  let called = 0
  flow.afterSource(() => { called++ })
  assert.equal(called, 0)
  await new Promise((r) => setImmediate(r))
  assert.equal(called, 1)
  assert.equal(timers.length, 0)
})
await check('paused source: cb only after source end', async () => {
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow, timers } = harness([out])
  flow.setSource(source)
  flow.out({ a: 1 })
  let called = 0
  flow.afterSource(() => { called++ })
  assert.equal(source.resumed, 1, 'resumed to read the rest')
  await new Promise((r) => setImmediate(r))
  assert.equal(called, 0)
  // Lines read meanwhile do not pause it again.
  flow.out({ a: 2 })
  assert.equal(source.paused, 1)
  source.emit('end')
  assert.equal(called, 1)
  for (const t of timers) if (!t.cleared) t.fn()
  out.emit('drain')
  assert.equal(called, 1, 'once')
})
await check('paused source already ended: afterSource is setImmediate', async () => {
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow, timers } = harness([out])
  flow.setSource(source)
  flow.out({ a: 1 })
  source.readableEnded = true
  let called = 0
  flow.afterSource(() => { called++ })
  await new Promise((r) => setImmediate(r))
  assert.equal(called, 1)
  assert.equal(timers.length, 0)
})
await check('paused source: cb after sourceWaitMs when end never comes', () => {
  const out = fakeStream({ ok: false })
  const source = fakeSource()
  const { flow, fire } = harness([out], { sourceWaitMs: 77 })
  flow.setSource(source)
  flow.out({ a: 1 })
  let called = 0
  flow.afterSource(() => { called++ })
  assert.equal(called, 0)
  fire(77)
  assert.equal(called, 1)
  source.emit('end')
  assert.equal(called, 1, 'once')
})

// ── Part B: a child writing 4 MB to a slow reader, then exiting ────────────
const childCode = `
import { createStdoutFlow } from ${JSON.stringify(pathToFileURL(join(here, 'stdout-flow.mjs')).href)}
const flow = createStdoutFlow()
const pad = 'z'.repeat(1000)
for (let i = 0; i < 4096; i++) flow.out({ i, pad })
flow.out({ type: 'LAST' })
flow.exit(3)
`
await check('child: slow reader gets the last line', async () => {
  const res = await new Promise((resolve) => {
    const child = spawn(process.execPath, ['--input-type=module', '-e', childCode], { stdio: ['ignore', 'pipe', 'inherit'] })
    const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ code: 'timeout' }) }, 20_000)
    let buf = ''
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', (d) => { buf += d })
    child.stdout.pause()
    setTimeout(() => child.stdout.resume(), 1500)
    let code = null
    let pending = 2
    const done = () => { if (--pending === 0) { clearTimeout(timer); resolve({ code, buf }) } }
    child.on('exit', (c) => { code = c; done() })
    child.stdout.on('end', done)
  })
  assert.notEqual(res.code, 'timeout')
  assert.equal(res.code, 3)
  const lines = res.buf.trim().split('\n')
  assert.equal(lines.length, 4097)
  assert.deepEqual(JSON.parse(lines.at(-1)), { type: 'LAST' })
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
