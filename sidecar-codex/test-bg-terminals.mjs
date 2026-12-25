// Codex background terminals (codex >= 0.154): listed as Claude-shaped
// `background_tasks_changed` lines, stopped on `stop_task`.
//   Part A (pure, mock clock): the item mapping, the version gate, polling only
//   while terminals live, errors kept to stderr, an unknown method turning it off,
//   a throwing turn end reported instead of escaping.
//   Part B (the sidecar on the framing fixture): the list goes out before the
//   turn's `result`, Stop terminates the listed terminal only, nothing is called
//   on a codex without the methods, and the session ends once the list empties.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { codexCaps } from './codex-caps.mjs'
import { LIST, TERMINATE, createBgTerminals, terminateParams, toTasks } from './bg-terminals.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const flush = () => new Promise((r) => setImmediate(r))

const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.stack || e.message}`) }
}

// ── Part A ───────────────────────────────────────────────────────────────────

// Timers that only fire when the test says so.
function mockClock() {
  const pending = new Map()
  let next = 1
  return {
    timers: {
      setTimeout: (fn, ms) => { const id = next++; pending.set(id, { fn, ms }); return id },
      clearTimeout: (id) => { pending.delete(id) },
    },
    armed: () => [...pending.values()].map((t) => t.ms),
    fire(ms) {
      for (const [id, t] of [...pending]) if (t.ms === ms) { pending.delete(id); t.fn() }
    },
  }
}

// A module on a fake codex: `answers` is the queue of `list` responses (the last
// one repeats); every request is recorded.
function harness(opts = {}) {
  const { answers = [{ result: { data: [] } }], terminate = { result: {} }, threadId = 't1' } = opts
  // An explicit `version: undefined` is a codex whose version is not known.
  const version = 'version' in opts ? opts.version : '0.154.0'
  const clock = mockClock()
  const calls = []
  const events = []
  const errors = []
  const queue = [...answers]
  const request = (method, params) => {
    calls.push({ method, params })
    if (method === TERMINATE) return terminate instanceof Error ? Promise.reject(terminate) : Promise.resolve(terminate)
    const a = queue.length > 1 ? queue.shift() : queue[0]
    if (a === 'hang') return new Promise(() => {})
    return a instanceof Error ? Promise.reject(a) : Promise.resolve(a)
  }
  const bg = createBgTerminals({
    env: { PUPPETEER_CODEX_VERSION: version }, request, out: (e) => events.push(e), getThreadId: () => threadId,
    timers: clock.timers, logError: (method, e) => errors.push(`${method}: ${e.message}`),
    ...(opts.fail ? { fail: opts.fail } : {}),
  })
  return { bg, clock, calls, events, errors, lists: () => calls.filter((c) => c.method === LIST).length }
}
const listOf = (...terminals) => ({ result: { data: terminals } })
const T1 = { processId: 'p1', command: ['npm', 'run', 'dev'] }
const T2 = { processId: 7, command: 'tail -f log' }

await check('A1 maps list items to tasks and terminate params', async () => {
  const tasks = toTasks({ data: [T1, T2, { nothing: 1 }] })
  assert.deepEqual(tasks.map(({ task_id, task_type, description }) => ({ task_id, task_type, description })), [
    { task_id: 'p1', task_type: 'terminal', description: 'npm run dev' },
    { task_id: '7', task_type: 'terminal', description: 'tail -f log' },
  ])
  assert.deepEqual(toTasks({ terminals: [{ id: 'x', commandLine: 'sleep 9' }] })[0].description, 'sleep 9')
  assert.deepEqual(toTasks({ backgroundTerminals: [{ terminalId: 'y' }] })[0].description, 'y')
  assert.deepEqual(toTasks(null), [])
  assert.deepEqual(terminateParams('t1', tasks[1]), { threadId: 't1', processId: 7 })
  assert.deepEqual(terminateParams('t1', toTasks({ data: [{ id: 'x' }] })[0]), { threadId: 't1', id: 'x' })
})

await check('A2 off without both methods known', async () => {
  for (const version of ['0.133.0', '0.133.0-alpha.1', '', '0.140.0', '0.0.0', undefined]) {
    const h = harness({ version })
    assert.equal(h.bg.enabled(), false, String(version))
    let called = false
    h.bg.atTurnEnd(() => { called = true })
    assert.equal(called, true, 'calls back at once when off')
    await h.bg.stop('p1')
    await h.bg.refresh()
    assert.equal(h.calls.length, 0, String(version))
  }
  assert.equal(harness({ version: '0.154.0' }).bg.enabled(), true)
  assert.equal(harness({ version: '0.160.2' }).bg.enabled(), true)
})

await check('A3 caps table marks both methods', async () => {
  for (const m of [LIST, TERMINATE]) {
    assert.equal(codexCaps('0.154.0')[m], true)
    assert.equal(codexCaps('0.133.0-alpha.1')[m], false)
    assert.equal(codexCaps('')[m], null)
    assert.equal(codexCaps('0.140.0')[m], null)
  }
})

await check('A4 polls only while terminals live, none after close', async () => {
  const h = harness({ answers: [listOf(T1), listOf(T1), listOf()] })
  let done = false
  h.bg.atTurnEnd(() => { done = true })
  assert.equal(done, false, 'waits for the list')
  await flush()
  assert.equal(done, true)
  assert.equal(h.lists(), 1)
  assert.deepEqual(h.calls[0].params, { threadId: 't1' })
  assert.equal(h.events.length, 1)
  assert.deepEqual(h.events[0].tasks, [{ task_id: 'p1', task_type: 'terminal', description: 'npm run dev' }])
  assert.equal(h.events[0].type, 'system')
  assert.equal(h.events[0].subtype, 'background_tasks_changed')
  assert.deepEqual(h.clock.armed(), [5000])
  h.clock.fire(5000); await flush()
  assert.equal(h.lists(), 2)
  assert.equal(h.events.length, 1, 'the same set is not sent again')
  h.clock.fire(5000); await flush()
  assert.equal(h.lists(), 3)
  assert.deepEqual(h.events[1].tasks, [])
  assert.deepEqual(h.clock.armed(), [], 'no poll with no terminal')
  // Closed: neither a turn end nor a refresh calls codex.
  const c = harness({ answers: [listOf(T1)] })
  c.bg.atTurnEnd(() => {}); await flush()
  c.bg.close()
  assert.deepEqual(c.clock.armed(), [])
  await c.bg.refresh()
  let after = false
  c.bg.atTurnEnd(() => { after = true }); await flush()
  assert.equal(after, true)
  assert.equal(c.lists(), 1)
  // An empty first list sends nothing and arms nothing.
  const e = harness({ answers: [listOf()] })
  e.bg.atTurnEnd(() => {}); await flush()
  assert.equal(e.events.length, 0)
  assert.deepEqual(e.clock.armed(), [])
  // No thread yet: no call.
  const n = harness({ threadId: null })
  n.bg.atTurnEnd(() => {}); await flush()
  assert.equal(n.calls.length, 0)
})

await check('A5 errors stay on stderr; an unknown method turns it off', async () => {
  // A failed list keeps the last set and the poll.
  const h = harness({ answers: [listOf(T1), { error: { code: -32000, message: 'boom' } }] })
  h.bg.atTurnEnd(() => {}); await flush()
  h.clock.fire(5000); await flush()
  assert.deepEqual(h.errors, [`${LIST}: boom`])
  assert.equal(h.events.length, 1)
  assert.deepEqual(h.clock.armed(), [5000])
  // A thrown request (timeout) is the same.
  const t = harness({ answers: [listOf(T1), new Error('timed out')] })
  t.bg.atTurnEnd(() => {}); await flush()
  t.clock.fire(5000); await flush()
  assert.deepEqual(t.errors, [`${LIST}: timed out`])
  assert.deepEqual(t.clock.armed(), [5000])
  // A failed terminate is logged and followed by one list.
  const f = harness({ answers: [listOf(T1)], terminate: { error: { code: -32000, message: 'nope' } } })
  f.bg.atTurnEnd(() => {}); await flush()
  await f.bg.stop('p1')
  assert.deepEqual(f.errors, [`${TERMINATE}: nope`])
  assert.equal(f.lists(), 2)
  // Unknown method after a set went out: off, `[]` once, no log, no poll.
  const unknown = { error: { code: -32601, message: 'method not found' } }
  const u = harness({ answers: [listOf(T1), unknown] })
  u.bg.atTurnEnd(() => {}); await flush()
  u.clock.fire(5000); await flush()
  assert.equal(u.bg.enabled(), false)
  assert.deepEqual(u.events.map((e) => e.tasks), [[{ task_id: 'p1', task_type: 'terminal', description: 'npm run dev' }], []])
  assert.deepEqual(u.errors, [])
  assert.deepEqual(u.clock.armed(), [])
  // Unknown on the first list: nothing at all.
  const u0 = harness({ answers: [unknown] })
  u0.bg.atTurnEnd(() => {}); await flush()
  assert.deepEqual([u0.events, u0.errors, u0.clock.armed()], [[], [], []])
})

await check('A6 Stop terminates a listed terminal only, then lists again', async () => {
  const h = harness({ answers: [listOf(T1, T2), listOf(T2)] })
  h.bg.atTurnEnd(() => {}); await flush()
  await h.bg.stop('nope')
  assert.equal(h.calls.filter((c) => c.method === TERMINATE).length, 0)
  await h.bg.stop('7')
  assert.deepEqual(h.calls.filter((c) => c.method === TERMINATE).map((c) => c.params), [{ threadId: 't1', processId: 7 }])
  assert.equal(h.lists(), 2)
  assert.deepEqual(h.events.at(-1).tasks.map((t) => t.task_id), ['7'])
})

await check('A7 a turn end waits at most 3 s for the list', async () => {
  const h = harness({ answers: ['hang'] })
  let done = false
  h.bg.atTurnEnd(() => { done = true })
  await flush()
  assert.equal(done, false)
  h.clock.fire(3000)
  assert.equal(done, true)
})

await check('A8 a throwing turn end goes to fail, never out of the timer or promise', async () => {
  const escaped = []
  const onRejection = (e) => escaped.push(e)
  process.on('unhandledRejection', onRejection)
  try {
    // The list answers: the turn end runs from refresh().finally.
    const failed = []
    const h = harness({ answers: [listOf(T1)], fail: (e) => failed.push(e.message) })
    h.bg.atTurnEnd(() => { throw new Error('boom') })
    await sleep(50)
    assert.deepEqual(failed, ['boom'])
    // The list hangs: the turn end runs from the cap timer.
    const timed = []
    const t = harness({ answers: ['hang'], fail: (e) => timed.push(e.message) })
    t.bg.atTurnEnd(() => { throw new Error('boom') })
    await flush()
    assert.doesNotThrow(() => t.clock.fire(3000))
    assert.deepEqual(timed, ['boom'])
    // Without a `fail`, it is logged like the other errors.
    const d = harness({ answers: ['hang'] })
    d.bg.atTurnEnd(() => { throw new Error('boom') })
    await flush()
    d.clock.fire(3000)
    assert.deepEqual(d.errors, ['turn end: boom'])
    await sleep(50)
    assert.deepEqual(escaped, [])
  } finally {
    process.off('unhandledRejection', onRejection)
  }
})

await check('A9 overlapping reads: the newest list wins, an older read waits for it', async () => {
  const defer = () => { let resolve; const promise = new Promise((r) => { resolve = r }); return { promise, resolve } }
  const ids = (h) => h.events.map((e) => e.tasks.map((t) => t.task_id))
  // The older reply comes last: it does not overwrite the newer list.
  let a = defer(), b = defer()
  let h = harness({ answers: [a.promise, b.promise] })
  let first = h.bg.refresh(), second = h.bg.refresh()
  b.resolve(listOf(T2)); await second
  a.resolve(listOf(T1)); await first
  assert.deepEqual(ids(h), [['7']])
  // The older reply comes first: dropped, and its caller (a turn end) waits for the newest list.
  a = defer(); b = defer()
  h = harness({ answers: [a.promise, b.promise] })
  let settled = false
  first = h.bg.refresh().then(() => { settled = true }); second = h.bg.refresh()
  a.resolve(listOf(T1)); await sleep(10)
  assert.equal(settled, false)
  assert.deepEqual(ids(h), [])
  b.resolve(listOf(T2)); await first
  assert.deepEqual(ids(h), [['7']])
})

// ── Part B ───────────────────────────────────────────────────────────────────

const baseEnv = { ...process.env }
for (const k of Object.keys(baseEnv)) if (k.startsWith('PUPPETEER_')) delete baseEnv[k]
const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

// One sidecar on the framing fixture: a session that stays open, turns that
// complete after 50 ms.
async function session(name, env, steps) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-bg-${name}-`))
  const rpcOut = join(work, 'rpc.ndjson')
  const child = spawn('node', [join(here, 'index.mjs')], {
    cwd: work,
    detached: true,
    stdio: ['pipe', 'pipe', 'pipe'],
    env: {
      ...baseEnv,
      PUPPETEER_CODEX_PATH: join(here, 'test-fixture-framing.mjs'),
      PUPPETEER_FRAMING_RPC_OUT: rpcOut,
      PUPPETEER_FIXTURE_COMPLETE_MS: '50',
      PUPPETEER_CODEX_KEEP_OPEN: '1',
      PUPPETEER_CODEX_VERSION: '0.154.0',
      ...env,
    },
  })
  groups.add(child.pid)
  const msgs = []
  let buf = ''
  let stderr = ''
  child.stderr.on('data', (d) => { stderr += d })
  child.stdout.on('data', (d) => {
    buf += d
    let nl
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
      try { msgs.push(JSON.parse(line)) } catch {}
    }
  })
  const exited = new Promise((r) => child.on('exit', (code) => r(code)))
  const send = (cmd) => child.stdin.write(JSON.stringify(cmd) + '\n')
  const waitFor = (pred, n = 1, ms = 4000) => new Promise((resolve, reject) => {
    const t0 = Date.now()
    const tick = () => {
      const hits = msgs.filter(pred)
      if (hits.length >= n) return resolve(hits[n - 1])
      if (Date.now() - t0 > ms) return reject(new Error(`${name}: timed out waiting (${JSON.stringify(msgs.map((m) => m.subtype || m.type))})`))
      setTimeout(tick, 10)
    }
    tick()
  })
  const rpc = () => existsSync(rpcOut)
    ? readFileSync(rpcOut, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
    : []
  const bgCalls = (method) => rpc().filter((r) => r.method === method)
  try {
    await waitFor((m) => m.type === '_puppeteer_ready')
    await steps({ send, waitFor, msgs, end: () => child.stdin.end(), exited, bgCalls, stderr: () => stderr })
  } finally {
    child.stdin.end()
    await Promise.race([exited, sleep(2000)])
    try { process.kill(-child.pid, 'SIGKILL') } catch {}
  }
}

const prompt = (text) => ({ type: 'prompt', text })
const isBg = (m) => m.type === 'system' && m.subtype === 'background_tasks_changed'
const isResult = (m) => m.type === 'result'

await check('B1-B3 listed before the result; Stop terminates a listed one only', async () => {
  await session('list', { PUPPETEER_FIXTURE_BG_TERMINALS: JSON.stringify([T1, { processId: 'p2', command: 'tail -f log' }]) }, async ({ send, waitFor, msgs, bgCalls }) => {
    send(prompt('hi'))
    await waitFor(isResult)
    const bg = msgs.findIndex(isBg)
    assert.ok(bg >= 0 && bg < msgs.findIndex(isResult), 'the list goes out before the result')
    assert.deepEqual(msgs[bg].tasks, [
      { task_id: 'p1', task_type: 'terminal', description: 'npm run dev' },
      { task_id: 'p2', task_type: 'terminal', description: 'tail -f log' },
    ])
    send({ type: 'stop_task', taskId: 'nope' })
    await sleep(200)
    assert.equal(bgCalls(TERMINATE).length, 0, 'an unlisted id is not terminated')
    send({ type: 'stop_task', taskId: 'p1' })
    const next = await waitFor(isBg, 2)
    assert.deepEqual(next.tasks.map((t) => t.task_id), ['p2'])
    assert.deepEqual(bgCalls(TERMINATE).map((r) => r.params), [{ threadId: 'fixture-thread', processId: 'p1' }])
  })
})

await check('B4 nothing called on a codex without the methods', async () => {
  for (const version of ['0.133.0', '', '0.140.0']) {
    await session(`off-${version || 'none'}`, { PUPPETEER_CODEX_VERSION: version, PUPPETEER_FIXTURE_BG_TERMINALS: JSON.stringify([T1]) }, async ({ send, waitFor, msgs, bgCalls }) => {
      send(prompt('hi'))
      await waitFor(isResult)
      send({ type: 'stop_task', taskId: 'p1' })
      await sleep(150)
      assert.equal(bgCalls(LIST).length + bgCalls(TERMINATE).length, 0, version)
      assert.equal(msgs.filter(isBg).length, 0, version)
    })
  }
})

await check('B5 the list empties after Stop and the session can end', async () => {
  await session('end', { PUPPETEER_FIXTURE_BG_TERMINALS: JSON.stringify([T1]) }, async ({ send, waitFor, end, exited }) => {
    send(prompt('hi'))
    await waitFor(isResult)
    send({ type: 'stop_task', taskId: 'p1' })
    assert.deepEqual((await waitFor(isBg, 2)).tasks, [])
    end()
    assert.equal(await Promise.race([exited, sleep(3000).then(() => 'stuck')]), 0)
  })
})

await check('B6 polling stops once the terminals end', async () => {
  await session('poll', { PUPPETEER_FIXTURE_BG_TERMINALS: JSON.stringify([T1]), PUPPETEER_FIXTURE_BG_LISTS_LEFT: '3', PUPPETEER_CODEX_BG_POLL_MS: '50' }, async ({ send, waitFor, bgCalls }) => {
    send(prompt('hi'))
    await waitFor(isResult)
    assert.deepEqual((await waitFor(isBg, 2)).tasks, [])
    const settled = bgCalls(LIST).length
    assert.equal(settled, 4)
    await sleep(300)
    assert.equal(bgCalls(LIST).length, settled, 'no list once none is left')
  })
})

await check('B7 a failing list goes to stderr and the session goes on', async () => {
  await session('error', { PUPPETEER_FIXTURE_BG_TERMINALS: 'error' }, async ({ send, waitFor, msgs, stderr }) => {
    send(prompt('one'))
    await waitFor(isResult)
    send(prompt('two'))
    await waitFor(isResult, 2)
    assert.match(stderr(), /\[bg-terminals\] thread\/backgroundTerminals\/list failed: boom/)
    assert.equal(msgs.filter(isBg).length, 0)
    assert.equal(msgs.filter((m) => m.type === '_puppeteer_error').length, 0)
  })
})

await check('B8 an app-server without the methods: off, silent', async () => {
  await session('unknown', { PUPPETEER_FIXTURE_BG_TERMINALS: 'unknown' }, async ({ send, waitFor, msgs, bgCalls, stderr }) => {
    send(prompt('one'))
    await waitFor(isResult)
    send(prompt('two'))
    await waitFor(isResult, 2)
    assert.equal(bgCalls(LIST).length, 1, 'tried once, then off')
    assert.doesNotMatch(stderr(), /bg-terminals/)
    assert.equal(msgs.filter(isBg).length, 0)
  })
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ checks, pass }))
process.exit(pass ? 0 : 1)
