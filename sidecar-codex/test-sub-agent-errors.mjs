// A Codex sub-agent's error is the sub-agent's, not the run's: it shows as a
// warning that names the sub-agent (and its model when known), sends no
// `_puppeteer_error`, and does not hide a later failure of the main turn. An
// error of the main thread is still reported as before.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { createSubAgents } from './sub-agents.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

function runSidecar(name, script) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-sub-errors-${name}-`))
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_LOG']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        PUPPETEER_FIXTURE_USAGE: JSON.stringify(script),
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
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'p0' }) + '\n')
      }
    })
    // A hang fails the test instead of blocking CI.
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({
        code,
        out,
        results: out.filter((m) => m.type === 'result'),
        errors: out.filter((m) => m.type === '_puppeteer_error').map((m) => m.error),
        warns: out.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text),
      })
    })
  })
}

// The run's final status as the broker decides it (src-tauri/src/runs/sidecar.rs,
// `unresolved_error` + `final_run_status`).
function brokerStatus(run) {
  let unresolved = false
  for (const m of run.out) {
    if (m.type === '_puppeteer_error') unresolved = true
    else if (m.type === 'result' && m.subtype === 'success') unresolved = false
  }
  return unresolved || run.code !== 0 ? 'failed' : 'done'
}

// 0. The warning text: names the sub-agent's model when a collabAgentToolCall
//    named it, says "sub-agent" either way.
const subs = createSubAgents()
subs.note({ method: 'item/started', params: { item: { type: 'collabAgentToolCall', receiverThreadIds: ['t2'], model: 'gpt-x' } } })
const named = subs.warning?.('t2', 'boom')
const unnamed = subs.warning?.('t9', 'boom')
const textOk = named === '⚠ Codex sub-agent (gpt-x): boom' && unnamed === '⚠ Codex sub-agent: boom'

const collab = { id: 'k-t2', type: 'collabAgentToolCall', tool: 'spawnAgent', status: 'completed', senderThreadId: 'fixture-thread', receiverThreadIds: ['t2'], prompt: 'Help', model: 'gpt-x', reasoningEffort: null, agentsStates: {} }
const subError = { method: 'error', params: { threadId: 't2', turnId: 'sub-turn', error: { message: 'sub boom' }, willRetry: false } }

// 1. A sub-agent's error, then the main turn succeeds: one warning, no error.
const sub = await runSidecar('sub', { turns: [{ items: [collab], events: [subError] }] })
const subOk = sub.warns.length === 1 && sub.warns[0] === '⚠ Codex sub-agent (gpt-x): sub boom' &&
  sub.errors.length === 0 && sub.results.length === 1 && sub.results[0].subtype === 'success' &&
  brokerStatus(sub) === 'done'

// 2. A sub-agent's error, then the main turn fails: the main turn's error is
//    the one reported, exactly once.
const both = await runSidecar('both', { turns: [{ events: [subError], status: 'failed', error: { message: 'main boom' } }] })
const bothOk = both.errors.length === 1 && both.errors[0] === 'main boom' &&
  both.warns.some((w) => /sub-agent/.test(w) && w.includes('sub boom')) &&
  both.results.length === 1 && both.results[0].is_error === true && brokerStatus(both) === 'failed'

// 3. The main thread's own error: unchanged, one `_puppeteer_error`.
const mainErr = { message: 'main err' }
const own = await runSidecar('main', { turns: [{ errors: [{ error: mainErr, willRetry: false }], status: 'failed', error: mainErr }] })
const ownOk = own.errors.length === 1 && own.errors[0] === 'main err' &&
  !own.warns.some((w) => /sub-agent/.test(w)) && brokerStatus(own) === 'failed'

const pass = !!(textOk && subOk && bothOk && ownOk)
console.log(JSON.stringify({
  textOk, subOk, bothOk, ownOk,
  text: [named, unnamed],
  warns: [sub, both, own].map((r) => r.warns),
  errors: [sub, both, own].map((r) => r.errors),
  pass,
}))
process.exit(pass ? 0 : 1)
