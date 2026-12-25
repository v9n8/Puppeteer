// Overloaded Codex turn (`serverOverloaded`) that ran no tool: sent again on
// the same model with the same params, up to 5 times, waiting 2, 4, 8, 16 and
// 30 s (scaled down here by PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE). No retry
// once a tool ran, for a slash call, for another error, or after Stop; Stop
// during a wait ends the turn `interrupted`. The fallback model after the
// retries is test-model-fallback.mjs.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { nextOverloadRetry, overloadWaitScale } from './overload-retry.mjs'
import { createModelFallback } from './model-fallback.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')
const checks = {}

// ── pure ──────────────────────────────────────────────────────────────────
checks.waits = [0, 1, 2, 3, 4, 5].map((n) => nextOverloadRetry(n, false, false)).join() === '2000,4000,8000,16000,30000,'
checks.toolsNoWait = nextOverloadRetry(0, true, false) === null
checks.compactNoWait = nextOverloadRetry(0, false, true) === null
checks.scale = overloadWaitScale({}) === 1 && overloadWaitScale({ PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.5' }) === 0.5 &&
  overloadWaitScale({ PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '9' }) === 1 && overloadWaitScale({ PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: 'x' }) === 1

const OV = { message: 'Selected model is at capacity', codexErrorInfo: 'serverOverloaded', additionalDetails: null }
const failedTurn = { turn: { status: 'failed', error: OV } }
const controller = (env = {}) => {
  const timers = [], cleared = [], starts = [], notes = []
  const c = createModelFallback(env, false, (t, l) => notes.push([t, l]), () => {},
    { restart: (a) => starts.push(a), schedule: (f, ms) => timers.push({ f, ms }), clear: (t) => cleared.push(t) })
  return { c, timers, cleared, starts, notes }
}
const userTurn = ['p', [], null, false]
{
  const { c, timers, starts, notes } = controller()
  c.model(userTurn, false, 'main')
  for (let i = 0; i < 6; i++) {
    c.holds(OV)
    if (!c.retry(failedTurn)) break
    timers[timers.length - 1].f()
    c.model(starts[starts.length - 1], false, 'main')
    c.params({})
  }
  checks.controllerWaits = timers.map((t) => t.ms).join() === '2000,4000,8000,16000,30000' && starts.length === 5 &&
    notes.map(([t]) => t).join('|') === [1, 2, 3, 4, 5].map((n) => `Codex is overloaded, retrying (${n}/5) in ${[2, 4, 8, 16, 30][n - 1]} s`).join('|') &&
    notes.every(([, l]) => l === 'warn') && !c.holds(OV)
}
{
  const { c, timers } = controller({ PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.25' })
  c.model(userTurn, false, 'main')
  c.retry(failedTurn)
  checks.controllerScaled = timers[0]?.ms === 500
}
{
  const { c, timers } = controller()
  c.model(userTurn, false, 'main')
  c.toolRan()
  checks.toolRanNoRetry = !c.holds(OV) && !c.retry(failedTurn) && !timers.length
  c.model(['/compact', [], null, false], true, 'main')
  checks.slashNoRetry = !c.holds(OV) && !c.retry(failedTurn) && !timers.length
  c.model(userTurn, false, 'main')
  checks.otherCodeNoRetry = !c.holds({ codexErrorInfo: 'usageLimitExceeded' }) && !c.retry({ turn: { status: 'failed', error: { codexErrorInfo: 'usageLimitExceeded' } } })
  checks.newTurnResetsTools = c.holds(OV)
  // Nor on the fallback model: its tools could run twice too.
  const f = controller({ PUPPETEER_CODEX_FALLBACK_MODEL: 'fb' })
  f.c.model(userTurn, false, 'main')
  f.c.toolRan()
  checks.toolRanNoFallback = !f.c.holds(OV) && !f.c.retry(failedTurn) && !f.starts.length && !f.timers.length
}
{
  const { c, timers, cleared, starts } = controller()
  c.model(userTurn, false, 'main')
  c.retry(failedTurn)
  checks.lateOverloadHeldWhileWaiting = c.holds(OV)
  checks.otherErrorShownWhileWaiting = !c.holds({ message: 'late' }) && !c.holds({ codexErrorInfo: 'usageLimitExceeded' })
  checks.cancelWhileWaiting = c.cancel() === true && cleared.length === 1 && !starts.length && !c.holds({ message: 'x' })
  const b = controller()
  b.c.model(userTurn, false, 'main')
  checks.stopBeforeFailureNoRetry = b.c.cancel() === false && !b.c.holds(OV) && !b.c.retry(failedTurn) && !b.timers.length
  void timers
}
{
  // Same params object on the retry: the framing seed and effort go out as on the first try.
  const { c, timers, starts } = controller()
  c.model(userTurn, false, 'main')
  const first = c.params({ threadId: 't', input: [{ type: 'text', text: 'SEED\n\np' }] })
  c.retry(failedTurn)
  timers[0].f()
  c.model(starts[0], false, 'main')
  checks.replaySameParams = c.params({ threadId: 't', input: [] }) === first && c.retried
}

// ── sidecar + fake app-server ─────────────────────────────────────────────
// Sends `prompts` once ready; `onLine(msg, child)` sees every output line.
function runSidecar(name, script, { prompts = ['p0'], env = {}, onLine } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-overload-${name}-`))
  const log = join(work, 'fixture.log')
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_SEED_STYLE', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_MODEL', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_FALLBACK_MODEL', 'PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        ...(script ? { PUPPETEER_FIXTURE_USAGE: JSON.stringify(script) } : {}),
        PUPPETEER_FIXTURE_LOG: log,
        PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.002',
        ...env,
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
        out.push(msg)
        if (msg.type === '_puppeteer_ready') for (const text of prompts) child.stdin.write(JSON.stringify({ type: 'prompt', text }) + '\n')
        onLine?.(msg, child)
      }
    })
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      const rpc = existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []
      resolve({
        code,
        out,
        rpc,
        starts: rpc.filter((m) => m.method === 'turn/start').map((m) => m.params),
        results: out.filter((m) => m.type === 'result'),
        errors: out.filter((m) => m.type === '_puppeteer_error').map((m) => m.error),
        warns: out.filter((m) => m.type === '_puppeteer_log' && /^Codex is overloaded, retrying/.test(m.text)).map((m) => m.text),
        count: (type) => out.filter((m) => m.type === type).length,
      })
    })
  })
}

// As the broker decides it: a `_puppeteer_error` fails the run until a `success` result clears it.
function brokerStatus(run) {
  let unresolved = false
  for (const m of run.out) {
    if (m.type === '_puppeteer_error') unresolved = true
    else if (m.type === 'result' && m.subtype === 'success') unresolved = false
  }
  return unresolved || run.code !== 0 ? 'failed' : 'done'
}

const fail = { errors: [{ error: OV, willRetry: false }], status: 'failed', error: OV }
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const HINT = 'Codex servers are overloaded, try again later'

// Two overloads, then success: one success result, nothing reported as failed.
const t0 = Date.now()
const ok = await runSidecar('recover', { turns: [fail, fail, {}] })
checks.recoverThreeStarts = ok.starts.length === 3 && same(ok.starts[0], ok.starts[1]) && same(ok.starts[0], ok.starts[2])
checks.recoverOneResult = ok.results.length === 1 && ok.results[0].subtype === 'success' && ok.count('_puppeteer_done') === 1 &&
  ok.errors.length === 0 && ok.count('_puppeteer_turn_failed') === 0 && brokerStatus(ok) === 'done'
checks.recoverWarns = same(ok.warns, ['Codex is overloaded, retrying (1/5) in 2 s', 'Codex is overloaded, retrying (2/5) in 4 s'])
checks.recoverFast = Date.now() - t0 < 5000

// A tool ran before the overload: no retry, the error and its hint as today.
const tools = {
  command: { id: 'c1', type: 'commandExecution', command: 'ls', commandActions: [], status: 'completed', aggregatedOutput: '', exitCode: 0 },
  fileChange: { id: 'f1', type: 'fileChange', changes: [{ path: 'a.txt', kind: { type: 'add' }, diff: 'x' }], status: 'completed' },
  mcp: { id: 'm1', type: 'mcpToolCall', server: 's', tool: 't', status: 'completed', arguments: {}, result: { content: [] }, error: null },
}
for (const [name, item] of Object.entries(tools)) {
  const run = await runSidecar(`tool-${name}`, { turns: [{ ...fail, items: [item] }, {}] })
  checks[`noRetryAfter_${name}`] = run.starts.length === 1 && run.warns.length === 0 && run.errors.length === 1 &&
    run.errors[0].startsWith(HINT) && run.results[0]?.subtype === 'error_during_execution'
}

// Always overloaded: the first try and 5 retries, then the failure as today.
const always = await runSidecar('always', { turns: Array(7).fill(fail) })
checks.alwaysSixStarts = always.starts.length === 6 && always.warns.length === 5 &&
  same(always.warns.map((w) => w.match(/in (\d+) s$/)[1]), ['2', '4', '8', '16', '30'])
checks.alwaysFails = always.results.length === 1 && always.results[0].subtype === 'error_during_execution' &&
  always.results[0].errors[0].startsWith(HINT) && always.errors.length === 1 && brokerStatus(always) === 'failed'

// The framing seed goes out on the first try and its retry, and never again.
const seeded = await runSidecar('seed', { turns: [fail, {}, {}] }, {
  prompts: ['p0', 'p1'],
  env: { PUPPETEER_RESUME_SESSION: 'thr-old', PUPPETEER_CODEX_SEED_FRAMING: 'SEED-TEXT' },
})
checks.seedSameParams = seeded.starts.length === 3 && same(seeded.starts[0], seeded.starts[1]) &&
  JSON.stringify(seeded.starts[0].input).includes('SEED-TEXT') && !JSON.stringify(seeded.starts[2].input).includes('SEED-TEXT')
checks.seedOnce = seeded.count('_puppeteer_framing_seeded') === 1 && seeded.results.length === 2

// During the wait: a new prompt waits for the turn's result, a steer is refused.
let sentDuringWait = false
const during = await runSidecar('during-wait', { turns: [fail, {}, {}] }, {
  env: { PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.2' },
  onLine: (m, child) => {
    if (sentDuringWait || m.type !== '_puppeteer_log' || !/retrying \(1\/5\)/.test(m.text)) return
    sentDuringWait = true
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'second' }) + '\n')
    child.stdin.write(JSON.stringify({ type: 'steer', id: 'steer-1', text: 'more' }) + '\n')
  },
})
const refused = during.out.filter((m) => m.type === '_puppeteer_steer_refused')
checks.waitQueuesPrompt = during.starts.length === 3 && same(during.starts[0], during.starts[1]) &&
  JSON.stringify(during.starts[2].input).includes('second') && during.results.length === 2
checks.waitRefusesSteer = refused.length === 1 && refused[0].id === 'steer-1' && !during.rpc.some((m) => m.method === 'turn/steer') &&
  during.out.some((m) => m.type === '_puppeteer_log' && /Steer not applied: no turn is running/.test(m.text))

// Stop during the wait: the turn ends interrupted, and the timer never fires.
// The Stop races the 1 s wait: on a loaded machine it can be read after the
// retry started. That retry runs until interrupted, so its turn/interrupt
// shows the Stop came too late; such a run proves nothing and is played again.
const STOP_WAIT_MS = 1000 // the first wait (2 s) × the scale below
const usage = { inputTokens: 100, cachedInputTokens: 0, outputTokens: 10 }
const untilInterrupted = { everyMs: 50, maxUpdates: 100, updates: [{ total: usage, last: usage }] }
const stopTooLate = (run) => run.rpc.some((m) => m.method === 'turn/interrupt')
function stopDuringWait() {
  let warnedAt = null, ending = false
  return runSidecar('stop', { turns: [fail, untilInterrupted] }, {
    env: { PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.5', PUPPETEER_CODEX_KEEP_OPEN: '1' },
    onLine: (m, child) => {
      if (warnedAt === null && m.type === '_puppeteer_log' && /retrying \(1\/5\)/.test(m.text)) {
        warnedAt = Date.now()
        child.stdin.write(JSON.stringify({ type: 'interrupt' }) + '\n')
      } else if (warnedAt !== null && m.type === 'result' && !ending) {
        ending = true
        // Past the wait: a timer left running would have sent a turn/start by then.
        setTimeout(() => child.stdin.end(), Math.max(0, warnedAt + STOP_WAIT_MS + 500 - Date.now()))
      }
    },
  })
}
let stop
for (let attempt = 0; attempt < 3; attempt++) {
  stop = await stopDuringWait()
  if (!stopTooLate(stop)) break
}
checks.stopInterrupted = !stopTooLate(stop) && stop.starts.length === 1 && stop.results.length === 1 && stop.results[0].subtype === 'interrupted' &&
  stop.results[0].is_error === false && stop.count('_puppeteer_done') === 1 && stop.errors.length === 0 && brokerStatus(stop) === 'done'

// Another failure: no wait, as today.
const quota = { message: 'limit', codexErrorInfo: 'usageLimitExceeded' }
const other = await runSidecar('other', { turns: [{ errors: [{ error: quota, willRetry: false }], status: 'failed', error: quota }, {}] })
checks.otherNoRetry = other.starts.length === 1 && other.warns.length === 0 && other.errors.length === 1 && brokerStatus(other) === 'failed'

// Items mode (no usage script): a turn played from PUPPETEER_FIXTURE_ITEMS / _SLASH.
const T = 'fixture-thread'
const turnStarted = { method: 'turn/started', params: { threadId: T, turn: { id: 'fixture-turn' } } }
const ovError = { method: 'error', params: { threadId: T, turnId: 'fixture-turn', error: OV, willRetry: false } }
const ovCompleted = { method: 'turn/completed', params: { threadId: T, turn: { id: 'fixture-turn', status: 'failed', error: OV } } }

// An overloaded /compact: no retry, the error as today.
const compact = await runSidecar('compact', null, {
  prompts: ['/compact'],
  env: { PUPPETEER_FIXTURE_ITEMS: '[]', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': [turnStarted, ovError, ovCompleted, { hold: true }] }) },
})
checks.compactNoRetry = compact.rpc.filter((m) => m.method === 'thread/compact/start').length === 1 && compact.starts.length === 0 &&
  compact.warns.length === 0 && compact.errors.length === 1 && compact.errors[0].startsWith(HINT) && brokerStatus(compact) === 'failed'

// Stop after the held overload error, before turn/completed: no retry, the error once.
let heldStop = false
const stopHeld = await runSidecar('stop-held', null, {
  env: { PUPPETEER_FIXTURE_ITEMS: JSON.stringify([turnStarted, ovError, { hold: true }]), PUPPETEER_CODEX_KEEP_OPEN: '1' },
  onLine: (m, child) => {
    if (heldStop || m.type !== '_puppeteer_ready') return
    heldStop = true
    // The held error shows no line: Stop once the fixture (30 ms after turn/start) has sent it.
    setTimeout(() => {
      child.stdin.write(JSON.stringify({ type: 'interrupt' }) + '\n')
      setTimeout(() => child.stdin.end(), 300)
    }, 400)
  },
})
checks.stopHeldNoRetry = stopHeld.starts.length === 1 && stopHeld.warns.length === 0 && stopHeld.errors.length === 1 &&
  stopHeld.errors[0].startsWith(HINT) && stopHeld.results.length === 1 && stopHeld.count('_puppeteer_done') === 1

const failed = Object.keys(checks).filter((k) => !checks[k])
console.log(JSON.stringify({ failed, pass: !failed.length }))
process.exit(failed.length ? 1 : 0)
