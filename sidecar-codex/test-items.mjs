// Codex streaming and items (AC-15): text and reasoning-summary deltas go out
// as Claude-shaped `stream_event`s, every item type becomes the Claude-shaped
// message the frontend renders (tool calls from item/started when their input
// is known), a plan update becomes TodoWrite, a compaction its boundary (once),
// a reconnect an api_retry status, and serverRequest/resolved withdraws the
// open prompt without answering it. The unused deltas are opted out at
// initialize.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-items-'))
const fixtureLog = join(work, 'fixture.log')

const T = 'fixture-thread'
const turnId = 'fixture-turn'
const note = (method, params) => ({ method, params: { threadId: T, turnId, ...params } })
const started = (item) => note('item/started', { item })
const completed = (item) => note('item/completed', { item })

const command = { id: 'c1', type: 'commandExecution', command: 'ls', commandActions: [{ type: 'listFiles', name: 'ls' }], status: 'inProgress', aggregatedOutput: null, exitCode: null }
const mcpCall = { id: 'm1', type: 'mcpToolCall', server: 'puppeteer', tool: 'session_spawn', status: 'inProgress', arguments: { title: 'worker' }, result: null, error: null }
const activity = { id: 'v1', type: 'subAgentActivity', kind: 'started', agentThreadId: 't3', agentPath: 'implement_rework_login', model: 'gpt-6', reasoningEffort: 'medium' }
const collab = { id: 'k1', type: 'collabAgentToolCall', tool: 'spawnAgent', status: 'inProgress', senderThreadId: T, receiverThreadIds: ['t2'], prompt: 'Check the tests', model: 'gpt-5', reasoningEffort: null, agentsStates: {} }

const script = [
  // Reasoning: summary deltas in two parts, the complete item without text.
  started({ id: 'r1', type: 'reasoning', summary: [], content: [] }),
  note('item/reasoning/summaryTextDelta', { itemId: 'r1', delta: 'Look', summaryIndex: 0 }),
  note('item/reasoning/summaryTextDelta', { itemId: 'r1', delta: ' around', summaryIndex: 0 }),
  note('item/reasoning/summaryTextDelta', { itemId: 'r1', delta: 'Then act', summaryIndex: 1 }),
  completed({ id: 'r1', type: 'reasoning', summary: [], content: [] }),
  // Commentary between steps: Codex names its phase.
  completed({ id: 'a0', type: 'agentMessage', text: 'Listing the files.', phase: 'commentary', memoryCitation: null }),
  // A command: its card from item/started, its result on item/completed.
  started(command),
  completed({ ...command, status: 'completed', aggregatedOutput: 'a.txt\n', exitCode: 0 }),
  // The conductor's own MCP tool, started then done.
  started(mcpCall),
  completed({ ...mcpCall, status: 'completed', result: { content: [{ type: 'text', text: 'spawned' }], structuredContent: null, _meta: null } }),
  // An MCP call seen only when it failed; a server name with a space.
  completed({ id: 'm2', type: 'mcpToolCall', server: 'my server', tool: 'fetch', status: 'failed', arguments: {}, result: null, error: { message: 'boom' } }),
  // A sub-agent.
  started(collab),
  completed({ ...collab, status: 'completed', agentsStates: { t2: { status: 'completed', message: 'All green' } } }),
  // A multi-agent v2 spawn: started and completed back to back; an
  // interaction with it makes no card.
  started(activity),
  completed(activity),
  completed({ ...activity, id: 'v2', kind: 'interacted', model: null, reasoningEffort: null }),
  // Spawns made by the sub-agent's own thread: a v1 call and a v2
  // activity on its notification, a v1 call whose sender is not the session.
  { method: 'item/completed', params: { threadId: 't2', turnId: 'other', item: { ...collab, id: 'k8', senderThreadId: 't2', receiverThreadIds: ['t4'], status: 'completed' } } },
  { method: 'item/completed', params: { threadId: 't2', turnId: 'other', item: { ...activity, id: 'v8', agentThreadId: 't5' } } },
  completed({ ...collab, id: 'k9', senderThreadId: 't2', receiverThreadIds: ['t6'], status: 'completed' }),
  // The same from its start: the card goes out at item/started.
  started({ ...collab, id: 'k7', senderThreadId: 't2', receiverThreadIds: ['t7'] }),
  completed({ ...collab, id: 'k7', senderThreadId: 't2', receiverThreadIds: ['t7'], status: 'completed' }),
  // A web search names its query only once done.
  started({ id: 'w1', type: 'webSearch', query: '', action: null }),
  completed({ id: 'w1', type: 'webSearch', query: 'codex app-server', action: { type: 'search', query: 'codex app-server', queries: null } }),
  note('turn/plan/updated', { explanation: null, plan: [{ step: 'Read the code', status: 'completed' }, { step: 'Write the test', status: 'inProgress' }, { step: 'Ship', status: 'pending' }] }),
  completed({ id: 'p1', type: 'plan', text: '# Plan\n1. Do it' }),
  // A compaction, reported by both its item and the deprecated notification.
  note('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 112660 } } }),
  started({ id: 'x1', type: 'contextCompaction' }),
  note('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 0 } } }),
  completed({ id: 'x1', type: 'contextCompaction' }),
  note('thread/compacted', {}),
  completed({ id: 'i1', type: 'imageView', path: '/tmp/shot.png' }),
  completed({ id: 'd1', type: 'dynamicToolCall', namespace: null, tool: 'lookup', arguments: { q: 1 }, status: 'completed', contentItems: [{ type: 'inputText', text: 'hit' }], success: true, durationMs: 3 }),
  // An approval codex withdraws before anyone answered it.
  { id: 93, method: 'item/commandExecution/requestApproval', params: { threadId: T, turnId, itemId: 'c2', command: 'rm -rf build', reason: 'fixture approval' } },
  { method: 'serverRequest/resolved', params: { threadId: T, requestId: 93 } },
  // A reconnect codex retries on its own.
  note('error', { error: { message: 'Reconnecting... 1/5', codexErrorInfo: { responseStreamDisconnected: { httpStatusCode: 502 } }, additionalDetails: null }, willRetry: true }),
  // The answer streams, then arrives whole.
  started({ id: 'a1', type: 'agentMessage', text: '', phase: null, memoryCitation: null }),
  note('item/agentMessage/delta', { itemId: 'a1', delta: 'Hel' }),
  note('item/agentMessage/delta', { itemId: 'a1', delta: 'lo' }),
  // A sub-agent's delta (another thread) is not streamed here.
  { method: 'item/agentMessage/delta', params: { threadId: 't2', turnId: 'other', itemId: 'a9', delta: 'nope' } },
  completed({ id: 'a1', type: 'agentMessage', text: 'Hello', phase: null, memoryCitation: null }),
  completed({ id: 'a2', type: 'agentMessage', text: 'Done.', phase: 'final_answer', memoryCitation: null }),
  // A sub-agent's message after the answer is shown, but is not the turn's reply.
  { method: 'item/completed', params: { threadId: 't2', turnId: 'other', item: { id: 'a9', type: 'agentMessage', text: 'Verification: FAIL', phase: 'final_answer' } } },
  // Never shown.
  completed({ id: 'u1', type: 'userMessage', content: [] }),
  completed({ id: 'g1', type: 'imageGeneration', status: 'completed', revisedPrompt: null, result: '' }),
]

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_CODEX_KEEP_OPEN: '1',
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
      // A late answer to the withdrawn prompt must go nowhere.
      if (msg.type === '_puppeteer_permission_cancelled') {
        child.stdin.write(JSON.stringify({ type: 'permission_response', requestId: msg.requestId, decision: 'allow' }) + '\n')
      }
      if (msg.type === 'result') setTimeout(() => child.stdin.end(), 200)
    }
  })
  const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 10_000)
  child.on('exit', () => { clearTimeout(timer); resolve() })
})

// One line per message the frontend acts on, in arrival order.
function trace(m) {
  switch (m.type) {
    case 'stream_event': {
      const ev = m.event
      if (ev.type === 'content_block_start') return `start ${ev.content_block.type}`
      return `delta ${ev.delta.type} ${JSON.stringify(ev.delta.text ?? ev.delta.thinking)}`
    }
    case 'assistant':
      return m.message.content.map((b) => b.type === 'tool_use' ? `use ${b.name} ${b.id}` : `${b.type} ${JSON.stringify(b.text ?? b.thinking)}`).join(' | ')
    case 'user':
      return m.message.content.map((b) => `result ${b.tool_use_id}${b.is_error ? ' error' : ''}`).join(' | ')
    case 'system':
      return m.subtype === 'init' ? null : `system ${m.subtype}${m.status ? ` ${m.status}` : ''}`
    case 'result':
      return 'result'
    case '_puppeteer_permission_request':
      return 'permission request'
    case '_puppeteer_permission_cancelled':
      return 'permission cancelled'
    default:
      return null
  }
}
const lines = out.map(trace).filter(Boolean)
const planId = out.find((m) => m.type === 'assistant' && m.message.content[0]?.name === 'TodoWrite')?.message.content[0].id

const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

check('contextOrder', () => assert.deepEqual(out.filter((m) => m.streamId || m.subtype === 'compact_boundary')
  .map((m) => [m.seq, m.phase ?? m.subtype, m.totalTokens]),
  [[1, 'scope', null], [2, 'sample', 112660], [3, 'compact_boundary', undefined]]))

check('order', () => assert.deepEqual(lines, [
  'start thinking',
  'delta thinking_delta "Look"',
  'delta thinking_delta " around"',
  'delta thinking_delta "\\nThen act"',
  'thinking "Look around\\nThen act"',
  'text "Listing the files."',
  'use Bash c1',
  'result c1',
  'use mcp__puppeteer__session_spawn m1',
  'result m1',
  'use mcp__my_server__fetch m2',
  'result m2 error',
  'use Task k1',
  'result k1',
  'use Task v1',
  'result v1',
  'use Task k8',
  'result k8',
  'use Task v8',
  'result v8',
  'use Task k9',
  'result k9',
  'use Task k7',
  'result k7',
  'use WebSearch w1',
  'result w1',
  `use TodoWrite ${planId}`,
  `result ${planId}`,
  'use ExitPlanMode p1',
  'result p1',
  'system status compacting',
  'system compact_boundary',
  'use Read i1',
  'result i1',
  'use lookup d1',
  'result d1',
  'permission request',
  'permission cancelled',
  'system api_retry',
  'start text',
  'delta text_delta "Hel"',
  'delta text_delta "lo"',
  'text "Hello"',
  'text "Done."',
  'text "Verification: FAIL"',
  'result',
]))

// The same shape as the Claude sidecar's partial messages.
check('streamShape', () => {
  const events = out.filter((m) => m.type === 'stream_event' && (m.event.delta?.type === 'text_delta' || m.event.content_block?.type === 'text'))
  assert.deepEqual(events[0], { type: 'stream_event', event: { type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } }, parent_tool_use_id: null })
  assert.deepEqual(events[1], { type: 'stream_event', event: { type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'Hel' } }, parent_tool_use_id: null })
})

const use = (id) => out.find((m) => m.type === 'assistant' && m.message.content[0]?.id === id)?.message.content[0]
const result = (id) => out.find((m) => m.type === 'user' && m.message.content[0]?.tool_use_id === id)?.message.content[0]

check('toolInputs', () => {
  assert.deepEqual(use('c1').input, { command: 'ls', description: 'ls' })
  assert.deepEqual(use('m1').input, { title: 'worker' })
  assert.deepEqual(use('k1').input, { subagent_type: 'spawnAgent', description: 'spawnAgent · gpt-5 · t2', prompt: 'Check the tests', model: 'gpt-5' })
  assert.deepEqual(use('w1').input, { query: 'codex app-server' })
  assert.deepEqual(use(planId).input, { todos: [
    { content: 'Read the code', status: 'completed', activeForm: 'Read the code' },
    { content: 'Write the test', status: 'in_progress', activeForm: 'Write the test' },
    { content: 'Ship', status: 'pending', activeForm: 'Ship' },
  ] })
  assert.deepEqual(use('p1').input, { plan: '# Plan\n1. Do it' })
  assert.deepEqual(use('i1').input, { file_path: '/tmp/shot.png' })
})

check('toolResults', () => {
  assert.equal(result('c1').content, 'a.txt\n')
  assert.deepEqual(result('m1').content, [{ type: 'text', text: 'spawned' }])
  assert.equal(result('m2').content, 'boom')
  assert.equal(result('k1').content, 't2: completed — All green')
  // A spawn's result says what the new agent runs on, for the routing recorder.
  assert.deepEqual(out.find((m) => m.type === 'user' && m.message.content[0]?.tool_use_id === 'k1').tool_use_result, { status: 'completed', resolvedModel: 'gpt-5', thread: 't2' })
  // A v2 spawn's card names its task; its result what it runs on.
  assert.deepEqual(use('v1').input, { subagent_type: 'spawnAgent', description: 'spawnAgent · gpt-6 · implement_rework_login', agent_path: 'implement_rework_login', runtime: 'v2' })
  assert.equal(result('v1').content, '')
  assert.deepEqual(out.find((m) => m.type === 'user' && m.message.content[0]?.tool_use_id === 'v1').tool_use_result, { status: 'completed', resolvedModel: 'gpt-6', effort: 'medium', thread: 't3' })
  assert.equal(use('v2'), undefined)
  // A sub-agent's spawn keeps its card, marked for the recorder to skip.
  assert.deepEqual(use('k8').input, { ...use('k1').input, description: 'spawnAgent · gpt-5 · t4', nested: true })
  assert.equal(use('v8').input.nested, true)
  assert.equal(use('k9').input.nested, true)
  assert.equal(use('k7').input.nested, true)
  assert.equal('nested' in use('k1').input || 'nested' in use('v1').input, false)
  assert.equal(result('w1').content, 'Searched the web for "codex app-server"')
  assert.equal(result('d1').content, 'hit')
})

// Every line another thread's item makes is marked, so the app does not count
// it as the main turn's progress; the main thread's lines, spawns with a
// foreign sender among them, are not.
check('foreignLines', () => {
  const about = (m) => m.message?.content?.[0]?.id ?? m.message?.content?.[0]?.tool_use_id ?? m.message?.content?.[0]?.text
  const marked = out.filter((m) => m.type === 'assistant' || m.type === 'user')
  for (const key of ['k8', 'v8', 'Verification: FAIL']) {
    const of = marked.filter((m) => about(m) === key)
    assert.ok(of.length > 0, key)
    for (const m of of) assert.equal(m.foreign_thread, true, key)
  }
  for (const key of ['k1', 'v1', 'k7', 'k9', 'c1', 'Done.']) {
    const of = marked.filter((m) => about(m) === key)
    assert.ok(of.length > 0, key)
    for (const m of of) assert.equal('foreign_thread' in m, false, key)
  }
})

// Codex's phase goes out on the message when it has one; a null phase adds no field.
check('phase', () => {
  const message = (text) => out.find((m) => m.type === 'assistant' && m.message.content[0]?.text === text)?.message
  assert.equal(message('Listing the files.').phase, 'commentary')
  assert.equal(message('Done.').phase, 'final_answer')
  assert.equal('phase' in message('Hello'), false)
})

check('retryStatus', () => {
  const retry = out.find((m) => m.type === 'system' && m.subtype === 'api_retry')
  assert.deepEqual(retry, { type: 'system', subtype: 'api_retry', attempt: 1, max_retries: 5, retry_delay_ms: 0, error_status: 502, error: 'responseStreamDisconnected' })
  // The log line stays.
  assert.ok(out.some((m) => m.type === '_puppeteer_log' && m.text === '⚠ Codex: Reconnecting... 1/5'))
})

const logged = readFileSync(fixtureLog, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
check('permissionWithdrawn', () => {
  const request = out.find((m) => m.type === '_puppeteer_permission_request')
  const cancelled = out.find((m) => m.type === '_puppeteer_permission_cancelled')
  assert.ok(request.requestId.endsWith('-93'))
  assert.equal(cancelled.requestId, request.requestId)
  assert.equal(cancelled.text, 'Permission request for Bash was withdrawn.')
  // Never answered: not by the late "allow", not when stdin closed.
  assert.ok(!logged.some((l) => l.id === 93 && !l.method), 'codex got an answer to the withdrawn request')
})

check('optOut', () => {
  const init = logged.find((l) => l.method === 'initialize')
  const optOut = init.params.capabilities.optOutNotificationMethods
  assert.ok(optOut.includes('item/reasoning/textDelta'))
  assert.ok(optOut.includes('item/fileChange/outputDelta'))
  for (const used of ['item/agentMessage/delta', 'item/commandExecution/outputDelta', 'item/reasoning/summaryTextDelta', 'item/started', 'item/completed', 'serverRequest/resolved', 'turn/plan/updated', 'thread/compacted', 'error']) {
    assert.ok(!optOut.includes(used), `${used} is opted out`)
  }
})

// The turn's `result` carries its own thread's last reply, as Claude's SDK does.
check('turnReply', () => assert.equal(out.find((m) => m.type === 'result').result, 'Done.'))

check('noErrors', () => assert.deepEqual(out.filter((m) => m.type === '_puppeteer_error'), []))

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
