// Zen mode's rule over the run log (lib/zenEntries): which entries hide, which
// hidden ones a ⌘F query brings back, and which entry anchors the scroll when
// the mode flips. Claude entries are written by hand; Codex entries come from
// its sidecar's translated stream through lib/streamEvents.
// Run: node --test src/lib/__tests__/zenEntries.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style).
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
const { zenHides, zenHiddenSet, zenFindReveal, zenVisible, pickZenAnchor, sameIndexSet } = await import('../zenEntries.ts')
const { parseStreamLog } = await import('../streamEvents.ts')

const tool = (name, input = {}, result) => ({ kind: 'tool', id: name, name, input, ...(result ? { result } : {}) })

test('tool calls hide except the ones the reader must see or answer', () => {
  for (const n of ['Bash', 'Edit', 'Read', 'Grep', 'WebSearch', 'MCP', 'mcp__x__y']) assert.equal(zenHides(tool(n), false), true, n)
  for (const n of ['AskUserQuestion', 'ExitPlanMode', 'TodoWrite', 'TaskCreate', 'TaskUpdate', 'TaskList', 'Task', 'Agent']) {
    assert.equal(zenHides(tool(n), false), false, n)
  }
})

test('thinking, diagnostics, the init banner and skill / meta injections hide; markers stay', () => {
  for (const kind of ['thinking', 'log', 'system']) assert.equal(zenHides({ kind, text: 'x' }, false), true, kind)
  assert.equal(zenHides({ kind: 'injected', source: 'skill', text: '' }, false), true)
  assert.equal(zenHides({ kind: 'injected', source: 'system', text: '' }, false), true)
  for (const source of ['session', 'task', 'interrupt']) assert.equal(zenHides({ kind: 'injected', source, text: '' }, false), false, source)
  for (const kind of ['user', 'result', 'error', 'compact', 'command', 'worker_results', 'turn_cut', 'auto_compact', 'ide-context', 'model-fallback', 'compacting', 'retry']) {
    assert.equal(zenHides({ kind, text: 'x' }, true), false, kind)
  }
})

test('text hides only as narration of the main agent', () => {
  assert.equal(zenHides({ kind: 'text', text: 'Checking.' }, true), true)
  assert.equal(zenHides({ kind: 'text', text: 'Checking.' }, false), false)
  assert.equal(zenHides({ kind: 'text', text: 'Checking.', sub: true }, true), false)
  // A sub-agent's entries sit in its Agent card: the rule leaves them alone.
  assert.equal(zenHides({ ...tool('Bash'), sub: true }, false), false)
})

test('a Claude turn: narration and steps hide, prompt, question, plan and answer stay', () => {
  const entries = [
    { kind: 'system', model: 'opus' },
    { kind: 'user', text: 'Fix it' },
    { kind: 'thinking', text: 'Let me look' },
    { kind: 'text', text: 'Looking at the code.' },
    tool('Read', { file_path: '/w/a.ts' }, { content: 'x', is_error: false }),
    tool('Edit', { file_path: '/w/a.ts', old_string: 'a', new_string: 'b' }, { content: 'ok', is_error: false }),
    tool('AskUserQuestion', { questions: [] }),
    tool('ExitPlanMode', { plan: '# P' }),
    { kind: 'text', text: 'Done: renamed a to b.' },
    { kind: 'result', text: 'Done' },
  ]
  assert.deepEqual([...zenHiddenSet(entries, false)].sort((a, b) => a - b), [0, 2, 3, 4, 5])
})

// The Codex sidecar's turn (see streamEventsCodex.test.mjs), saved form.
const use = (id, name, input) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] } })
const res = (id, content) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] } })
const msg = (id, text, phase) => ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text }], phase } })
const codexTurn = [
  { type: 'system', subtype: 'init', session_id: 't', model: 'gpt-5', cwd: '/w', tools: ['Bash'] },
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'Look around' }] } },
  msg('c-0', 'Listing files.', 'commentary'),
  use('c1', 'Bash', { command: 'ls', description: 'ls' }), res('c1', 'a.txt\nneedle.txt\n'),
  use('e1', 'Edit', { file_path: '/w/a.txt', old_string: 'a', new_string: 'b' }), res('e1', 'ok'),
  use('r1', 'Read', { file_path: '/w/b.txt' }), res('r1', 'b'),
  use('w1', 'WebSearch', { query: 'codex' }), res('w1', 'Searched'),
  use('m1', 'MCP', { serverName: 's', toolName: 't' }), res('m1', 'done'),
  use('k1', 'Task', { subagent_type: 'spawnAgent', description: 'spawn', prompt: 'p' }), res('k1', 't2: completed'),
  use('plan-0', 'TodoWrite', { todos: [{ content: 'a', status: 'pending', activeForm: 'a' }] }), res('plan-0', 'Plan updated.'),
  use('p1', 'ExitPlanMode', { plan: '# Plan' }), res('p1', ''),
  use('q1', 'AskUserQuestion', { questions: [] }), res('q1', ''),
  msg('c-1', 'Hello', 'final_answer'),
  { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
]

test('a Codex turn gets the same rule through its translated entries', () => {
  const { entries } = parseStreamLog(codexTurn.map((e) => JSON.stringify(e)).join('\n'))
  const hidden = zenHiddenSet(entries, false)
  const shown = entries.filter((_, i) => !hidden.has(i)).map((e) => (e.kind === 'tool' ? e.name : e.kind === 'text' ? e.text : e.kind))
  assert.deepEqual(shown, ['Task', 'TodoWrite', 'ExitPlanMode', 'AskUserQuestion', 'Hello', 'result'])
})

test('find reveals hidden entries whose shown text or tool result holds the query', () => {
  const { entries } = parseStreamLog(codexTurn.map((e) => JSON.stringify(e)).join('\n'))
  const hidden = zenHiddenSet(entries, false)
  const bash = entries.findIndex((e) => e.name === 'Bash')
  // Only in the Bash output.
  assert.deepEqual([...zenFindReveal(entries, hidden, 'needle', false)], [bash])
  assert.deepEqual([...zenFindReveal(entries, hidden, 'NEEDLE', true)], [])
  assert.deepEqual([...zenFindReveal(entries, hidden, 'NEEDLE', false)], [bash])
  // Tool name and header fields count; a match in a shown entry is not a reveal.
  assert.deepEqual([...zenFindReveal(entries, hidden, '/w/b.txt', false)], [entries.findIndex((e) => e.name === 'Read')])
  assert.deepEqual([...zenFindReveal(entries, hidden, 'Hello', false)], [])
  assert.equal(zenFindReveal(entries, hidden, '', false).size, 0)
  const visible = zenVisible(hidden, new Set([bash]))
  assert.equal(visible.has(bash), false)
  assert.equal(visible.size, hidden.size - 1)
})

test('the scroll anchor is the first entry in view that stays shown', () => {
  const items = [
    { index: 0, top: -300, bottom: -10 },
    { index: 1, top: -10, bottom: 40 },
    { index: 2, top: 40, bottom: 90 },
    { index: 3, top: 90, bottom: 400 },
  ]
  assert.deepEqual(pickZenAnchor(items, 0, new Set()), { index: 1, delta: -10 })
  assert.deepEqual(pickZenAnchor(items, 0, new Set([1])), { index: 2, delta: 40 })
  assert.deepEqual(pickZenAnchor(items, 100, new Set()), { index: 3, delta: -10 })
  assert.equal(pickZenAnchor(items, 0, new Set([1, 2, 3])), null)
})

test('sameIndexSet: a new Set with the same indices is the same reveal (no find refresh)', () => {
  assert.equal(sameIndexSet(new Set([1, 4]), new Set([4, 1])), true)
  assert.equal(sameIndexSet(new Set(), new Set()), true)
  assert.equal(sameIndexSet(new Set([1]), new Set([1, 2])), false)
  assert.equal(sameIndexSet(new Set([1, 3]), new Set([1, 2])), false)
  assert.equal(sameIndexSet(new Set([1]), undefined), false)
})
