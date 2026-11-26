// Unit tests for steers (a message sent while the agent runs, logged as a
// `user` line with `steer: true`). When the engine took one as the prompt of
// its next engine turn, it moves below the result of the turn that was
// already answering, so that answer is not folded under it. A steer the engine
// folded into the running turn stays where it is.
// Run: node --test src/lib/__tests__/streamEventsSteer.test.mjs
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
const { applyPromptEcho } = await import('../promptEcho.ts')
const { turnActivity } = await import('../turnActivity.ts')

const prompt = (t, extra = {}) => ({ type: 'user', message: { role: 'user', content: [{ type: 'text', text: t }] }, ...extra })
const steer = (t) => prompt(t, { steer: true })
const assistant = (content, parent = null) => ({ type: 'assistant', message: { content }, parent_tool_use_id: parent })
const say = (t, parent) => assistant([{ type: 'text', text: t }], parent)
const think = (t) => assistant([{ type: 'thinking', thinking: t }])
const call = (id, name, parent) => assistant([{ type: 'tool_use', id, name, input: {} }], parent)
const toolResult = (id, content, parent = null) => ({
  type: 'user',
  message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content }] },
  parent_tool_use_id: parent,
})
const result = (t = '') => ({ type: 'result', subtype: 'success', result: t, is_error: false })
const init = { type: 'system', subtype: 'init', model: 'claude-x' }

function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state
}
const shape = (entries) => entries.map((e) => (e.kind === 'user' ? `user:${e.text}` : e.kind === 'text' ? `text:${e.text}` : e.kind))

test('a steer line becomes a user entry marked steer', () => {
  const { entries } = run([prompt('q'), steer('also Y')])
  assert.deepEqual(entries.map((e) => [e.kind, e.steer]), [['user', undefined], ['user', true]])
})

test('T7: a steer the engine took as its next prompt moves below the old answer\'s result', () => {
  const { entries } = run([
    prompt('q'), call('t1', 'Bash'), toolResult('t1', 'ok'), think(''), steer('STEER'), say('OLD'), result('OLD'),
    init, say('NEW'), result('NEW'),
  ])
  assert.deepEqual(shape(entries), [
    'user:q', 'tool', 'thinking', 'text:OLD', 'result', 'user:STEER', 'system', 'text:NEW', 'result',
  ])
  const map = turnActivity(entries, false)
  assert.equal(map.memberOf.has(3), false, 'OLD is not folded')
  assert.equal(map.memberOf.has(7), false, 'NEW is not folded')
})

test('a later engine turn of its own does not move the moved steer again', () => {
  const { entries } = run([
    prompt('q'), think(''), steer('STEER'), say('OLD'), result('OLD'), say('NEW'), result('NEW'), say('MORE'), result('MORE'),
  ])
  assert.deepEqual(shape(entries), [
    'user:q', 'thinking', 'text:OLD', 'result', 'user:STEER', 'text:NEW', 'result', 'text:MORE', 'result',
  ])
})

test('a steer right after the prompt, before any output, keeps its place', () => {
  const { entries } = run([prompt('q'), steer('STEER'), say('OLD'), result('OLD'), say('NEW'), result('NEW')])
  assert.deepEqual(shape(entries), ['user:q', 'user:STEER', 'text:OLD', 'result', 'text:NEW', 'result'])
})

test('R2: a steer followed by a main tool call in the same engine turn keeps its place', () => {
  const { entries } = run([
    prompt('q'), call('t1', 'Bash'), toolResult('t1', 'ok'), steer('STEER'), call('t2', 'Read'), toolResult('t2', 'ok'),
    say('A'), result('A'), say('B'), result('B'),
  ])
  assert.deepEqual(shape(entries), ['user:q', 'tool', 'user:STEER', 'tool', 'text:A', 'result', 'text:B', 'result'])
})

test('a steer folded into the running turn, answered in its only result, keeps its place', () => {
  const { entries } = run([prompt('q'), call('t1', 'Bash'), steer('STEER'), toolResult('t1', 'ok'), say('A'), result('A')])
  assert.deepEqual(shape(entries), ['user:q', 'tool', 'user:STEER', 'text:A', 'result'])
})

test('a second engine turn opened by a prompt does not move the steer', () => {
  const { entries } = run([prompt('q'), steer('STEER'), say('OLD'), result('OLD'), prompt('next'), say('NEW'), result('NEW')])
  assert.deepEqual(shape(entries), ['user:q', 'user:STEER', 'text:OLD', 'result', 'user:next', 'text:NEW', 'result'])
})

test('R3: after the move, a late tool result of a subagent call still lands on its tool entry', () => {
  const state = run([
    prompt('q'), call('A1', 'Agent'), toolResult('A1', 'started'), think(''), steer('STEER'),
    call('R1', 'Read', 'A1'), say('OLD'), result('OLD'), say('NEW'), result('NEW'),
  ])
  assert.deepEqual(shape(state.entries), ['user:q', 'tool', 'thinking', 'tool', 'text:OLD', 'result', 'user:STEER', 'text:NEW', 'result'])
  applyStreamEvent(state, toolResult('R1', 'file body', 'A1'))
  const read = state.entries.find((e) => e.kind === 'tool' && e.id === 'R1')
  assert.equal(read.result?.content, 'file body')
  assert.equal(state.entries[state.toolIndex.get('R1')], read)
  assert.equal(state.entries[state.toolIndex.get('A1')].name, 'Agent')
})

test('the window that sent a steer marks its own entry steer when the echo arrives, then moves it', () => {
  const state = createStreamState()
  applyStreamEvent(state, prompt('q'))
  applyStreamEvent(state, think(''))
  state.entries.push({ kind: 'user', text: 'STEER', echoPending: true })
  applyPromptEcho(state, steer('STEER'))
  assert.equal(state.entries.length, 3)
  assert.equal(state.entries[2].steer, true)
  for (const e of [say('OLD'), result('OLD'), say('NEW'), result('NEW')]) applyPromptEcho(state, e)
  assert.deepEqual(shape(state.entries), ['user:q', 'thinking', 'text:OLD', 'result', 'user:STEER', 'text:NEW', 'result'])
})
