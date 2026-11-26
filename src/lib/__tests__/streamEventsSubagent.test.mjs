// Unit tests for subagent messages in lib/streamEvents.ts: a subagent's
// entries carry `sub: true`, and its own prompt is not a user turn.
// Run: node --test src/lib/__tests__/streamEventsSubagent.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const assistant = (content, parent = null) => ({ type: 'assistant', message: { content }, parent_tool_use_id: parent })
const userMsg = (content, parent = null, extra = {}) => ({ type: 'user', message: { content }, parent_tool_use_id: parent, ...extra })
const toolUse = (id, name, input = {}) => ({ type: 'tool_use', id, name, input })
const toolResult = (id, content) => ({ type: 'tool_result', tool_use_id: id, content })

function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

// user → Agent → the subagent's prompt → its tool → results → answer.
const agentTurn = (subPrompt) => [
  userMsg('find the bug'),
  assistant([toolUse('agent1', 'Agent', { prompt: 'look at a.ts' })]),
  userMsg(subPrompt, 'agent1'),
  assistant([toolUse('read1', 'Read', { file_path: '/a.ts' })], 'agent1'),
  userMsg([toolResult('read1', 'file body')], 'agent1'),
  userMsg([toolResult('agent1', 'found it')]),
  assistant([{ type: 'text', text: 'The bug is in a.ts.' }]),
  { type: 'result', result: 'The bug is in a.ts.', is_error: false },
]

test('a subagent prompt sent as a string is not a user turn', () => {
  const users = run(agentTurn('look at a.ts')).filter((e) => e.kind === 'user')
  assert.deepEqual(users.map((e) => e.text), ['find the bug'])
})

test('a subagent prompt sent as text blocks is not a user turn', () => {
  const users = run(agentTurn([{ type: 'text', text: 'look at a.ts' }])).filter((e) => e.kind === 'user')
  assert.deepEqual(users.map((e) => e.text), ['find the bug'])
})

test('subagent text, thinking and tool entries carry sub: true; main-thread ones have no sub key', () => {
  const entries = run([
    userMsg('go'),
    assistant([{ type: 'thinking', thinking: 'plan' }, toolUse('agent1', 'Agent')]),
    assistant([{ type: 'thinking', thinking: 'sub plan' }, { type: 'text', text: 'sub says' }, toolUse('g1', 'Grep')], 'agent1'),
    assistant([{ type: 'text', text: 'done' }]),
  ])
  const sub = entries.filter((e) => e.sub === true).map((e) => e.kind)
  assert.deepEqual(sub, ['thinking', 'text', 'tool'])
  for (const e of entries.filter((x) => ['text', 'thinking', 'tool'].includes(x.kind) && !x.sub)) {
    assert.equal('sub' in e, false, `${e.kind} of the main thread has no sub key`)
  }
})

test('a tool the subagent called still gets its tool_result', () => {
  const entries = run(agentTurn('look at a.ts'))
  const read = entries.find((e) => e.kind === 'tool' && e.id === 'read1')
  assert.equal(read.sub, true)
  assert.deepEqual(read.result, { content: 'file body', is_error: false })
  const agent = entries.find((e) => e.kind === 'tool' && e.id === 'agent1')
  assert.equal('sub' in agent, false)
  assert.deepEqual(agent.result, { content: 'found it', is_error: false })
})

test('an injected message sent to a subagent stays injected and carries sub: true', () => {
  const body = 'Base directory for this skill: /x/skills/lint\n\nRun the linter.'
  const entries = run([userMsg('go'), userMsg([{ type: 'text', text: body }], 'agent1', { isMeta: true })])
  const injected = entries.find((e) => e.kind === 'injected')
  assert.equal(injected.source, 'skill')
  assert.equal(injected.sub, true)
  const main = run([userMsg('go'), userMsg([{ type: 'text', text: body }], null, { isMeta: true })])
  assert.equal('sub' in main.find((e) => e.kind === 'injected'), false)
})
