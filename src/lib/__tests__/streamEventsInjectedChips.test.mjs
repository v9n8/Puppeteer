// Unit tests for the user messages the CLI writes on its own in lib/streamEvents.ts:
// a background task's `<task-notification>` and the `[Request interrupted…]`
// marker become slim `injected` chips, not user bubbles.
// Run: node --test src/lib/__tests__/streamEventsInjectedChips.test.mjs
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
const { foldsAway, turnActivity } = await import('../turnActivity.ts')
const { turnFooters } = await import('../turnActions.ts')

const userMsg = (content) => ({ type: 'user', message: { role: 'user', content } })
const assistantText = (text) => ({ type: 'assistant', message: { content: [{ type: 'text', text }] } })
const toolUse = (id, name) => ({ type: 'assistant', message: { content: [{ type: 'tool_use', id, name, input: {} }] } })
const result = (text) => ({ type: 'result', result: text, is_error: false })

function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

const notification = (summary) =>
  '<task-notification>\n<task-id>b7np78ug9</task-id>\n<status>completed</status>\n' +
  (summary ? `<summary>${summary}</summary>\n` : '') +
  '</task-notification>'

test('a task notification becomes a task chip labelled with its summary', () => {
  const entries = run([userMsg(notification('Agent "CR full branch diff" finished'))])
  assert.equal(entries.filter((e) => e.kind === 'user').length, 0)
  assert.equal(entries.length, 1)
  assert.equal(entries[0].kind, 'injected')
  assert.equal(entries[0].source, 'task')
  assert.equal(entries[0].label, 'Agent "CR full branch diff" finished')
  assert.ok(entries[0].text.startsWith('<task-notification>'))
})

test('a task notification sent as text blocks is a task chip too', () => {
  const entries = run([userMsg([{ type: 'text', text: notification('X finished') }])])
  assert.deepEqual(entries.map((e) => [e.kind, e.source, e.label]), [['injected', 'task', 'X finished']])
})

test('a task notification without a summary has no label', () => {
  const [chip] = run([userMsg(notification(''))])
  assert.equal(chip.source, 'task')
  assert.equal(chip.label, undefined)
})

test('a long summary is cut short in the label', () => {
  const [chip] = run([userMsg(notification('a'.repeat(300)))])
  assert.ok(chip.label.length <= 120)
  assert.ok(chip.label.endsWith('…'))
})

test('an interrupt marker becomes an interrupt chip, as a string or as text blocks', () => {
  for (const content of [
    '[Request interrupted by user]',
    [{ type: 'text', text: '[Request interrupted by user]' }],
    [{ type: 'text', text: '[Request interrupted by user for tool use]' }],
  ]) {
    const entries = run([userMsg(content)])
    assert.deepEqual(entries.map((e) => [e.kind, e.source]), [['injected', 'interrupt']])
  }
})

test('an interrupt marker next to a tool result still fills the tool', () => {
  const entries = run([
    userMsg('go'),
    toolUse('t1', 'Bash'),
    userMsg([
      { type: 'tool_result', tool_use_id: 't1', content: 'stopped', is_error: true },
      { type: 'text', text: '[Request interrupted by user for tool use]' },
    ]),
  ])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'tool', 'injected'])
  assert.equal(entries[1].result.content, 'stopped')
})

test('a prompt that only mentions these markers stays a user turn', () => {
  for (const text of ['why does <task-notification> show raw?', 'I saw [Request interrupted by user] twice']) {
    const entries = run([userMsg(text)])
    assert.deepEqual(entries.map((e) => [e.kind, e.text]), [['user', text]])
  }
})

test('task and interrupt chips do not fold away', () => {
  assert.equal(foldsAway({ kind: 'injected', source: 'task' }), false)
  assert.equal(foldsAway({ kind: 'injected', source: 'interrupt' }), false)
})

test('the wake-up after a result is still its own engine turn, with no question row', () => {
  const entries = run([
    userMsg('start the build'),
    toolUse('t1', 'Bash'),
    assistantText('Started.'),
    result('Started.'),
    userMsg(notification('Build finished')),
    toolUse('t2', 'Read'),
    assistantText('Build is green.'),
    result('Build is green.'),
  ])
  const chipAt = entries.findIndex((e) => e.kind === 'injected')
  assert.equal(entries[chipAt].source, 'task')
  const act = turnActivity(entries, false)
  assert.equal(act.blocks.length, 2)
  assert.equal(act.memberOf.has(chipAt), false)
  const footers = turnFooters(entries, false)
  assert.deepEqual(
    [...footers.values()].map((f) => f.side),
    ['question', 'answer', 'answer'],
  )
  assert.equal(footers.has(chipAt), false)
})

test('in a log without results the wake-up still opens its own engine turn', () => {
  const entries = run([
    userMsg('start the build'),
    toolUse('t1', 'Bash'),
    assistantText('Started.'),
    userMsg(notification('Build finished')),
    toolUse('t2', 'Read'),
    assistantText('Build is green.'),
  ])
  const chipAt = entries.findIndex((e) => e.kind === 'injected')
  assert.equal(turnActivity(entries, false).blocks.length, 2)
  const footers = turnFooters(entries, false)
  assert.deepEqual(
    [...footers.entries()].map(([at, f]) => [at, f.side]),
    [[0, 'question'], [chipAt - 1, 'answer'], [entries.length - 1, 'answer']],
  )
})

test('the answer row stays under the answer when an interrupt marker ends the turn', () => {
  const entries = run([
    userMsg('go'),
    toolUse('t1', 'Bash'),
    assistantText('Halfway.'),
    userMsg([{ type: 'text', text: '[Request interrupted by user]' }]),
    userMsg('next'),
  ])
  const chipAt = entries.findIndex((e) => e.kind === 'injected')
  const footers = turnFooters(entries, false)
  assert.equal(footers.get(chipAt - 1)?.side, 'answer')
  assert.equal(footers.has(chipAt), false)
})

test('an interrupt marker before its result stays inside the stopped turn', () => {
  const entries = run([
    userMsg('go'),
    toolUse('t1', 'Bash'),
    userMsg('[Request interrupted by user]'),
    { type: 'result', result: '', is_error: true },
  ])
  const footers = turnFooters(entries, false)
  assert.equal(footers.get(entries.length - 1)?.side, 'answer')
  assert.equal(footers.get(entries.length - 1)?.from, 1)
})
