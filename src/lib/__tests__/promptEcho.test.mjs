// RT-06: the backend emits every logged prompt to all windows following the
// run; the window that sent it (pushUser) already shows it and drops the echo.
// Run: node --test src/lib/__tests__/promptEcho.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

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
const { applyPromptEcho } = await import('../promptEcho.ts')
const { createStreamState, applyStreamEvent } = await import('../streamEvents.ts')

const prompt = (content, turn) => ({ type: 'user', message: { role: 'user', content }, ...(turn !== undefined ? { turn } : {}) })
const state = (entries = []) => ({ ...createStreamState(), entries })
const sent = (text, extra = {}) => ({ kind: 'user', text, echoPending: true, ...extra })

test('another window gets the prompt as a user entry with its turn', () => {
  const s = state([{ kind: 'text', text: 'earlier answer' }])
  applyPromptEcho(s, prompt('next step', 4))
  assert.deepEqual(s.entries.at(-1), { kind: 'user', text: 'next step', turn: 4 })
})

test('the sending window keeps its own entry and takes the turn from the echo', () => {
  const mine = sent('next step')
  const s = state([mine])
  applyPromptEcho(s, prompt('next step', 4))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].turn, 4)
  assert.equal(s.entries[0].echoPending, undefined)
})

test('the sending window takes the prompt time from the echo; another window gets it on the new entry', () => {
  const mine = sent('next step')
  const s = state([mine])
  applyPromptEcho(s, { ...prompt('next step', 4), at: 1_797_838_320_000 })
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].at, 1_797_838_320_000)
  const other = state([])
  applyPromptEcho(other, { ...prompt('next step', 4), at: 1_797_838_320_000 })
  assert.equal(other.entries[0].at, 1_797_838_320_000)
})

test('two identical prompts in a row: each echo claims one entry, in order', () => {
  const s = state([sent('ok'), { kind: 'text', text: 'a' }, sent('ok')])
  applyPromptEcho(s, prompt('ok', 1))
  applyPromptEcho(s, prompt('ok', 2))
  assert.equal(s.entries.length, 3)
  assert.deepEqual([s.entries[0].turn, s.entries[2].turn], [1, 2])
  // A third echo (sent from another window) is new.
  applyPromptEcho(s, prompt('ok', 3))
  assert.equal(s.entries.length, 4)
})

test('an entry that already has another turn is not claimed', () => {
  const s = state([sent('ok', { turn: 7 })])
  applyPromptEcho(s, prompt('ok', 8))
  assert.equal(s.entries.length, 2)
})

test('a seeded history entry with the same text is never claimed', () => {
  const s = state([{ kind: 'user', text: 'continue' }])
  applyPromptEcho(s, prompt('continue'))
  assert.equal(s.entries.length, 2)
})

test('the sent text is compared after trimming; images ride in block content', () => {
  const img = { media_type: 'image/png', data: 'AAAA' }
  const s = state([sent('  look  ', { images: [img] })])
  applyPromptEcho(s, prompt([{ type: 'text', text: 'look' }, { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'AAAA' } }], 2))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].turn, 2)
})

test('any other event goes through applyStreamEvent untouched', () => {
  const s = state([sent('hi')])
  applyPromptEcho(s, { type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'hello' }] } })
  assert.equal(s.entries.length, 2)
  assert.equal(s.entries[0].echoPending, true)
})

// An accepted steer's log record is forwarded live and names its steer id and quote set.
const steerRec = (content, steerId, quoteSet) => ({
  type: 'user', message: { role: 'user', content }, steer: true,
  ...(steerId ? { steer_id: steerId } : {}), ...(quoteSet ? { quote_set: quoteSet } : {}),
})

test('a steer echo merges into the entry with its steer id and brings the canonical quote set', () => {
  const mine = sent('> q\n\nreply', { steerId: 's1', quoteSet: 'mine' })
  const s = state([mine])
  applyPromptEcho(s, steerRec('> q\n\nreply', 's1', 'canon'))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].quoteSet, 'canon')
  assert.equal(s.entries[0].steer, true)
  assert.equal(s.entries[0].turn, undefined)
  assert.equal(s.entries[0].echoPending, undefined)
})

test('two pending steers with identical text: each echo merges into its own entry by steer id', () => {
  const s = state([sent('ok', { steerId: 'a', quoteSet: 'x' }), sent('ok', { steerId: 'b', quoteSet: 'y' })])
  applyPromptEcho(s, steerRec('ok', 'b', 'y2'))
  applyPromptEcho(s, steerRec('ok', 'a', 'x2'))
  assert.equal(s.entries.length, 2)
  assert.deepEqual(s.entries.map((e) => [e.steerId, e.quoteSet, e.echoPending]), [['a', 'x2', undefined], ['b', 'y2', undefined]])
})

test('an echo whose steer id no pending entry has is a new entry with its set (late ACK, other window)', () => {
  const s = state([sent('ok', { steerId: 'a' })])
  applyPromptEcho(s, steerRec('ok', 'z', 'late-set'))
  assert.equal(s.entries.length, 2)
  assert.deepEqual(s.entries[1], { kind: 'user', text: 'ok', quoteSet: 'late-set', steer: true, steerId: 'z' })
  assert.equal(s.entries[0].echoPending, true)
})

test('a steer echo without a quote set removes the set the entry showed, so the text stays readable', () => {
  const s = state([sent('> q\n\nreply', { steerId: 's1', quoteSet: 'mine' })])
  applyPromptEcho(s, steerRec('> q\n\nreply', 's1'))
  assert.equal(s.entries[0].quoteSet, undefined)
  assert.equal(s.entries[0].steer, true)
})

test('a prompt echo without a steer id never claims an entry that carries one', () => {
  const s = state([sent('ok', { steerId: 'a' })])
  applyPromptEcho(s, prompt('ok', 3))
  assert.equal(s.entries.length, 2)
  assert.equal(s.entries[0].echoPending, true)
})

test('a steer echo with no steer id still merges by content (older backend) and keeps its set', () => {
  const s = state([sent('ok', { quoteSet: 'mine' })])
  applyPromptEcho(s, steerRec('ok'))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].steer, true)
})

test('a prompt echo with a quote set hands it to the entry that was sent without one', () => {
  const s = state([sent('ok')])
  applyPromptEcho(s, { ...prompt('ok', 2), quote_set: 'qs' })
  assert.equal(s.entries[0].quoteSet, 'qs')
})

test('reopening: a logged steer record yields steer, steer id and quote set, no turn', () => {
  const s = state()
  applyStreamEvent(s, steerRec('> q\n\nreply', 's1', 'set-1'))
  assert.deepEqual(s.entries, [{ kind: 'user', text: '> q\n\nreply', quoteSet: 'set-1', steer: true, steerId: 's1' }])
  const old = state()
  applyStreamEvent(old, steerRec('> q\n\nreply'))
  assert.deepEqual(old.entries, [{ kind: 'user', text: '> q\n\nreply', steer: true }])
})
