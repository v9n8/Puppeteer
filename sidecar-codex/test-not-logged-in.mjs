// Codex sign-in check (account-check.mjs): before any thread, a session asks
// `account/read`. An account that needs a ChatGPT login and has none ends with
// one coded `_puppeteer_error` and no thread request; an older codex without
// the method (or one that refuses it) runs as before; no reply is a timeout
// error with no code. A turn that fails with `unauthorized` carries the same
// code, so the app marks the account either way.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { authCode, bringUpFailure, NOT_LOGGED_IN } from './account-check.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

// One session on the fixture; a prompt is sent once it is ready. Resolves on exit.
function runSidecar(name, { account, turns = [{}], env = {} } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-login-${name}-`))
  const log = join(work, 'fixture.jsonl')
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_FIXTURE_ACCOUNT', 'PUPPETEER_CODEX_RPC_TIMEOUT_SCALE']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        PUPPETEER_FIXTURE_USAGE: JSON.stringify({ turns }),
        PUPPETEER_FIXTURE_LOG: log,
        ...(account ? { PUPPETEER_FIXTURE_ACCOUNT: account } : {}),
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
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
      }
    })
    // A hang fails the test instead of blocking CI.
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      const methods = existsSync(log)
        ? readFileSync(log, 'utf8').trim().split('\n').map((l) => JSON.parse(l)).filter((e) => e.method).map((e) => e.method)
        : []
      rmSync(work, { recursive: true, force: true })
      resolve({
        code,
        methods,
        errors: out.filter((m) => m.type === '_puppeteer_error'),
        results: out.filter((m) => m.type === 'result'),
      })
    })
  })
}

const threadCalls = (run) => run.methods.filter((m) => m.startsWith('thread/'))
const ranTurn = (run) => run.code === 0 && run.errors.length === 0 &&
  run.results.length === 1 && run.results[0].subtype === 'success' &&
  run.methods.indexOf('account/read') >= 0 &&
  run.methods.indexOf('account/read') < run.methods.indexOf('thread/start')

// E1: signed out, new session, resume and fork — one coded error, no thread, exit ≠ 0.
const signedOutRuns = [
  await runSidecar('signed-out', { account: 'signed-out' }),
  await runSidecar('signed-out-resume', { account: 'signed-out', env: { PUPPETEER_RESUME_SESSION: 't1' } }),
  await runSidecar('signed-out-fork', { account: 'signed-out', env: { PUPPETEER_RESUME_SESSION: 't1', PUPPETEER_FORK_SESSION: '1' } }),
]
const signedOutOk = signedOutRuns.every((run) => run.code !== 0 &&
  run.errors.length === 1 && run.errors[0].code === NOT_LOGGED_IN &&
  /not signed in/i.test(run.errors[0].error) && !/\n\s+at /.test(run.errors[0].error) &&
  run.methods.includes('account/read') && threadCalls(run).length === 0 && run.results.length === 0)

// E2: signed in, or no login needed ({}): the turn runs as before.
const signedIn = await runSidecar('signed-in')
const noAuth = await runSidecar('no-auth', { account: 'none' })
const signedInOk = ranTurn(signedIn) && ranTurn(noAuth)

// E3: an older codex (-32601) or one that refuses the method (-32600): check skipped.
const unknown = await runSidecar('unknown', { account: 'unknown' })
const invalid = await runSidecar('invalid', { account: 'invalid' })
const skippedOk = ranTurn(unknown) && ranTurn(invalid)

// E4: no reply — a timeout error naming account/read, no code, no thread, exit ≠ 0.
// 10s scaled by 0.01 → 0.1s.
const silent = await runSidecar('silent', { account: 'silent', env: { PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.01' } })
const timeoutOk = silent.code !== 0 && silent.errors.length === 1 &&
  /account\/read timed out after 0\.1s/.test(silent.errors[0].error) && !('code' in silent.errors[0]) &&
  threadCalls(silent).length === 0

// R4: a turn that fails with `unauthorized` carries the code — reported at
// turn/completed, or first on a final `error` notification; any other code does not.
const unauthorized = { message: 'Your access token could not be refreshed.', codexErrorInfo: 'unauthorized', additionalDetails: null }
const usageLimit = { message: "You've hit your usage limit.", codexErrorInfo: 'usageLimitExceeded', additionalDetails: null }
const failedTurn = await runSidecar('turn-unauthorized', { turns: [{ status: 'failed', error: unauthorized }] })
const errorNote = await runSidecar('error-unauthorized', { turns: [{ errors: [{ error: unauthorized, willRetry: false }], status: 'failed', error: unauthorized }] })
const otherCode = await runSidecar('turn-usage-limit', { turns: [{ errors: [{ error: usageLimit, willRetry: false }], status: 'failed', error: usageLimit }] })
const tagged = (run) => run.errors.length === 1 && run.errors[0].code === NOT_LOGGED_IN &&
  /not signed in, or its login expired/.test(run.errors[0].error) &&
  run.results.length === 1 && run.results[0].is_error === true
const inTurnOk = tagged(failedTurn) && tagged(errorNote) &&
  otherCode.errors.length === 1 && !('code' in otherCode.errors[0]) && otherCode.results[0]?.is_error === true

// authCode on both shapes of codexErrorInfo.
const pureOk = authCode({ codexErrorInfo: 'unauthorized' }).code === NOT_LOGGED_IN &&
  authCode({ codexErrorInfo: { unauthorized: { httpStatusCode: 401 } } }).code === NOT_LOGGED_IN &&
  !('code' in authCode({ codexErrorInfo: 'usageLimitExceeded' })) &&
  !('code' in authCode(null)) && !('code' in authCode('unauthorized'))

// Only the sign-in check's error is coded: a Node error with its own `code`
// (EPIPE, ENOENT) is reported by its stack, with no code.
const epipe = Object.assign(new Error('write EPIPE'), { code: 'EPIPE' })
const pureFailureOk = !('code' in bringUpFailure(epipe)) && bringUpFailure(epipe).error.includes('\n    at ') &&
  bringUpFailure('boom').error === 'boom' &&
  JSON.stringify(bringUpFailure(Object.assign(new Error('gone'), { code: NOT_LOGGED_IN }))) === JSON.stringify({ error: 'gone', code: NOT_LOGGED_IN })

const pass = !!(signedOutOk && signedInOk && skippedOk && timeoutOk && inTurnOk && pureOk && pureFailureOk)
console.log(JSON.stringify({
  signedOutOk, signedInOk, skippedOk, timeoutOk, inTurnOk, pureOk, pureFailureOk,
  codes: [...signedOutRuns, signedIn, noAuth, unknown, invalid, silent].map((r) => r.code),
  errors: [...signedOutRuns, silent, failedTurn, errorNote, otherCode].map((r) => r.errors),
  pass,
}))
process.exit(pass ? 0 : 1)
