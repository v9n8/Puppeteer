// Live output of a running Codex command (F-11): item/commandExecution/outputDelta
// used to be opted out at initialize, so a Codex Bash card showed nothing until
// the command ended. Now the parent thread's deltas go out as the view-only
// `_puppeteer_task_output` part Claude's Bash tail sends (keyed by the card's
// item id), at most once per 100 ms per item and capped like Claude's, and the
// whole result still comes on item/completed.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { MAX_TEXT_BYTES, createCommandOutput } from './command-output.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

// Part A — the module alone, with fake timers.
function harness(opts = {}) {
  const sent = []
  const timers = []
  const cleared = []
  const out = createCommandOutput({
    send: (m) => sent.push(m),
    setTimer: (fn) => { const t = { fn }; timers.push(t); return t },
    clearTimer: (t) => cleared.push(t),
    ...opts,
  })
  return { sent, timers, cleared, out }
}
const delta = (itemId, d, threadId = 'fixture-thread') => ({ method: 'item/commandExecution/outputDelta', params: { threadId, turnId: 't', itemId, delta: d } })

check('coalesce', () => {
  const h = harness()
  for (const d of ['a', 'b', 'c']) h.out.note(delta('c1', d), true)
  assert.equal(h.timers.length, 1)
  assert.equal(h.sent.length, 0)
  h.timers[0].fn()
  assert.deepEqual(h.sent, [{ type: '_puppeteer_task_output', task_id: 'c1', tool_use_id: 'c1', text: 'abc' }])
  // The next delta opens a new window.
  h.out.note(delta('c1', 'd'), true)
  assert.equal(h.timers.length, 2)
})

check('cap', () => {
  const h = harness({ maxBytes: 8 })
  h.out.note(delta('c1', '12345'), true)
  h.out.note(delta('c1', '6789ab'), true)
  h.timers[0].fn()
  assert.deepEqual(h.sent, [{ type: '_puppeteer_task_output', task_id: 'c1', tool_use_id: 'c1', text: '456789ab', skipped: true }])
  const u = harness({ maxBytes: 5 })
  u.out.note(delta('c2', 'ééééé'), true)
  u.timers[0].fn()
  const { text, skipped } = u.sent[0]
  assert.ok(Buffer.byteLength(text, 'utf8') <= 5, text)
  assert.ok(text.length > 0 && !text.includes('�'), text)
  assert.equal(skipped, true)
})

check('completedDrops', () => {
  const h = harness()
  h.out.note(delta('c1', 'late'), true)
  h.out.note({ method: 'item/completed', params: { threadId: 'fixture-thread', item: { id: 'c1', type: 'commandExecution' } } }, true)
  assert.deepEqual(h.cleared, [h.timers[0]])
  h.timers[0].fn()
  assert.deepEqual(h.sent, [])
})

check('ignored', () => {
  const h = harness()
  h.out.note(delta('c1', 'x', 'other-thread'), false)
  h.out.note({ method: 'item/commandExecution/outputDelta', params: { itemId: 'c1', delta: { bytes: 'x' } } }, true)
  h.out.note(delta('c1', ''), true)
  h.out.note({ method: 'item/commandExecution/outputDelta', params: { delta: 'x' } }, true)
  h.out.note({ method: 'item/fileChange/outputDelta', params: { itemId: 'c1', delta: 'x' } }, true)
  h.out.note(undefined, true)
  assert.equal(h.timers.length, 0)
  assert.deepEqual(h.sent, [])
})

check('capMatchesRust', () => {
  const rust = readFileSync(join(here, '../src-tauri/src/runs/task_output.rs'), 'utf8')
  const m = rust.match(/const MAX_TEXT_BYTES: usize = ([\d_]+);/)
  assert.ok(m, 'MAX_TEXT_BYTES not found in task_output.rs')
  assert.equal(MAX_TEXT_BYTES, Number(m[1].replaceAll('_', '')))
})

check('noPlatform', () => {
  const src = readFileSync(join(here, 'command-output.mjs'), 'utf8')
  assert.ok(!src.includes('process.platform'))
  assert.ok(!/from ['"](node:)?fs['"]/.test(src))
})

// Part B — through the sidecar and the fixture app-server.
const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-output-'))
const fixtureLog = join(work, 'fixture.log')
const T = 'fixture-thread'
const turnId = 'fixture-turn'
const note = (method, params) => ({ method, params: { threadId: T, turnId, ...params } })
const outputDelta = (itemId, d) => note('item/commandExecution/outputDelta', { itemId, delta: d })
const command = { id: 'c1', type: 'commandExecution', command: 'npm test', status: 'inProgress', aggregatedOutput: null, exitCode: null }

const script = [
  note('item/started', { item: command }),
  outputDelta('c1', 'a'), outputDelta('c1', 'b'), outputDelta('c1', 'c'),
  // A sub-agent's command is not shown here.
  { method: 'item/commandExecution/outputDelta', params: { threadId: 'other-thread', turnId: 'other', itemId: 'c9', delta: 'secret' } },
  { wait: 250 },
  outputDelta('c1', 'e'), outputDelta('c1', 'f'),
  { wait: 250 },
  // Still pending when the command ends: the whole result replaces it.
  outputDelta('c1', 'late'),
  note('item/completed', { item: { ...command, status: 'completed', aggregatedOutput: 'abcef-late\n', exitCode: 0 } }),
]

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_FIXTURE_ITEMS: JSON.stringify(script),
  PUPPETEER_FIXTURE_LOG: fixtureLog,
}
for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC']) delete env[k]

const out = []
await new Promise((resolve) => {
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
      if (msg.type === 'result') setTimeout(() => child.stdin.end(), 200)
    }
  })
  const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 15_000)
  child.on('exit', () => { clearTimeout(timer); resolve() })
})

const parts = out.filter((m) => m.type === '_puppeteer_task_output')
const indexOf = (pred) => out.findIndex(pred)
const isToolUse = (m) => m.type === 'assistant' && m.message?.content?.some((b) => b.type === 'tool_use' && b.id === 'c1')
const toolResultOf = (m) => m.type === 'user' && m.message?.content?.find?.((b) => b.type === 'tool_result' && b.tool_use_id === 'c1')

check('live', () => {
  const c1 = parts.filter((m) => m.tool_use_id === 'c1')
  assert.deepEqual(c1.map((m) => m.text), ['abc', 'ef'])
  for (const m of c1) assert.equal(m.task_id, 'c1')
})

check('order', () => {
  const card = indexOf(isToolUse)
  const firstPart = indexOf((m) => m.type === '_puppeteer_task_output' && m.tool_use_id === 'c1')
  const result = indexOf((m) => !!toolResultOf(m))
  assert.ok(card >= 0 && firstPart > card, `card ${card}, first part ${firstPart}`)
  assert.ok(result > 0, 'no tool_result for c1')
  assert.ok(!out.slice(result).some((m) => m.type === '_puppeteer_task_output' && m.tool_use_id === 'c1'), 'a live part after the result')
  assert.ok(!parts.some((m) => m.text.includes('late')))
})

check('result', () => {
  const block = out.map(toolResultOf).find(Boolean)
  assert.equal(block.content, 'abcef-late\n')
  assert.equal(block.is_error, false)
})

check('ownThreadOnly', () => {
  assert.ok(!parts.some((m) => m.tool_use_id === 'c9'))
  assert.ok(!out.some((m) => JSON.stringify(m).includes('secret')))
})

check('optOut', () => {
  const logged = readFileSync(fixtureLog, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
  const optOut = logged.find((l) => l.method === 'initialize').params.capabilities.optOutNotificationMethods
  assert.ok(!optOut.includes('item/commandExecution/outputDelta'))
  assert.ok(optOut.includes('item/fileChange/outputDelta'))
})

check('noErrors', () => assert.deepEqual(out.filter((m) => m.type === '_puppeteer_error'), []))

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
