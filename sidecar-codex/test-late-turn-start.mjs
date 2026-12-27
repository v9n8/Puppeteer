// Late turn/start and review/start replies and RPC timeouts under backpressure (late-turns.mjs).
//   - A turn/start that timed out is abandoned when codex still starts it: its
//     late reply (or, with no turn active, its turn/started) gets a
//     turn/interrupt, and its notifications never reach the run nor end the
//     next turn.
//   - A request's timeout does not count the time the sidecar paused codex's
//     stdout because Puppeteer reads slowly: the reply may wait behind it.
// Part A runs the module with the real stdout flow on a fake stdout (every
// OS); part B runs the sidecar against the fixture app-server.
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { createLateTurns } from './late-turns.mjs'
import { createStdoutFlow } from './stdout-flow.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// ── Part A: the module alone ───────────────────────────────────────────────
// Scale 0.005: turn/start and turn/steer time out after 150 ms.
const MS = 150
const TIMEOUTS = { 'thread/start': 120_000, 'turn/start': 30_000, 'turn/steer': 30_000 }
function harness({ answer = () => Promise.resolve({ result: {} }) } = {}) {
  const stdout = new EventEmitter()
  stdout.write = () => false
  stdout.writableLength = 0
  const flow = createStdoutFlow({ stdout, streams: [stdout], exit: () => {} })
  flow.setSource({ pause() {}, resume() {} })
  const interrupts = []
  const notes = []
  const request = (method, params) => { interrupts.push({ method, params }); return answer() }
  const late = createLateTurns(flow, request, (text, level) => notes.push({ text, level }), () => 'thr', TIMEOUTS, { PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.005' })
  return { late, flow, interrupts, notes, pause: () => flow.out({}), drain: () => stdout.emit('drain') }
}
// One request as main.mjs makes it: the timeout rejects; a reply clears the
// timer and resolves.
function rpc(late, id, method) {
  const r = { fails: 0, state: 'pending', seconds: null }
  new Promise((resolve, reject) => {
    r.w = late.arm({ resolve, reject }, id, method, (s) => { r.fails++; r.seconds = s; reject(new Error('timed out')) })
  }).then(() => { r.state = 'resolved' }, () => { r.state = 'rejected' })
  r.answer = (msg = { id, result: {} }) => { clearTimeout(r.w.timer); r.w.resolve(msg) }
  return r
}
const own = (method, params) => ({ method, params: { threadId: 'thr', ...params } })

await check('timeouts: the given table scaled by the env, 60 s for any other method', () => {
  const { late } = harness()
  assert.equal(late.timeoutMs('turn/start'), 150)
  assert.equal(late.timeoutMs('thread/start'), 600)
  assert.equal(late.timeoutMs('unknown/method'), 300)
  const plain = createLateTurns(harness().flow, () => {}, () => {}, () => null, TIMEOUTS, {})
  assert.equal(plain.timeoutMs('turn/start'), 30_000)
})
await check('a: late turn/start reply → one interrupt, its notifications dropped', async () => {
  const { late, interrupts } = harness()
  const r = rpc(late, 1, 'turn/start')
  await sleep(MS + 60)
  assert.equal(r.fails, 1)
  assert.equal(r.seconds, 0.15)
  assert.equal(r.state, 'rejected')
  late.reply({ id: 1, result: { turn: { id: 'g' } } })
  assert.deepEqual(interrupts, [{ method: 'turn/interrupt', params: { threadId: 'thr', turnId: 'g' } }])
  assert.equal(late.drop(own('item/started', { turnId: 'g', item: { id: 'i' } }), true), true)
  assert.equal(late.drop(own('item/agentMessage/delta', { turnId: 'g', itemId: 'i', delta: 'x' }), true), true)
  assert.equal(late.drop(own('thread/tokenUsage/updated', { turnId: 'g' }), true), true)
  // Twice: on its own, then again after the interrupt.
  assert.equal(late.drop(own('turn/completed', { turn: { id: 'g', status: 'completed' } }), true), true)
  assert.equal(late.drop(own('turn/completed', { turn: { id: 'g', status: 'interrupted' } }), false), true)
  assert.equal(late.drop(own('turn/completed', { turn: { id: 'other' } }), true), false)
  assert.equal(late.drop(own('item/started', { item: { id: 'i' } }), true), false)
  late.reply({ id: 1, result: { turn: { id: 'g' } } })
  assert.equal(interrupts.length, 1, 'a reply is handled once')
})
await check('b: paused longer than the timeout → the reply after drain resolves', async () => {
  const { late, pause, drain } = harness()
  const r = rpc(late, 2, 'turn/steer')
  pause()
  await sleep(MS * 3)
  assert.equal(r.fails, 0)
  assert.equal(r.state, 'pending')
  drain()
  r.answer()
  await sleep(MS + 60)
  assert.equal(r.fails, 0)
  assert.equal(r.state, 'resolved')
})
await check('c: paused time before the timer fires does not count either', async () => {
  const { late, pause, drain } = harness()
  const r = rpc(late, 3, 'turn/steer')
  pause()
  await sleep(MS - 30)
  drain()
  // Past the plain deadline, but only ~60 ms of it unpaused.
  await sleep(90)
  assert.equal(r.fails, 0)
  await sleep(MS + 60)
  assert.equal(r.fails, 1, 'times out once the unpaused time is used up')
  assert.equal(r.state, 'rejected')
})
await check('d: answered while paused → nothing fails at drain', async () => {
  const { late, pause, drain } = harness()
  const r = rpc(late, 4, 'turn/steer')
  pause()
  await sleep(MS + 50)
  r.answer()
  drain()
  await sleep(MS + 50)
  assert.equal(r.fails, 0)
  assert.equal(r.state, 'resolved')
})
await check('e: error reply, unknown id or a timed-out steer → no interrupt', async () => {
  const { late, interrupts } = harness()
  rpc(late, 5, 'turn/start')
  rpc(late, 6, 'turn/steer')
  await sleep(MS + 60)
  late.reply({ id: 5, error: { message: 'refused' } })
  late.reply({ id: 99, result: { turn: { id: 'h' } } })
  late.reply({ id: 6, result: { turn: { id: 'k' } } })
  assert.deepEqual(interrupts, [])
})
// review/start starts a turn too, and its reply names it; 0.154's
// thread/compact/start replies {} (no turn to interrupt).
await check('e2: late review/start reply → one interrupt; late compact reply → none', async () => {
  const { late, interrupts } = harness()
  rpc(late, 10, 'review/start')
  rpc(late, 11, 'thread/compact/start')
  await sleep(late.timeoutMs('review/start') + 60)
  late.reply({ id: 11, result: {} })
  assert.deepEqual(interrupts, [])
  late.reply({ id: 10, result: { reviewThreadId: 'thr', turn: { id: 'rv' } } })
  assert.deepEqual(interrupts, [{ method: 'turn/interrupt', params: { threadId: 'thr', turnId: 'rv' } }])
  assert.equal(late.drop(own('item/agentMessage/delta', { turnId: 'rv', itemId: 'i', delta: 'x' }), true), true)
  assert.equal(late.drop(own('turn/completed', { turn: { id: 'rv', status: 'completed' } }), true), true)
})
await check('f: turn/started with no turn active and a late start pending → abandoned once', async () => {
  const { late, interrupts } = harness()
  const fresh = harness()
  assert.equal(fresh.late.drop(own('turn/started', { turn: { id: 'g3' } }), false), false, 'no late start: a normal turn')
  rpc(late, 7, 'turn/start')
  await sleep(MS + 60)
  assert.equal(late.drop(own('turn/started', { turn: { id: 'g2' } }), true), false, 'a turn is active: not guessed')
  assert.equal(late.drop({ method: 'turn/started', params: { threadId: 'sub', turn: { id: 'g4' } } }, false), false, 'another thread')
  assert.deepEqual(interrupts, [])
  assert.equal(late.drop(own('turn/started', { turn: { id: 'g2' } }), false), true)
  assert.equal(late.drop(own('item/agentMessage/delta', { turnId: 'g2', itemId: 'i', delta: 'x' }), false), true)
  late.reply({ id: 7, result: { turn: { id: 'g2' } } })
  assert.deepEqual(interrupts, [{ method: 'turn/interrupt', params: { threadId: 'thr', turnId: 'g2' } }])
  assert.deepEqual(fresh.interrupts, [])
})
await check('g: a failed ghost interrupt is only a warning', async () => {
  for (const answer of [() => Promise.reject(new Error('turn/interrupt timed out after 0.15s')), () => Promise.resolve({ error: { message: 'no such turn' } })]) {
    const { late, notes } = harness({ answer })
    rpc(late, 8, 'turn/start')
    await sleep(MS + 60)
    late.reply({ id: 8, result: { turn: { id: 'g' } } })
    await sleep(10)
    assert.equal(notes.length, 1)
    assert.equal(notes[0].level, 'warn')
    assert.match(notes[0].text, /Abandoned turn not interrupted: (turn\/interrupt timed out|no such turn)/)
  }
})

// ── Part B: the sidecar against the fixture app-server ─────────────────────
const fixture = join(here, 'test-fixture-app-server.mjs')
function runSidecar(mode, onMessage) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-late-${mode}-`))
  const log = join(work, 'fixture.jsonl')
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        PUPPETEER_CODEX_KEEP_OPEN: '1',
        PUPPETEER_FIXTURE_RPC: mode,
        PUPPETEER_FIXTURE_LOG: log,
        // turn/start and turn/interrupt: 30s → 0.3s
        PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.01',
      },
    })
    const out = []
    let buf = ''
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        out.push({ msg, line })
        onMessage(msg, child)
      }
    })
    // A hang fails the test instead of blocking CI.
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 10_000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      const rpcLog = existsSync(log)
        ? readFileSync(log, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((e) => e.method)
        : []
      const msgs = out.map((o) => o.msg)
      resolve({
        code,
        out,
        interrupts: rpcLog.filter((e) => e.method === 'turn/interrupt').map((e) => e.params),
        errors: msgs.filter((m) => m.type === '_puppeteer_error').map((m) => m.error),
        warns: msgs.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text),
        results: msgs.filter((m) => m.type === 'result'),
        // What the run shows: anything but the sidecar's own log lines.
        shown: out.filter((o) => o.msg.type !== '_puppeteer_log').map((o) => o.line),
      })
    })
  })
}
const send = (child, cmd) => child.stdin.write(JSON.stringify(cmd) + '\n')

// AC-001 + AC-002: turn/start #1 times out; its reply and its whole turn come
// once turn/start #2 is sent, before #2's reply.
await check('B late-turn-start: ghost interrupted, never shown, never ends turn 2', async () => {
  let prompts = 0
  const r = await runSidecar('late-turn-start', (msg, child) => {
    if (msg.type === '_puppeteer_ready') { prompts++; send(child, { type: 'prompt', text: 'one' }) }
    if (msg.type === '_puppeteer_turn_failed' && prompts === 1) { prompts++; send(child, { type: 'prompt', text: 'two' }) }
    if (msg.type === 'result') setTimeout(() => child.stdin.end(), 200)
  })
  assert.equal(r.code, 0)
  assert.equal(r.errors.length, 1, JSON.stringify(r.errors))
  assert.match(r.errors[0], /^turn\/start failed: turn\/start timed out/)
  assert.deepEqual(r.interrupts, [{ threadId: 'fixture-thread', turnId: 'ghost-turn' }])
  assert.deepEqual(r.shown.filter((l) => l.includes('ghost')), [])
  assert.equal(r.results.length, 1, JSON.stringify(r.results))
  assert.equal(r.results[0].subtype, 'success')
  const second = r.shown.findIndex((l) => l.includes('second text'))
  const result = r.shown.findIndex((l) => JSON.parse(l).type === 'result')
  assert.ok(second >= 0 && second < result, 'the result comes after turn 2 text')
})
// The ghost's turn/started comes before its reply, while no turn is active.
await check('B late-turn-started: interrupted with the turn/started id, once', async () => {
  const r = await runSidecar('late-turn-started', (msg, child) => {
    if (msg.type === '_puppeteer_ready') send(child, { type: 'prompt', text: 'one' })
    if (msg.type === '_puppeteer_turn_failed') setTimeout(() => child.stdin.end(), 1800)
  })
  assert.equal(r.code, 0)
  assert.deepEqual(r.interrupts, [{ threadId: 'fixture-thread', turnId: 'ghost-turn' }])
  assert.deepEqual(r.shown.filter((l) => l.includes('ghost')), [])
  assert.equal(r.results.length, 0)
})
// AC-004 end to end: Puppeteer stops reading while codex floods the turn; the
// turn/interrupt reply waits behind the pause longer than its 0.3s timeout.
// Windows pipes are synchronous (stdout-flow.mjs): nothing pauses there.
if (process.platform !== 'win32') {
  await check('B flood-turn: an interrupt behind a paused stdout does not time out', async () => {
    let paused = false
    const r = await runSidecar('flood-turn', (msg, child) => {
      if (msg.type === '_puppeteer_ready') send(child, { type: 'prompt', text: 'go' })
      if (msg.type === 'stream_event' && !paused) {
        paused = true
        child.stdout.pause()
        setTimeout(() => send(child, { type: 'interrupt' }), 300)
        setTimeout(() => child.stdout.resume(), 1500)
      }
      if (msg.type === 'result') child.stdin.end()
    })
    assert.equal(r.code, 0)
    assert.deepEqual(r.warns.filter((w) => /timed out/.test(w)), [])
    assert.equal(r.results.length, 1)
    assert.equal(r.results[0].subtype, 'interrupted')
  })
}

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
