// The <current_state> block on Codex turns: Rust puts this moment's block on
// each `prompt` line as `state` (runs::codex_turn_state) and the sidecar puts
// it before that turn's input, outermost, before the one-time seeds. Every turn
// gets its own; a slash call, a steer, a tool-less session and a line without
// `state` get none.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const S1 = '<current_state>\nToday: Friday, 2026-12-04\nBranch: main, no upstream\nWorking tree: clean\n</current_state>'
const S2 = '<current_state>\nToday: Friday, 2026-12-04\nBranch: feature, no upstream\nModified (1):\n  a.rs\n</current_state>'

const baseEnv = { ...process.env }
for (const k of Object.keys(baseEnv)) if (k.startsWith('PUPPETEER_')) delete baseEnv[k]

// Every sidecar runs in a process group of its own and the group is killed at
// the end, fixture included: a red or hung run leaves nothing behind.
const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

const readLines = (path) => existsSync(path)
  ? readFileSync(path, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((e) => e.method)
  : []

// `slash`: the app-server fixture in items mode (it plays thread/compact/start);
// otherwise the framing fixture. `upfront` lines go in before the sidecar is
// ready (its prompt queue), the others once it is. Ends when `done` holds.
function run(name, { env = {}, upfront = [], afterReady = [], slash = false, done, onMessage }) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-state-${name}-`))
  const log = join(work, 'rpc.ndjson')
  const fixtureEnv = slash
    ? { PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'), PUPPETEER_FIXTURE_ITEMS: '[]', PUPPETEER_FIXTURE_LOG: log }
    : { PUPPETEER_CODEX_PATH: join(here, 'test-fixture-framing.mjs'), PUPPETEER_FRAMING_RPC_OUT: log }
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: true,
      env: { ...baseEnv, PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_CODEX_KEEP_OPEN: '1', ...fixtureEnv, ...env },
    })
    groups.add(child.pid)
    const out = []
    let buf = ''
    const send = (cmd) => { try { child.stdin.write(JSON.stringify(cmd) + '\n') } catch {} }
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        out.push(msg)
        if (msg.type === '_puppeteer_ready') for (const c of afterReady) send(c)
        onMessage?.(msg, send)
      }
    })
    child.stderr.on('data', () => {})
    for (const c of upfront) send(c)
    const started = Date.now()
    const finish = () => {
      clearInterval(poll)
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      resolve({ out, requests: readLines(log) })
    }
    const poll = setInterval(() => {
      if (done({ out, requests: readLines(log) }) || Date.now() - started > 6_000) finish()
    }, 50)
  })
}

const calls = (r, method) => r.requests.filter((e) => e.method === method)
const turnTexts = (r) => calls(r, 'turn/start').map((e) => e.params.input?.[0]?.text)
const turns = (n) => (r) => calls(r, 'turn/start').length >= n
const prompt = (text, extra = {}) => ({ type: 'prompt', text, ...extra })

const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

await check('A a prompt with state starts its turn with the block', async () => {
  const image = { media_type: 'image/png', data: 'AAAA' }
  const r = await run('a', { afterReady: [prompt('hello', { images: [image], state: S1 })], done: turns(1) })
  const input = calls(r, 'turn/start')[0]?.params.input
  assert.equal(input?.[0]?.text, `${S1}\n\nhello`)
  assert.ok(input[0].text.startsWith('<current_state>'))
  assert.equal(input[1]?.url, 'data:image/png;base64,AAAA')
})

await check('B on a resumed thread the block goes before the seeds', async () => {
  const frame = '<session-framing>\nF\n</session-framing>'
  const style = '<session-framing>\nS\n</session-framing>'
  const r = await run('b', {
    env: { PUPPETEER_RESUME_SESSION: 'thr-old', PUPPETEER_CODEX_SEED_FRAMING: frame, PUPPETEER_CODEX_SEED_STYLE: style },
    upfront: [prompt('first', { state: S1 })],
    done: turns(1),
  })
  assert.equal(turnTexts(r)[0], `${S1}\n\n${frame}\n\n${style}\n\nfirst`)
})

await check('C every turn gets its own block', async () => {
  const r = await run('c', {
    env: { PUPPETEER_FIXTURE_COMPLETE_MS: '100' },
    upfront: [prompt('one', { state: S1 }), prompt('two', { state: S2 })],
    done: turns(2),
  })
  assert.deepEqual(turnTexts(r), [`${S1}\n\none`, `${S2}\n\ntwo`])
})

await check('D /compact sends no block', async () => {
  const T = 'fixture-thread'
  const turnStarted = { method: 'turn/started', params: { threadId: T, turn: { id: 'fixture-turn' } } }
  const r = await run('d', {
    slash: true,
    env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': [turnStarted] }) },
    afterReady: [prompt('/compact', { state: S1 })],
    done: (r) => r.out.some((m) => m.type === 'result'),
  })
  const compact = calls(r, 'thread/compact/start')
  assert.equal(compact.length, 1)
  assert.deepEqual(compact[0].params, { threadId: T })
  assert.equal(calls(r, 'turn/start').length, 0)
  assert.ok(!r.requests.some((e) => JSON.stringify(e.params ?? null).includes('current_state')), 'a request carried the block')
})

await check('E a steer sends no block', async () => {
  const r = await run('e', {
    upfront: [prompt('go', { state: S1 }), { type: 'steer', text: 'more', state: S2 }],
    done: (r) => calls(r, 'turn/steer').length >= 1,
  })
  assert.equal(turnTexts(r)[0], `${S1}\n\ngo`)
  assert.equal(calls(r, 'turn/steer')[0].params.input[0].text, 'more')
})

await check('F a tool-less session sends no block', async () => {
  const r = await run('f', { env: { PUPPETEER_CODEX_NO_TOOLS: '1' }, upfront: [prompt('translate me', { state: S1 })], done: turns(1) })
  assert.equal(turnTexts(r)[0], 'translate me')
})

await check('G a prompt without state is unchanged', async () => {
  const r = await run('g', { upfront: [prompt('plain')], done: turns(1) })
  assert.equal(turnTexts(r)[0], 'plain')
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
