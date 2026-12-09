// Codex fallback model: a turn that fails with `serverOverloaded` runs once
// more on PUPPETEER_CODEX_FALLBACK_MODEL, with no failure reported for the
// first attempt; every other failure, a second overload, an unset fallback,
// a fallback equal to the model and a no-tools run keep today's error path.
// The turn after a retried one goes back to the main model. A verify round
// after a retry stays on the fallback; a held overload the turn did not end on
// (interrupted) is still shown; a retry keeps the turn's request budget.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { createModelFallback } from './model-fallback.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

// Each prompt in `prompts` is sent once the session is ready; resolves on exit
// with the sidecar's output and the `turn/start` params the fixture received.
function runSidecar(name, script, { prompts = 1, env = {} } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-fallback-${name}-`))
  const log = join(work, 'fixture.log')
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_MODEL', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_FALLBACK_MODEL']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        PUPPETEER_FIXTURE_USAGE: JSON.stringify(script),
        PUPPETEER_FIXTURE_LOG: log,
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
        if (msg.type === '_puppeteer_ready') {
          for (let i = 0; i < prompts; i++) child.stdin.write(JSON.stringify({ type: 'prompt', text: `p${i}` }) + '\n')
        }
      }
    })
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      const starts = existsSync(log)
        ? readFileSync(log, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((m) => m.method === 'turn/start').map((m) => m.params)
        : []
      resolve({
        code,
        out,
        starts,
        results: out.filter((m) => m.type === 'result'),
        errors: out.filter((m) => m.type === '_puppeteer_error').map((m) => m.error),
        retried: out.filter((m) => m.type === '_puppeteer_log' && /^Retried on /.test(m.text)).map((m) => m.text),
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

const bd = (input, output) => ({ totalTokens: input + output, inputTokens: input, cachedInputTokens: 0, outputTokens: output, reasoningOutputTokens: 0 })
const update = (total, last) => ({ total, last, modelContextWindow: 258400 })
const overloaded = { message: 'Server overloaded', codexErrorInfo: 'serverOverloaded', additionalDetails: null }
// Codex reports the final failure on `error` (willRetry: false), then on turn/completed.
const overloadedTurn = { updates: [update(bd(100, 10), bd(100, 10))], errors: [{ error: overloaded, willRetry: false }], status: 'failed', error: overloaded }
const FB = { PUPPETEER_CODEX_FALLBACK_MODEL: ' fb ' }
const checks = {}

// Off by default: no env, an overload fails the turn as today.
const off = await runSidecar('off', { turns: [overloadedTurn] })
checks.offNoRetry = off.starts.length === 1 && off.results.length === 1 && off.results[0].is_error === true &&
  off.errors.length === 1 && off.retried.length === 0 && brokerStatus(off) === 'failed'

// Overloaded, then the retry on the fallback succeeds.
const ok = await runSidecar('retry', { turns: [overloadedTurn, { updates: [update(bd(130, 15), bd(30, 5))] }] }, { env: FB })
checks.retryOnFallback = ok.starts.length === 2 && !('model' in ok.starts[0]) && ok.starts[1].model === 'fb' &&
  JSON.stringify(ok.starts[0].input) === JSON.stringify(ok.starts[1].input)
checks.retryNoFailure = ok.results.length === 1 && ok.results[0].subtype === 'success' && ok.errors.length === 0 && brokerStatus(ok) === 'done'
checks.retryModelAndUsage = ok.results[0]?.model === 'fb' && ok.results[0]?.usage?.input_tokens === 30 && ok.results[0]?.usage?.output_tokens === 5
checks.retryLogLine = ok.retried.length === 1 && ok.retried[0] === 'Retried on fb'

// Every other failure keeps today's path: one turn/start, reported as before.
const other = {
  usageLimit: { message: 'limit', codexErrorInfo: 'usageLimitExceeded' },
  http: { message: 'Connection failed', codexErrorInfo: { httpConnectionFailed: { httpStatusCode: 502 } } },
  disconnected: { message: 'gone', codexErrorInfo: { responseStreamDisconnected: { httpStatusCode: null } } },
  unauthorized: { message: 'login', codexErrorInfo: 'unauthorized' },
  context: { message: 'too long', codexErrorInfo: 'contextWindowExceeded' },
  unknown: { message: 'what', codexErrorInfo: 'madeUpCode' },
  noCode: { message: 'plain' },
}
for (const [name, error] of Object.entries(other)) {
  const run = await runSidecar(name, { turns: [{ errors: [{ error, willRetry: false }], status: 'failed', error }, {}] }, { env: FB })
  checks[`noRetry_${name}`] = run.starts.length === 1 && run.results.length === 1 && run.results[0].is_error === true &&
    run.errors.length === 1 && run.retried.length === 0 && brokerStatus(run) === 'failed'
}
const stopped = await runSidecar('interrupted', { turns: [{ status: 'interrupted' }, {}] }, { env: FB })
checks.noRetry_interrupted = stopped.starts.length === 1 && stopped.results[0]?.subtype === 'interrupted' && stopped.retried.length === 0
const refused = await runSidecar('refused', { turns: [{ fail: true }, {}] }, { env: FB })
checks.noRetry_refused = refused.starts.length === 1 && refused.results.length === 0 && refused.errors.length === 1 && refused.retried.length === 0

// The retry fails too: its failure is reported, and there is no second retry.
const twice = await runSidecar('twice', { turns: [overloadedTurn, overloadedTurn, {}] }, { env: FB })
checks.maxOneRetry = twice.starts.length === 2 && twice.results.length === 1 && twice.results[0].is_error === true &&
  twice.errors.length >= 1 && twice.retried.length === 1 && brokerStatus(twice) === 'failed'

// The next turns go back to the main model: named once, then left alone.
const back = await runSidecar('restore', { turns: [overloadedTurn, {}, {}, {}] }, { prompts: 3, env: FB })
checks.nextTurnMainModel = back.starts.length === 4 && back.starts[1].model === 'fb' && back.starts[2].model === 'fixture' &&
  !('model' in back.starts[3]) && back.results.length === 3 && back.results[1].model === 'fixture'

// A fallback equal to the model, and a no-tools side task: no retry.
const same = await runSidecar('same', { turns: [overloadedTurn, {}] }, { env: { PUPPETEER_CODEX_MODEL: 'fb', ...FB } })
checks.noRetry_sameModel = same.starts.length === 1 && same.results[0]?.is_error === true && same.retried.length === 0
const noTools = await runSidecar('no-tools', { turns: [overloadedTurn, {}] }, { env: { PUPPETEER_CODEX_NO_TOOLS: '1', ...FB } })
checks.noRetry_noTools = noTools.starts.length === 1 && noTools.retried.length === 0

// Pure: startTurn(text, images, state, again, mode, started) arguments.
const pure = () => {
  const reported = []
  const fb = createModelFallback({ PUPPETEER_CODEX_FALLBACK_MODEL: 'fb' }, false, () => {}, (i) => (typeof i === 'string' ? i : null), (e) => reported.push(e))
  return { fb, reported }
}
const userTurn = ['p', [], null, false]
const verifyRound = ['check', [], null, true]
{
  const { fb } = pure()
  fb.model(userTurn, false, 'main')
  fb.holds(overloaded)
  const retried = fb.retry({ turn: { status: 'failed', error: overloaded } })
  const retryModel = fb.model(fb.args, false, 'main')
  const verifyModel = fb.model(verifyRound, true, 'main')
  checks.verifyAfterRetryOnFallback = retried && retryModel === 'fb' && verifyModel === 'fb' && fb.used === 'fb'
  const nextModel = fb.model(userTurn, false, 'main')
  checks.nextTurnAfterVerifyRestores = nextModel === 'main' && fb.used === null
  const { fb: plain } = pure()
  plain.model(userTurn, false, 'main')
  plain.retry({ turn: { status: 'completed' } })
  checks.verifyWithoutRetrySendsNoModel = plain.model(verifyRound, true, 'main') === undefined && plain.used === null
}
{
  const { fb, reported } = pure()
  fb.model(userTurn, false, 'main')
  fb.holds(overloaded)
  const again = fb.retry({ turn: { status: 'interrupted' } })
  checks.heldReportedOnInterrupt = !again && reported.length === 1 && reported[0] === overloaded
  const f = pure()
  f.fb.model(userTurn, false, 'main')
  f.fb.holds(overloaded)
  f.fb.retry({ turn: { status: 'failed', error: overloaded } })
  f.fb.model(f.fb.args, false, 'main')
  f.fb.retry({ turn: { status: 'failed', error: overloaded } })
  checks.heldNotReportedOnFailed = f.reported.length === 0
}

// The sidecar: an overload, then the turn is interrupted — one error, no retry.
const cut = await runSidecar('held-interrupted', { turns: [{ errors: [{ error: overloaded, willRetry: false }], status: 'interrupted' }, {}] }, { env: FB })
checks.heldOverloadShownOnInterrupt = cut.starts.length === 1 && cut.retried.length === 0 &&
  cut.errors.length === 1 && /overloaded/i.test(cut.errors[0]) && cut.results[0]?.subtype === 'interrupted'

// PUPPETEER_MAX_TURNS counts the requests of both attempts: two on the failed
// one, so the retry hits the limit of 3 on its first request.
const step = bd(10, 1)
const budget = await runSidecar('budget', {
  turns: [
    { updates: [update(bd(10, 1), step), update(bd(20, 2), step)], errors: [{ error: overloaded, willRetry: false }], status: 'failed', error: overloaded },
    { everyMs: 60, maxUpdates: 12, updates: Array.from({ length: 12 }, (_, i) => update(bd(30 + 10 * i, 3 + i), step)) },
  ],
}, { env: { ...FB, PUPPETEER_MAX_TURNS: '3' } })
const limit = budget.out.filter((m) => m.type === '_puppeteer_limit_reached')
const res = budget.results[0]
checks.retryKeepsBudget = budget.starts.length === 2 && limit.length === 1 && res?.subtype === 'error_max_turns' &&
  res.num_turns === 3 && res.usage?.input_tokens === 10

const failed = Object.keys(checks).filter((k) => !checks[k])
console.log(JSON.stringify({ failed, pass: !failed.length }))
process.exit(failed.length ? 1 : 0)
