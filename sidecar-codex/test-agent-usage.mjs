// Codex sub-agent usage (QO-AC100): each thread other than the session's keeps
// its latest `total`, sent as `_puppeteer_agent_usage` when that thread's turn
// completes (none without a total); its turn/started and usage updates leave
// the main turn's `result.usage` at its own thread's figure.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { createAgentUsage } from './agent-usage.mjs'

const here = dirname(fileURLToPath(import.meta.url))

// A codex TokenUsageBreakdown (inputTokens includes the cached part).
const bd = (input, cached, output) => ({ totalTokens: input + output, inputTokens: input, cachedInputTokens: cached, outputTokens: output, reasoningOutputTokens: 0 })
// The Claude-shaped usage the sidecar should report.
const usage = (input, cached, output) => ({ input_tokens: input, output_tokens: output, cache_creation_input_tokens: 0, cache_read_input_tokens: cached })

const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

check('noteFlush', () => {
  const sent = []
  const agents = createAgentUsage((type, extra) => sent.push({ type, ...extra }))
  agents.note('t2', { total: bd(1000, 200, 50), last: bd(1000, 200, 50) })
  agents.note('t2', { total: bd(3000, 1000, 90), last: bd(2000, 800, 40) })
  // Only `last`, or no thread: nothing kept.
  agents.note('t3', { last: bd(500, 0, 10) })
  agents.note(null, { total: bd(9000, 0, 9) })
  agents.flush('t2')
  agents.flush('t3')
  agents.flush('t4')
  // Cumulative: the same total again after a later turn of the thread.
  agents.flush('t2')
  assert.deepEqual(sent, [
    { type: '_puppeteer_agent_usage', thread: 't2', usage: usage(2000, 1000, 90) },
    { type: '_puppeteer_agent_usage', thread: 't2', usage: usage(2000, 1000, 90) },
  ])
})

// Through the app-server fixture: a turn of the session's thread during which
// sub-agent t2 starts a turn, reports usage and completes; t3 completes with
// no total.
const T = 'fixture-thread'
const own = (total, last) => ({ method: 'thread/tokenUsage/updated', params: { threadId: T, turnId: 'fixture-turn', tokenUsage: { total, last } } })
const script = [
  own(bd(1000, 0, 100), bd(1000, 0, 100)),
  { method: 'turn/started', params: { threadId: 't2', turn: { id: 'sub-turn' } } },
  { method: 'thread/tokenUsage/updated', params: { threadId: 't2', turnId: 'sub-turn', tokenUsage: { total: bd(5000, 1000, 300), last: bd(5000, 1000, 300) } } },
  { method: 'thread/tokenUsage/updated', params: { threadId: 't3', turnId: 'other', tokenUsage: { last: bd(700, 0, 7) } } },
  own(bd(3000, 1500, 250), bd(2000, 1500, 150)),
  { method: 'turn/completed', params: { threadId: 't2', turn: { id: 'sub-turn', status: 'completed' } } },
  { method: 'turn/completed', params: { threadId: 't3', turn: { id: 'other', status: 'completed' } } },
]

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_FIXTURE_ITEMS: JSON.stringify(script),
}
for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_FIXTURE_LOG']) delete env[k]

const out = []
const code = await new Promise((resolve) => {
  const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-agent-usage-'))
  const child = spawn('node', [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'pipe'], env })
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
  child.on('exit', (c) => { clearTimeout(timer); resolve(c) })
})

check('agentLine', () => assert.deepEqual(out.filter((m) => m.type === '_puppeteer_agent_usage'),
  [{ type: '_puppeteer_agent_usage', thread: 't2', usage: usage(4000, 1000, 300) }]))

check('mainUsage', () => {
  const results = out.filter((m) => m.type === 'result')
  assert.equal(results.length, 1)
  assert.deepEqual(results[0].usage, usage(1500, 1500, 250))
})

check('exit', () => assert.equal(code, 0))

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
