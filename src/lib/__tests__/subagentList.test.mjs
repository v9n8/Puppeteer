// Unit tests for lib/subagentList.ts (UX-111): the rows of the agents panel's
// sub-agent section, built from the session's entries and background tasks.
// Run: node --test src/lib/__tests__/subagentList.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { subagentGroups } from '../subagentGroups.ts'
import { reportedElapsedMs, runningElapsedMs, subagentRows } from '../subagentList.ts'
import { elapsedLabel } from '../backgroundTasks.ts'

const agent = (id, input = {}, extra = {}) => ({
  kind: 'tool', id, name: 'Agent', input: { subagent_type: 'Explore', description: `do ${id}`, prompt: 'go', ...input }, ...extra,
})
const step = (id, parent, name = 'Read') => ({ kind: 'tool', id, name, input: {}, sub: true, parent, result: { content: 'x' } })
const rows = (entries, opts = {}) =>
  subagentRows(entries, subagentGroups(entries), { live: true, bgTasks: [], ...opts })
const byKey = (list) => Object.fromEntries(list.map((r) => [r.key, r]))

test('a foreground sub-agent: running while live, then done or failed', () => {
  const entries = [
    { kind: 'user', text: 'hi' },
    agent('a', {}, { task: { taskId: 't1', toolUses: 2, tokens: 1200, durationMs: 9000, summary: 'Reading the docs' } }),
    step('s1', 'a'),
    step('s2', 'a', 'Grep'),
  ]
  const [r] = rows(entries)
  assert.equal(r.key, 'a')
  assert.equal(r.card, 1)
  assert.equal(r.type, 'Explore')
  assert.equal(r.description, 'do a')
  assert.equal(r.state, 'running')
  assert.equal(r.background, false)
  assert.equal(r.steps, 2)
  assert.equal(r.toolUses, 2)
  assert.equal(r.tokens, 1200)
  assert.equal(r.durationMs, 9000)
  assert.deepEqual(r.doing, { text: 'Reading the docs', isSummary: true })

  entries[1] = { ...entries[1], result: { content: 'found' } }
  assert.equal(rows(entries)[0].state, 'done')
  assert.equal(rows(entries)[0].doing, undefined)
  entries[1] = { ...entries[1], result: { content: 'boom', is_error: true } }
  assert.equal(rows(entries)[0].state, 'error')
})

test('without a summary a running row says its latest tool', () => {
  const [r] = rows([agent('a'), step('s1', 'a', 'Grep')])
  assert.deepEqual(r.doing, { text: 'Grep', isSummary: false })
})

test('a call that never ended is stopped once the session is not live', () => {
  assert.equal(rows([agent('a')], { live: false })[0].state, 'stopped')
})

test('the task notification says how it ended', () => {
  const failed = agent('a', {}, { task: { taskId: 't1', done: true, status: 'failed' } })
  const stopped = agent('b', {}, { task: { taskId: 't2', done: true, status: 'stopped' } })
  const done = agent('c', {}, { task: { taskId: 't3', done: true, status: 'completed' } })
  const r = byKey(rows([failed, stopped, done]))
  assert.equal(r.a.state, 'error')
  assert.equal(r.b.state, 'stopped')
  assert.equal(r.c.state, 'done')
})

test('a background sub-agent keeps running after its launch result while it lives', () => {
  const launched = { content: 'Async agent launched' }
  const entries = [agent('a', { run_in_background: true }, { result: launched, task: { taskId: 't1', toolUses: 4 } })]
  const bgTasks = [{ taskId: 't1', taskType: 'local_agent', description: 'do a', subagentType: 'Explore', startedAt: 1000 }]
  const [r] = rows(entries, { bgTasks })
  assert.equal(r.state, 'running')
  assert.equal(r.background, true)
  assert.equal(r.taskId, 't1')
  assert.equal(r.startedAt, 1000)
  // Its process is gone and no notification came: not spinning forever.
  assert.equal(rows(entries, { live: false })[0].state, 'stopped')
  // The notification ends it.
  entries[0] = { ...entries[0], task: { taskId: 't1', done: true, status: 'completed' } }
  assert.equal(rows(entries, { bgTasks: [] })[0].state, 'done')
})

test('a call the CLI backgrounds by itself (no run_in_background) is a background sub-agent', () => {
  // As the CLI writes it today: no flag in the input, an async launch result, `is_backgrounded` on its start.
  const launched = { content: 'Async agent launched successfully.' }
  const entries = [agent('a', {}, { result: launched, task: { taskId: 't1', backgrounded: true, toolUses: 3 } })]
  const [r] = rows(entries)
  assert.equal(r.state, 'running', 'its launch result does not end it')
  assert.equal(r.background, true)
  entries[0] = { ...entries[0], task: { taskId: 't1', backgrounded: true, done: true, status: 'completed' } }
  assert.equal(rows(entries)[0].state, 'done')
  // A foreground call (started, not backgrounded) still ends with its result.
  const fg = [agent('b', {}, { result: { content: 'found it' }, task: { taskId: 't2', backgrounded: false } })]
  assert.equal(rows(fg)[0].state, 'done')
  assert.equal(rows(fg)[0].background, false)
})

test('a background card without progress yet finds its task by description', () => {
  const entries = [agent('a', { run_in_background: true, description: 'scan repo' }, { result: { content: 'launched' } })]
  const bgTasks = [{ taskId: 't9', taskType: 'local_agent', description: 'scan repo', subagentType: 'Explore', startedAt: 5 }]
  const list = rows(entries, { bgTasks })
  assert.equal(list.length, 1)
  assert.equal(list[0].taskId, 't9')
  assert.equal(list[0].startedAt, 5)
})

test('a live background sub-agent whose card is not loaded still gets a row; a shell does not', () => {
  const bgTasks = [
    { taskId: 't7', taskType: 'local_agent', description: 'old work', subagentType: 'implement', startedAt: 42 },
    { taskId: 'b1', taskType: 'local_bash', description: 'npm run dev', subagentType: null, startedAt: 43 },
  ]
  const list = rows([], { bgTasks })
  assert.equal(list.length, 1)
  assert.deepEqual(
    { key: list[0].key, card: list[0].card, type: list[0].type, state: list[0].state, background: list[0].background, startedAt: list[0].startedAt },
    { key: 'task:t7', card: undefined, type: 'implement', state: 'running', background: true, startedAt: 42 },
  )
})

test('a sub-agent started by a sub-agent counts in its parent row', () => {
  const entries = [agent('a'), { ...agent('inner'), sub: true, parent: 'a' }, step('s1', 'inner'), step('s2', 'a')]
  const list = rows(entries)
  assert.deepEqual(list.map((r) => r.key), ['a'])
  assert.equal(list[0].steps, 3)
})

test('running rows first, then the newest first', () => {
  const entries = [
    agent('old', {}, { result: { content: 'ok' } }),
    agent('run'),
    step('s', 'run'),
    agent('new', {}, { result: { content: 'ok' } }),
  ]
  const bgTasks = [{ taskId: 'tx', taskType: 'local_agent', description: 'x', subagentType: 'Plan' }]
  assert.deepEqual(rows(entries, { bgTasks }).map((r) => r.key), ['task:tx', 'run', 'new', 'old'])
})

test('a running foreground sub-agent counts from its call start, not its last progress', () => {
  const e = agent('a', {}, { startedAt: 1000, task: { taskId: 't1', durationMs: 9000 }, elapsedSecs: 30 })
  const [r] = rows([e])
  assert.equal(r.state, 'running')
  assert.equal(r.startedAt, 1000, 'the panel ticks from the call start')
  assert.equal(runningElapsedMs(e, 61_000), 60_000)
  assert.equal(runningElapsedMs(e, 500), 0, 'never negative')
})

test('a sub-agent silent in one long tool call: the panel shows the real time, not the frozen progress', () => {
  // From a run log: the call started at 16:46:06, its last progress said 861145 ms,
  // the heartbeat at 17:06:37 said 1230 s.
  const startedAt = 1798537566699
  const e = agent('a', {}, { startedAt, task: { taskId: 't1', durationMs: 861145 }, elapsedSecs: 1230 })
  const [r] = rows([e])
  assert.equal(elapsedLabel(r.startedAt, startedAt + 1_231_000), '20m 31s')
})

test('without a call start a running row shows the larger of its progress time and its heartbeat', () => {
  const heartbeatAhead = agent('a', {}, { task: { taskId: 't1', durationMs: 861145 }, elapsedSecs: 1230 })
  const [r] = rows([heartbeatAhead])
  assert.equal(r.startedAt, undefined)
  assert.equal(r.durationMs, 1_230_000)
  const progressAhead = agent('b', {}, { task: { taskId: 't2', durationMs: 900_000 }, elapsedSecs: 60 })
  assert.equal(rows([progressAhead])[0].durationMs, 900_000)
  assert.equal(reportedElapsedMs(agent('c')), undefined, 'nothing reported: no time')
  assert.equal(runningElapsedMs(heartbeatAhead, 5), 1_230_000, 'no call start: the reported time')
})

test('a finished foreground sub-agent keeps its final time', () => {
  const extra = { startedAt: 1000, task: { taskId: 't1', durationMs: 9000 }, elapsedSecs: 600 }
  const done = agent('a', {}, { ...extra, result: { content: 'ok' } })
  const failed = agent('b', {}, { ...extra, result: { content: 'boom', is_error: true } })
  const r = byKey(rows([done, failed]))
  const [stopped] = rows([agent('c', {}, extra)], { live: false })
  for (const row of [r.a, r.b, stopped]) {
    assert.notEqual(row.state, 'running')
    assert.equal(row.startedAt, undefined)
    assert.equal(row.durationMs, 9000)
  }
})

test('a background sub-agent keeps its task clock and reported time', () => {
  const bgTasks = [{ taskId: 't1', taskType: 'local_agent', description: 'do a', subagentType: 'Explore', startedAt: 42 }]
  const extra = { startedAt: 1000, task: { taskId: 't1', durationMs: 9000 }, elapsedSecs: 600 }
  const asked = agent('a', { run_in_background: true }, extra)
  const [r] = rows([asked], { bgTasks })
  assert.equal(r.startedAt, 42)
  assert.equal(r.durationMs, 9000)
  const chosen = agent('b', {}, { ...extra, task: { taskId: 't1', durationMs: 9000, backgrounded: true } })
  const [c] = rows([chosen], { bgTasks })
  assert.equal(c.background, true)
  assert.equal(c.startedAt, 42)
  assert.equal(c.durationMs, 9000)
})
