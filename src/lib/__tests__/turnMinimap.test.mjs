// Unit tests for lib/turnMinimap.ts (the prompt minimap beside the log's scroll buttons).
// Run: node --test src/lib/__tests__/turnMinimap.test.mjs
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
  MIN_GAP, MIN_WIDTH, WHEEL_LINE_PX, markIndexOf, minimapMarks, minimapVisible, rovingIndex, seqAtY, stripClickSeq,
  stripHeight, wheelScrollPx,
} = await import('../turnMinimap.ts')
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

// Every prompt in exactly one mark, in order, no mark empty.
function assertCovers(marks, count) {
  let next = 0
  for (const m of marks) {
    assert.equal(m.first, next)
    assert.ok(m.last >= m.first)
    next = m.last + 1
  }
  assert.equal(next, count)
}
function assertSpaced(marks, gap) {
  for (let i = 1; i < marks.length; i++) assert.ok(marks[i].top - marks[i - 1].top >= gap - 1e-9, `gap at ${i}`)
}

test('minimapMarks: 3 prompts get one mark each, spread over the strip', () => {
  const marks = minimapMarks(3, 120)
  assert.deepEqual(marks, [
    { top: 20, first: 0, last: 0 },
    { top: 60, first: 1, last: 1 },
    { top: 100, first: 2, last: 2 },
  ])
})

test('minimapMarks: 20 prompts on 160 px still get one mark each, at least 3 px apart', () => {
  const marks = minimapMarks(20, 160)
  assert.equal(marks.length, 20)
  assertCovers(marks, 20)
  assertSpaced(marks, MIN_GAP)
})

test('minimapMarks: 500 prompts on 160 px merge into 53 marks, each prompt once', () => {
  const marks = minimapMarks(500, 160)
  assert.equal(marks.length, Math.floor(160 / MIN_GAP))
  assertCovers(marks, 500)
  assertSpaced(marks, MIN_GAP)
  assert.ok(marks.every((m) => m.top > 0 && m.top < 160))
})

test('minimapMarks: merges only when the prompts no longer fit at the minimum gap', () => {
  assert.equal(minimapMarks(40, 120).length, 40)
  assert.equal(minimapMarks(41, 120).length, 40)
  assert.ok(minimapMarks(41, 120).some((m) => m.last > m.first))
})

test('minimapMarks: nothing to draw without prompts or height', () => {
  assert.deepEqual(minimapMarks(0, 120), [])
  assert.deepEqual(minimapMarks(5, 0), [])
})

test('markIndexOf: the mark holding a prompt, merged or not', () => {
  const marks = minimapMarks(500, 160)
  assert.equal(markIndexOf(marks, 0), 0)
  assert.equal(markIndexOf(marks, 499), marks.length - 1)
  const mid = marks[20]
  assert.equal(markIndexOf(marks, mid.first), 20)
  assert.equal(markIndexOf(marks, mid.last), 20)
  assert.equal(markIndexOf(minimapMarks(3, 120), 1), 1)
})

test('markIndexOf: no mark above the first prompt or past the last', () => {
  const marks = minimapMarks(3, 120)
  assert.equal(markIndexOf(marks, -1), -1)
  assert.equal(markIndexOf(marks, 3), -1)
  assert.equal(markIndexOf([], 0), -1)
})

test('seqAtY: the prompt nearest the pointer, clamped to the strip', () => {
  assert.equal(seqAtY(0, 500, 160), 0)
  assert.equal(seqAtY(160, 500, 160), 499)
  assert.equal(seqAtY(-5, 500, 160), 0)
  assert.equal(seqAtY(80, 500, 160), 250)
  assert.equal(seqAtY(59, 3, 120), 1)
  assert.equal(seqAtY(10, 0, 120), -1)
})

test('stripClickSeq: a pointer click anywhere on the strip opens the prompt under it', () => {
  // 3 prompts on a 160 px strip: the marks sit at ~27 / 80 / 133 px, but the gaps click too.
  const marks = minimapMarks(3, 160)
  assert.equal(stripClickSeq(60, undefined, 3, 160), 1)
  assert.equal(stripClickSeq(5, undefined, 3, 160), 0)
  assert.equal(stripClickSeq(159, undefined, 3, 160), 2)
  // On a shared mark the pointer still picks one prompt, not the mark's first.
  const dense = minimapMarks(500, 160)
  assert.equal(stripClickSeq(80, dense[26], 500, 160), 250)
  // Same prompt the tooltip names (seqAtY drives both).
  assert.equal(stripClickSeq(60, marks[1], 3, 160), seqAtY(60, 3, 160))
})

test('stripClickSeq: Enter / Space (no pointer) opens the focused mark\'s first prompt', () => {
  const dense = minimapMarks(500, 160)
  assert.equal(stripClickSeq(null, dense[26], 500, 160), dense[26].first)
  assert.equal(stripClickSeq(null, undefined, 500, 160), -1)
  assert.equal(stripClickSeq(10, undefined, 0, 160), -1)
})

test('wheelScrollPx: the wheel over the strip scrolls the log by the same amount', () => {
  const wheel = (deltaY, deltaMode = 0, ctrlKey = false) => ({ deltaY, deltaMode, ctrlKey })
  assert.equal(wheelScrollPx(wheel(-120), 600), -120)
  assert.equal(wheelScrollPx(wheel(3, 1), 600), 3 * WHEEL_LINE_PX)
  assert.equal(wheelScrollPx(wheel(1, 2), 600), 600)
  // Pinch / ctrl+wheel is a zoom, never a scroll.
  assert.equal(wheelScrollPx(wheel(40, 0, true), 600), 0)
})

test('stripHeight: 40 % of the log, kept clear of the button column, hidden when too short', () => {
  assert.equal(stripHeight(1000), 400)
  assert.equal(stripHeight(400), 160)
  assert.equal(stripHeight(300), 60)
  assert.equal(stripHeight(280), 0)
  assert.equal(stripHeight(0), 0)
})

test('minimapVisible: 3 prompts, 480 px wide, room for the strip and a fine pointer', () => {
  assert.equal(minimapVisible(3, MIN_WIDTH, 800, true), true)
  assert.equal(minimapVisible(2, 900, 800, true), false)
  assert.equal(minimapVisible(10, MIN_WIDTH - 1, 800, true), false)
  assert.equal(minimapVisible(10, 900, 200, true), false)
  assert.equal(minimapVisible(10, 900, 800, false), false)
})

test('rovingIndex: arrows step and clamp, Home / End jump, other keys are left alone', () => {
  assert.equal(rovingIndex(2, 'ArrowDown', 5), 3)
  assert.equal(rovingIndex(4, 'ArrowDown', 5), 4)
  assert.equal(rovingIndex(2, 'ArrowUp', 5), 1)
  assert.equal(rovingIndex(0, 'ArrowUp', 5), 0)
  assert.equal(rovingIndex(3, 'Home', 5), 0)
  assert.equal(rovingIndex(1, 'End', 5), 4)
  assert.equal(rovingIndex(1, 'Enter', 5), null)
  assert.equal(rovingIndex(0, 'ArrowDown', 0), null)
})

// The strip's turns come from the log's user entries (the whole-session scan in
// useRunLog keeps each new one): typed prompts only, each with its send time.
const prompt = (text, at) => ({ type: 'user', message: { role: 'user', content: text }, at })
const toolUse = (id) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name: 'Bash', input: { command: 'ls' } }] } })
const toolResult = (id) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: 'a.txt' }] } })
const answer = (text) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text }] } })
const se = (event) => ({ type: 'stream_event', event, parent_tool_use_id: null })

function promptsOf(log) {
  const state = createStreamState()
  for (const e of log) applyStreamEvent(state, e)
  return state.entries.filter((e) => e.kind === 'user').map(({ text, at }) => ({ text, at }))
}

test('engines: a Claude log maps to one turn per typed prompt, with its time', () => {
  const log = [
    prompt('first', 1_700_000_000_000), toolUse('t1'), toolResult('t1'), answer('done'),
    { type: 'result', subtype: 'success', num_turns: 1 },
    prompt('second', 1_700_000_060_000), answer('ok'),
    { type: 'result', subtype: 'success', num_turns: 1 },
  ]
  assert.deepEqual(promptsOf(log), [
    { text: 'first', at: 1_700_000_000_000 },
    { text: 'second', at: 1_700_000_060_000 },
  ])
})

test('engines: a Codex item-translated log maps to turns the same way', () => {
  const log = [
    prompt('first', 1_700_000_000_000),
    { type: 'system', subtype: 'init', session_id: 'fixture-thread', model: 'gpt-5', cwd: '/w', tools: ['Bash'] },
    toolUse('c1'), toolResult('c1'),
    se({ type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } }),
    se({ type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'Hi' } }),
    { type: 'assistant', message: { id: 'codex-1', role: 'assistant', content: [{ type: 'text', text: 'Hi' }] } },
    { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
    prompt('second'),
    { type: 'assistant', message: { id: 'codex-2', role: 'assistant', content: [{ type: 'text', text: 'ok' }] } },
    { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
  ]
  assert.deepEqual(promptsOf(log), [
    { text: 'first', at: 1_700_000_000_000 },
    { text: 'second', at: undefined },
  ])
})
