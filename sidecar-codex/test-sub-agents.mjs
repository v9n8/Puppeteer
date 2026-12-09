// Codex permission prompts name the sub-agent that asks: an approval whose
// threadId is a sub-agent thread carries agent_id (that thread) and agent_name
// (the model its collabAgentToolCall named), nested sub-agents included; the
// main thread, a missing or empty threadId carries agent_id null; an unknown
// thread carries its id and no name. A model string is cleaned before it is
// shown: no control, bidi or quote characters, at most 64 characters.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { agentLabel, createSubAgents } from './sub-agents.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-sub-agents-'))

const T = 'fixture-thread'
const turnId = 'fixture-turn'
const collab = (sender, receivers, model) => ({ id: `k-${receivers[0]}`, type: 'collabAgentToolCall', tool: 'spawnAgent', status: 'inProgress', senderThreadId: sender, receiverThreadIds: receivers, prompt: 'Help', model, reasoningEffort: null, agentsStates: {} })
const item = (method, thread, it) => ({ method, params: { threadId: thread, turnId, item: it } })
const ask = (id, method, threadId) => {
  const params = { turnId, itemId: `c${id}`, command: 'ls', reason: 'fixture approval' }
  if (threadId !== undefined) params.threadId = threadId
  return { id, method, params }
}
const CMD = 'item/commandExecution/requestApproval'

const script = [
  item('item/started', T, collab(T, ['t2'], 'gpt-5')),
  // A nested sub-agent, spawned by t2: its item comes from a non-own thread.
  item('item/completed', 't2', collab('t2', ['t3'], 'gpt-5-mini')),
  // A later item for t2 without a model keeps the name.
  item('item/completed', T, collab(T, ['t2'], null)),
  ask(801, CMD, 't2'),
  ask(802, 'item/fileChange/requestApproval', 't3'),
  ask(803, 'execCommandApproval', 't2'),
  ask(804, 'applyPatchApproval', 't3'),
  ask(805, CMD, T),
  ask(806, CMD, undefined),
  ask(807, CMD, ''),
  ask(808, CMD, 'tX'),
  // Asked before its collabAgentToolCall was seen: unknown at the time.
  ask(809, CMD, 't4'),
  item('item/completed', T, collab(T, ['t4'], 'gpt-5')),
]

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_CODEX_KEEP_OPEN: '1',
  PUPPETEER_FIXTURE_ITEMS: JSON.stringify(script),
}
for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_FIXTURE_LOG']) delete env[k]

const asks = new Map()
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
      if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
      if (msg.type === '_puppeteer_permission_request') asks.set(Number(msg.requestId.split('-').pop()), msg)
      if (msg.type === 'result') setTimeout(() => child.stdin.end(), 200)
    }
  })
  const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 10_000)
  child.on('exit', () => { clearTimeout(timer); resolve() })
})

const failures = []
function expect(id, agentId, agentName) {
  const m = asks.get(id)
  try {
    assert.ok(m, 'no permission request')
    assert.ok('agent_id' in m, 'agent_id key absent')
    assert.equal(m.agent_id, agentId)
    if (agentId !== null) assert.equal(m.agent_name, agentName)
    console.log(`  ✓ ${id}`)
  } catch (e) {
    failures.push(id)
    console.log(`  ✗ ${id}: ${e.message}`)
  }
}
expect(801, 't2', 'gpt-5')
expect(802, 't3', 'gpt-5-mini')
expect(803, 't2', 'gpt-5')
expect(804, 't3', 'gpt-5-mini')
expect(805, null)
expect(806, null)
expect(807, null)
expect(808, 'tX', null)
expect(809, 't4', null)

// Pure: the label of a collabAgentToolCall model.
const pureCheck = (id, fn) => { try { fn() } catch (e) { console.error(`${id}: ${e.message}`); failures.push(id) } }
pureCheck('label-quotes', () => assert.equal(agentLabel('x\u201D \u00B7 main agent'), 'x \u00B7 main agent'))
pureCheck('label-control', () => {
  assert.equal(agentLabel('\u202Eevil'), 'evil')
  assert.equal(agentLabel('a\u0000b'), 'ab')
  assert.equal(agentLabel(' gpt\n\t5 '), 'gpt 5')
  assert.equal(agentLabel('"it\'s" `x`'), 'its x')
})
pureCheck('label-cap', () => {
  const label = agentLabel('m'.repeat(500))
  assert.equal([...label].length, 64)
  assert.ok(label.endsWith('\u2026'))
  assert.equal(agentLabel('m'.repeat(64)), 'm'.repeat(64))
})
pureCheck('label-empty-keeps-earlier', () => {
  assert.equal(agentLabel('"\u201C\u201D"'), null)
  assert.equal(agentLabel(42), null)
  const subs = createSubAgents()
  const note = (model) => subs.note(item('item/completed', T, collab(T, ['tq'], model)))
  note('gpt-5')
  note('"\u201C\u201D"')
  assert.equal(subs.of({ threadId: 'tq' }, T).agent_name, 'gpt-5')
  note('bad\u201D name')
  assert.equal(subs.of({ threadId: 'tq' }, T).agent_name, 'bad name')
})

if (failures.length) {
  console.log(`FAIL: ${failures.join(', ')}`)
  process.exit(1)
}
console.log('PASS: sub-agent attribution')
