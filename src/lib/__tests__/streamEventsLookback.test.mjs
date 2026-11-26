// Unit tests for live partial messages when many entries land between a block's
// start and its complete message (a background subagent writing meanwhile):
// lib/streamPartials remembers the open blocks instead of looking back a fixed
// number of entries.
// Run: node --test src/lib/__tests__/streamEventsLookback.test.mjs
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
const { applyStreamEvent, createStreamState, settlePartials } = await import('../streamEvents.ts')

const se = (event) => ({ type: 'stream_event', event, parent_tool_use_id: null })
const startText = () => se({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } })
const textDelta = (text) => se({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } })
const mainText = (text, id = 'msg_main') => ({
  type: 'assistant',
  parent_tool_use_id: null,
  message: { id, content: [{ type: 'text', text }] },
})
const subTool = (i) => ({
  type: 'assistant',
  parent_tool_use_id: 'toolu_bg',
  message: { id: `msg_sub${i}`, content: [{ type: 'tool_use', id: `sub${i}`, name: 'Read', input: {} }] },
})

function apply(state, events) {
  for (const e of events) applyStreamEvent(state, e)
  return state
}

const subs = (n) => Array.from({ length: n }, (_, i) => subTool(i))
const mainTexts = (state) => state.entries.filter((e) => e.kind === 'text' && !e.sub)

for (const n of [10, 60]) {
  test(`a streamed answer with ${n} subagent entries in between settles into one entry`, () => {
    const state = apply(createStreamState(), [startText(), textDelta('The answer'), ...subs(n), mainText('The full answer')])
    const texts = mainTexts(state)
    assert.equal(texts.length, 1)
    assert.equal(texts[0].text, 'The full answer')
    assert.equal(texts[0].streaming, undefined)
  })
}

test('deltas still reach a block opened 60 entries back', () => {
  const state = apply(createStreamState(), [startText(), textDelta('a'), ...subs(60), textDelta('b')])
  assert.deepEqual(mainTexts(state).map((e) => [e.text, e.streaming]), [['ab', true]])
})

test('two text blocks of one message 60 entries apart are numbered 0 and 1', () => {
  const state = apply(createStreamState(), [mainText('first'), ...subs(60), mainText('second')])
  assert.deepEqual(mainTexts(state).map((e) => [e.text, e.block]), [['first', 0], ['second', 1]])
})

test('settlePartials settles a block opened 60 entries back', () => {
  const state = apply(createStreamState(), [startText(), textDelta('cut short'), ...subs(60)])
  settlePartials(state.entries)
  assert.equal(state.entries.filter((e) => e.streaming).length, 0)
  assert.deepEqual(mainTexts(state), [{ kind: 'text', text: 'cut short' }])
})

test('a replaced entries array does not reuse the old open indices', () => {
  const state = apply(createStreamState(), [startText(), textDelta('old')])
  // Paging swaps in a new array: index 0 is now a settled entry.
  state.entries = [{ kind: 'text', text: 'settled' }, ...state.entries.slice(1)]
  apply(state, [textDelta(' more'), mainText('new answer')])
  assert.deepEqual(state.entries.map((e) => [e.kind, e.text, !!e.streaming]), [
    ['text', 'settled', false],
    ['text', 'new answer', false],
  ])
})
