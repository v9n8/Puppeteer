// Unit tests for lib/subagentGroups.ts (a subagent's entries shown inside the
// Agent card that started it) and how lib/turnActivity folds around them.
// Run: node --test src/lib/__tests__/subagentGroups.test.mjs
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
const {
  latestSubagentTool, subagentFlags, subagentGroups, subagentStepCount, subagentStepDetail, subagentStepLine,
} = await import('../subagentGroups.ts')
const { subagentFindHits, turnActivity } = await import('../turnActivity.ts')
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const user = (text) => ({ kind: 'user', text })
const text = (t, extra = {}) => ({ kind: 'text', text: t, ...extra })
const tool = (id, name, input = {}, extra = {}) => ({ kind: 'tool', id, name, input, result: { content: 'ok', is_error: false }, ...extra })
const sub = (parent) => ({ sub: true, parent })
const result = () => ({ kind: 'result', text: '', is_error: false })

// A turn: the main agent calls an Agent, whose subagent runs three tools, then answers.
const agentTurn = () => [
  user('find the bug'),
  tool('a1', 'Agent', { description: 'look around', prompt: 'look at a.ts' }),
  tool('r1', 'Read', { file_path: '/a.ts' }, sub('a1')),
  tool('g1', 'Grep', { pattern: 'bug' }, sub('a1')),
  tool('b1', 'Bash', { command: 'make test\nmore' }, sub('a1')),
  text('The bug is in a.ts.'),
  result(),
]

/** The entries the main list renders: neither grouped into a card nor folded. */
const topLevel = (entries) => {
  const g = subagentGroups(entries).grouped
  return entries.map((_, i) => i).filter((i) => !g.has(i))
}

test('one Agent with three subagent tools: one group of three, the main list keeps the card', () => {
  const entries = agentTurn()
  const { childrenOf, grouped } = subagentGroups(entries)
  assert.deepEqual([...childrenOf], [[1, [2, 3, 4]]])
  assert.deepEqual([...grouped], [2, 3, 4])
  assert.deepEqual(topLevel(entries), [0, 1, 5, 6], 'only the Agent card of the subagent work is left')
  assert.equal(subagentStepCount(entries, childrenOf.get(1)), 3)
})

test('an Agent whose subagent wrote nothing gets no group', () => {
  const entries = [user('q'), tool('a1', 'Agent'), text('done')]
  assert.equal(subagentGroups(entries).childrenOf.size, 0)
})

test('an old log (sub entries without parent) is left as it was', () => {
  const entries = agentTurn().map(({ parent, ...e }) => e)
  const { childrenOf, grouped } = subagentGroups(entries)
  assert.equal(childrenOf.size, 0)
  assert.equal(grouped.size, 0)
  assert.deepEqual(turnActivity(entries, false).blocks[0].members, [1, 2, 3, 4], 'the subagent work folds into the block as before')
})

test('a subagent entry whose Agent call is not loaded stays in the list', () => {
  const entries = agentTurn().slice(2)
  assert.equal(subagentGroups(entries).grouped.size, 0)
})

test('a nested subagent works into the card of the outer Agent', () => {
  const entries = [
    user('q'),
    tool('a1', 'Task'),
    tool('a2', 'Agent', {}, sub('a1')),
    tool('r1', 'Read', { file_path: '/x' }, sub('a2')),
  ]
  assert.deepEqual([...subagentGroups(entries).childrenOf], [[1, [2, 3]]])
})

test('turnActivity: grouped entries are no members; the Agent card is, and they are its nested entries', () => {
  const map = turnActivity(agentTurn(), false)
  assert.equal(map.blocks.length, 1)
  const b = map.blocks[0]
  assert.deepEqual(b.members, [1])
  assert.deepEqual(b.nested, [2, 3, 4])
  assert.equal(b.steps, 1, 'subagent steps are not counted in the turn header')
})

test('turnActivity: subagent work that lands after the turn ended (background Agent) gets no empty block', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent', { run_in_background: true }),
    text('started'),
    result(),
    { kind: 'injected', source: 'task', text: '<task-notification>…' },
    tool('r1', 'Read', { file_path: '/a' }, sub('a1')),
    text('sub done', sub('a1')),
  ]
  const blocks = turnActivity(entries, false).blocks
  assert.deepEqual(blocks.map((b) => b.members), [[1]], 'no "0 steps" block for the second engine turn')
})

test('late background work: one pointer, at the first step of its latest stretch after a prompt or result', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent', { run_in_background: true }),
    text('started'),
    result(),
    { kind: 'injected', source: 'task', text: '<task-notification>…' },
    tool('r1', 'Read', { file_path: '/a' }, sub('a1')),
    text('sub done', sub('a1')),
    user('next'),
    text('ok'),
    tool('g1', 'Grep', { pattern: 'x' }, sub('a1')),
    tool('b1', 'Bash', { command: 'ls' }, sub('a1')),
  ]
  // The stretch after the result (5) gave way to the one after the next prompt (9).
  assert.deepEqual([...subagentGroups(entries).lateAt], [[9, 1]])
})

test('late background work across three turns: still one pointer, in the latest turn', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent', { run_in_background: true }),
    result(),
    tool('r1', 'Read', { file_path: '/a' }, sub('a1')),
    user('two'),
    result(),
    tool('r2', 'Read', { file_path: '/b' }, sub('a1')),
    user('three'),
    text('ok'),
    tool('r3', 'Read', { file_path: '/c' }, sub('a1')),
    tool('r4', 'Read', { file_path: '/d' }, sub('a1')),
  ]
  assert.deepEqual([...subagentGroups(entries).lateAt], [[9, 1]])
})

test('late background work of two agents side by side: one pointer each', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent', { run_in_background: true }),
    tool('a2', 'Agent', { run_in_background: true }),
    result(),
    tool('x1', 'Read', { file_path: '/a' }, sub('a1')),
    tool('y1', 'Read', { file_path: '/b' }, sub('a2')),
    user('next'),
    tool('y2', 'Grep', { pattern: 'y' }, sub('a2')),
    tool('x2', 'Grep', { pattern: 'x' }, sub('a1')),
    user('last'),
    tool('y3', 'Grep', { pattern: 'z' }, sub('a2')),
  ]
  assert.deepEqual([...subagentGroups(entries).lateAt].sort((a, b) => a[0] - b[0]), [[8, 1], [10, 2]])
})

test('late background work: none for work that arrives before the turn ends', () => {
  assert.equal(subagentGroups(agentTurn()).lateAt.size, 0)
})

test('turnActivity: subagent edits still count as files edited', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent'),
    tool('e1', 'Edit', { file_path: '/a.ts', old_string: 'a', new_string: 'b' }, sub('a1')),
    text('answer'),
  ]
  assert.equal(turnActivity(entries, false).blocks[0].filesEdited, 1)
})

test('find: a hit in a subagent step opens its block, its card and the steps that hold it', () => {
  const entries = agentTurn()
  const { childrenOf } = subagentGroups(entries)
  assert.deepEqual([...subagentFindHits(entries, childrenOf, 'bug')], [[1, [3]]])
  assert.deepEqual([...subagentFindHits(entries, childrenOf, 'nothing here')], [])
  assert.deepEqual([...subagentFindHits(entries, childrenOf, '')], [])
})

test('find: a hit beyond a step\'s one line opens that row, and the open row shows the hit', () => {
  const entries = [
    user('q'),
    tool('a1', 'Agent'),
    text('first line\nsecond\nthe needle is here', sub('a1')),
    tool('b1', 'Bash', { description: 'run the checks', command: 'make "needle"' }, { ...sub('a1'), result: { content: 'all good', is_error: false } }),
    tool('r1', 'Read', { file_path: '/other.ts' }, sub('a1')),
  ]
  const { childrenOf } = subagentGroups(entries)
  const hits = subagentFindHits(entries, childrenOf, 'needle')
  assert.deepEqual([...hits], [[1, [2, 3]]], 'only the rows holding the query open')
  for (const k of hits.get(1)) {
    assert.equal(subagentStepLine(entries[k]).includes('needle'), false, 'the hit is not on the row line')
    assert.ok(subagentStepDetail(entries[k]).includes('needle'), `row ${k} shows the hit once open`)
  }
  assert.ok(subagentStepDetail(entries[3]).includes('make "needle"'), 'input values are shown as written, not JSON-escaped')
  assert.ok(subagentStepDetail(entries[3]).includes('all good'), 'the output still shows')
})

test('latestSubagentTool names the newest tool call, step lines say what it acts on', () => {
  const entries = agentTurn()
  assert.equal(latestSubagentTool(entries, [2, 3, 4]), 'Bash')
  assert.equal(latestSubagentTool(entries, undefined), '')
  assert.equal(subagentStepLine(entries[2]), '/a.ts')
  assert.equal(subagentStepLine(entries[3]), 'bug')
  assert.equal(subagentStepLine(entries[4]), 'make test')
  assert.equal(subagentStepLine(text('first line\nsecond')), 'first line')
})

test('subagentStepCount counts tools and thinking with text, not settled empty thinking or prose', () => {
  const entries = [
    { kind: 'thinking', text: '', ...sub('a1') },
    { kind: 'thinking', text: 'hm', ...sub('a1') },
    text('prose', sub('a1')),
    tool('r1', 'Read', {}, sub('a1')),
  ]
  assert.equal(subagentStepCount(entries, [0, 1, 2, 3]), 2)
})

test('subagentFlags: parent only when the event names one', () => {
  assert.deepEqual(subagentFlags('toolu_1'), { sub: true, parent: 'toolu_1' })
  assert.deepEqual(subagentFlags(''), { sub: true })
  assert.deepEqual(subagentFlags(42), { sub: true })
})

test('streamEvents: subagent text, thinking, tool and injected entries carry the Agent call as parent', () => {
  const state = createStreamState()
  const events = [
    { type: 'user', message: { content: 'go' }, parent_tool_use_id: null },
    { type: 'assistant', message: { content: [{ type: 'tool_use', id: 'a1', name: 'Agent', input: {} }] }, parent_tool_use_id: null },
    {
      type: 'assistant',
      message: { content: [{ type: 'thinking', thinking: 'p' }, { type: 'text', text: 's' }, { type: 'tool_use', id: 'g1', name: 'Grep', input: {} }] },
      parent_tool_use_id: 'a1',
    },
    { type: 'user', message: { content: [{ type: 'text', text: 'Base directory for this skill: /x/lint' }] }, parent_tool_use_id: 'a1', isMeta: true },
  ]
  for (const e of events) applyStreamEvent(state, e)
  const subs = state.entries.filter((e) => e.sub)
  assert.deepEqual(subs.map((e) => [e.kind, e.parent]), [['thinking', 'a1'], ['text', 'a1'], ['tool', 'a1'], ['injected', 'a1']])
  const agent = state.entries.find((e) => e.kind === 'tool' && e.id === 'a1')
  assert.equal('parent' in agent, false, 'main-thread entries have no parent key')
  assert.deepEqual([...subagentGroups(state.entries).childrenOf], [[1, [2, 3, 4, 5]]])
})
