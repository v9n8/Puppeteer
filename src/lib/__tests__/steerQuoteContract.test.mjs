// Contract test for quotes on accepted steers, with synthetic fixtures: the
// steer's log record and quote rows become cards, and the answer of steer_run is parsed.
// Run: node --test src/lib/__tests__/steerQuoteContract.test.mjs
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
const { parseSteerAck, parseSteerOutcome } = await import('../steerReturn.ts')
const { applyPromptEcho } = await import('../promptEcho.ts')
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')
const { applyUserEvent } = await import('../streamUserMessage.ts')
const { composeWithQuotes, entryOrTextQuote, fileQuote, promptQuote, quoteSetViews, sentBubbleView } = await import('../quote.ts')

const SET = '11111111-1111-4111-8111-111111111111'
const SET2 = '22222222-2222-4222-8222-222222222222'
const SID = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
const SID2 = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'

const state = (entries = []) => ({ ...createStreamState(), entries })
const steerRecord = (content, extra = {}) => ({ type: 'user', message: { role: 'user', content }, steer: true, ...extra })
const pending = (text, extra = {}) => ({ kind: 'user', text, echoPending: true, steer: undefined, ...extra })

// ---- parseSteerAck (plan 4.2) -------------------------------------------------

test('parseSteerAck: object answer carries outcome, steer id and quote set', () => {
  const ack = parseSteerAck({ outcome: 'steered', steer_id: SID, quote_set: SET })
  assert.equal(ack.outcome, 'steered')
  assert.equal(ack.steerId, SID)
  assert.equal(ack.quoteSet, SET)
})

test('parseSteerAck: null quote_set stays null', () => {
  const ack = parseSteerAck({ outcome: 'steered', steer_id: SID, quote_set: null })
  assert.equal(ack.quoteSet, null)
  assert.equal(ack.steerId, SID)
})

test('parseSteerAck: object without steer_id / quote_set (older backend shape)', () => {
  const ack = parseSteerAck({ outcome: 'refused' })
  assert.equal(ack.outcome, 'refused')
  assert.equal(ack.steerId, undefined)
  assert.equal(ack.quoteSet, null)
})

test('parseSteerAck: bare legacy string maps to the outcome with no quote set', () => {
  for (const o of ['steered', 'no_turn', 'ended', 'refused']) {
    const ack = parseSteerAck(o)
    assert.equal(ack.outcome, o)
    assert.equal(ack.quoteSet, null)
    assert.equal(ack.steerId, undefined)
  }
})

test('parseSteerAck: every object outcome is accepted', () => {
  for (const o of ['steered', 'no_turn', 'ended', 'refused']) {
    assert.equal(parseSteerAck({ outcome: o, steer_id: SID, quote_set: null }).outcome, o)
  }
})

test('parseSteerAck: malformed answers throw', () => {
  for (const bad of [null, undefined, 42, 'bogus', {}, { outcome: 'bogus' }, { outcome: 7 }, [], ['steered']]) {
    assert.throws(() => parseSteerAck(bad), undefined, JSON.stringify(bad))
  }
})

test('parseSteerOutcome is still exported and unchanged', () => {
  assert.equal(parseSteerOutcome('steered'), 'steered')
  assert.throws(() => parseSteerOutcome('nope'))
})

// ---- applyUserEvent reads steer_id and quote_set (plan 4.4) -----------------------

test('applyUserEvent: steer record with steer_id and quote_set, no turn', () => {
  const s = state()
  applyUserEvent(s, steerRecord('> quoted\n\nreply', { steer_id: SID, quote_set: SET }))
  assert.equal(s.entries.length, 1)
  const e = s.entries[0]
  assert.equal(e.kind, 'user')
  assert.equal(e.steer, true)
  assert.equal(e.steerId, SID)
  assert.equal(e.quoteSet, SET)
  assert.equal(e.turn, undefined)
})

test('applyStreamEvent routes the same record identically (reopen / history load)', () => {
  const s = state()
  applyStreamEvent(s, steerRecord('> quoted\n\nreply', { steer_id: SID, quote_set: SET }))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].steerId, SID)
  assert.equal(s.entries[0].quoteSet, SET)
  assert.equal(s.entries[0].turn, undefined)
})

test('applyUserEvent: empty or non-string steer_id / quote_set are ignored', () => {
  const s = state()
  applyUserEvent(s, steerRecord('one', { steer_id: '', quote_set: '' }))
  applyUserEvent(s, steerRecord('two', { steer_id: 5, quote_set: 7 }))
  for (const e of s.entries) {
    assert.equal(e.steerId, undefined)
    assert.equal(e.quoteSet, undefined)
    assert.equal(e.steer, true)
  }
})

test('old steer record (plain blockquote, no ids) stays readable with no quote set', () => {
  const s = state()
  applyStreamEvent(s, steerRecord('> old excerpt\n\nreply'))
  const e = s.entries[0]
  assert.equal(e.text, '> old excerpt\n\nreply')
  assert.equal(e.steer, true)
  assert.equal(e.quoteSet, undefined)
  assert.equal(e.steerId, undefined)
  // No set -> bubble shows the text as is and no cards.
  const view = sentBubbleView(e.text, undefined)
  assert.deepEqual(view, { cards: [], text: '> old excerpt\n\nreply' })
})

test('an ordinary prompt record is unaffected (no steerId, turn kept)', () => {
  const s = state()
  applyStreamEvent(s, { type: 'user', message: { role: 'user', content: 'hi' }, turn: 3, quote_set: SET })
  assert.equal(s.entries[0].turn, 3)
  assert.equal(s.entries[0].quoteSet, SET)
  assert.equal(s.entries[0].steerId, undefined)
  assert.equal(s.entries[0].steer, undefined)
})

// ---- promptEcho merge (plan 4.4) ----------------------------------------------------

test('echo with steer_id merges into the pending entry with that steerId: steer + canonical quoteSet', () => {
  const s = state([pending('> q\n\nreply', { steerId: SID, quoteSet: SET2 })])
  applyPromptEcho(s, steerRecord('> q\n\nreply', { steer_id: SID, quote_set: SET }))
  assert.equal(s.entries.length, 1)
  const e = s.entries[0]
  assert.equal(e.echoPending, undefined)
  assert.equal(e.steer, true)
  assert.equal(e.quoteSet, SET)
  assert.equal(e.steerId, SID)
  assert.equal(e.turn, undefined)
})

test('identical content, two pending steers: each echo merges into its own entry by steerId', () => {
  const s = state([
    pending('> same\n\nreply', { steerId: SID, quoteSet: SET }),
    pending('> same\n\nreply', { steerId: SID2, quoteSet: SET2 }),
  ])
  // The second attempt is acknowledged first.
  applyPromptEcho(s, steerRecord('> same\n\nreply', { steer_id: SID2, quote_set: SET2 }))
  assert.equal(s.entries.length, 2)
  assert.equal(s.entries[1].echoPending, undefined)
  assert.equal(s.entries[1].quoteSet, SET2)
  assert.equal(s.entries[0].echoPending, true, 'the other attempt is untouched')
  assert.equal(s.entries[0].quoteSet, SET)
  applyPromptEcho(s, steerRecord('> same\n\nreply', { steer_id: SID, quote_set: SET }))
  assert.equal(s.entries.length, 2)
  assert.equal(s.entries[0].echoPending, undefined)
  assert.equal(s.entries[0].quoteSet, SET)
  assert.equal(s.entries[1].quoteSet, SET2, 'no cross-link')
})

test('steer echo without quote_set removes the entry quoteSet (quotes not saved)', () => {
  const s = state([pending('> q\n\nreply', { steerId: SID, quoteSet: SET })])
  applyPromptEcho(s, steerRecord('> q\n\nreply', { steer_id: SID }))
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].steer, true)
  assert.equal('quoteSet' in s.entries[0] && s.entries[0].quoteSet !== undefined, false)
  assert.equal(s.entries[0].text, '> q\n\nreply', 'text stays readable')
})

test('late ACK: echo with steer_id and no pending echo becomes exactly one steer entry', () => {
  const s = state([{ kind: 'text', text: 'earlier answer' }])
  applyPromptEcho(s, steerRecord('> q\n\nreply', { steer_id: SID, quote_set: SET }))
  const users = s.entries.filter((e) => e.kind === 'user')
  assert.equal(users.length, 1)
  assert.equal(users[0].steer, true)
  assert.equal(users[0].steerId, SID)
  assert.equal(users[0].quoteSet, SET)
  assert.equal(users[0].echoPending, undefined)
  assert.equal(users[0].turn, undefined)
})

test('late ACK with an unrelated pending entry: that entry is not consumed, one new entry added', () => {
  const s = state([pending('> q\n\nreply', { steerId: SID2, quoteSet: SET2 })])
  applyPromptEcho(s, steerRecord('> q\n\nreply', { steer_id: SID, quote_set: SET }))
  const users = s.entries.filter((e) => e.kind === 'user')
  assert.equal(users.length, 2)
  assert.equal(s.entries[0].echoPending, true)
  assert.equal(s.entries[0].steerId, SID2)
  assert.equal(users.filter((e) => e.steerId === SID).length, 1)
})

test('echo carrying steer_id never merges into an entry that has no matching steerId', () => {
  const s = state([pending('same text')])
  applyPromptEcho(s, steerRecord('same text', { steer_id: SID }))
  assert.equal(s.entries.filter((e) => e.kind === 'user').length, 2)
  assert.equal(s.entries[0].echoPending, true)
})

test('echo without steer_id never takes an entry that carries a steerId', () => {
  const s = state([pending('same text', { steerId: SID })])
  applyPromptEcho(s, { type: 'user', message: { role: 'user', content: 'same text' }, turn: 2 })
  assert.equal(s.entries.filter((e) => e.kind === 'user').length, 2)
  assert.equal(s.entries[0].echoPending, true)
  assert.equal(s.entries[0].turn, undefined)
})

test('echo without steer_id still merges by content with a plain pending prompt (existing behaviour)', () => {
  const s = state([pending('next step')])
  applyPromptEcho(s, { type: 'user', message: { role: 'user', content: 'next step' }, turn: 4 })
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].turn, 4)
  assert.equal(s.entries[0].echoPending, undefined)
})

test('applying the same echo twice does not add a second entry once merged', () => {
  const s = state([pending('> q\n\nreply', { steerId: SID, quoteSet: SET })])
  const rec = steerRecord('> q\n\nreply', { steer_id: SID, quote_set: SET })
  applyPromptEcho(s, rec)
  assert.equal(s.entries.length, 1)
  assert.equal(s.entries[0].quoteSet, SET)
})

// ---- cards from a steer's rows (plan 4.3 + existing quote model) -------------------------

const row = (over) => ({
  id: crypto.randomUUID(), run_id: 'run-1', quote_set: SET, position: 0, kind: 'text',
  source_run_id: null, source_entry_id: null, block_index: null, start_offset: null, end_offset: null,
  path: null, line_start: null, line_end: null, prompt_offset: null, excerpt: '', note: '',
  created_at: '2026-12-15T00:00:00Z', source_offset: null, ...over,
})

test('steer record + rows: cards in order with notes, jumpable rules, blockquote dropped from the bubble', () => {
  const drafts = [
    entryOrTextQuote('a', 'assistant excerpt', 'run-1', { entryId: 'm1', block: 0, start: 0, end: 9 }, 'note A'),
    promptQuote('b', 'prompt excerpt', 'run-1', 120, { start: 0, end: 6 }, 'note B'),
    fileQuote('c', 'file excerpt', { path: 'src/a.ts', lines: { start: 1, end: 2 } }, 'note C'),
    entryOrTextQuote('d', 'plain excerpt', null, null, 'note D'),
  ]
  const text = composeWithQuotes(drafts, 'my reply')
  const rows = [
    row({ position: 0, kind: 'entry', source_run_id: 'run-1', source_entry_id: 'm1', block_index: 0, start_offset: 0, end_offset: 9, excerpt: 'assistant excerpt', note: 'note A', source_offset: 500 }),
    row({ position: 1, kind: 'prompt', source_run_id: 'run-1', prompt_offset: 120, start_offset: 0, end_offset: 6, excerpt: 'prompt excerpt', note: 'note B', source_offset: 120 }),
    row({ position: 2, kind: 'file', path: 'src/a.ts', line_start: 1, line_end: 2, excerpt: 'file excerpt', note: 'note C' }),
    row({ position: 3, kind: 'text', excerpt: 'plain excerpt', note: 'note D' }),
  ].reverse() // storage order must not matter
  const s = state()
  applyStreamEvent(s, steerRecord(text, { steer_id: SID, quote_set: SET }))
  const entry = s.entries[0]
  assert.equal(entry.quoteSet, SET)
  const view = quoteSetViews(rows).get(entry.quoteSet)
  assert.ok(view, 'the set of the steer record has a view')
  const bubble = sentBubbleView(entry.text, view)
  assert.deepEqual(bubble.cards.map((c) => c.quote.excerpt), ['assistant excerpt', 'prompt excerpt', 'file excerpt', 'plain excerpt'])
  assert.deepEqual(bubble.cards.map((c) => c.quote.note), ['note A', 'note B', 'note C', 'note D'])
  assert.deepEqual(bubble.cards.map((c) => c.jumpable), [true, true, true, false])
  assert.equal(bubble.text, 'my reply')
})

test('a source that disappeared stays a readable, non-jumpable card', () => {
  const rows = [row({ kind: 'entry', source_run_id: 'run-1', source_entry_id: 'gone', block_index: 0, start_offset: 0, end_offset: 4, excerpt: 'lost', source_offset: null })]
  const text = composeWithQuotes([{ excerpt: 'lost', note: undefined }], 'reply')
  const bubble = sentBubbleView(text, quoteSetViews(rows).get(SET))
  assert.equal(bubble.cards.length, 1)
  assert.equal(bubble.cards[0].jumpable, false)
  assert.equal(bubble.cards[0].quote.excerpt, 'lost')
  assert.equal(bubble.text, 'reply')
})

test('a steer entry whose set has no rows shows its text with the blockquote, no cards', () => {
  const rows = [row({ quote_set: SET2, kind: 'text', excerpt: 'other' })]
  const s = state()
  applyStreamEvent(s, steerRecord('> q\n\nreply', { steer_id: SID, quote_set: SET }))
  const view = quoteSetViews(rows).get(s.entries[0].quoteSet)
  assert.equal(view, undefined)
  assert.deepEqual(sentBubbleView(s.entries[0].text, view), { cards: [], text: '> q\n\nreply' })
})
