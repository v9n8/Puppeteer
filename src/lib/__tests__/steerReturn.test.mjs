// Unit tests for lib/steerReturn.ts (what became of a steer, and where a
// returned one goes).
// Run: node --test src/lib/__tests__/steerReturn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  composerEmptyBesides, isRunningNow, parseSteerAck, parseSteerOutcome, returnedDraft, returnPlace, unsentSteer, wasScheduled,
} from '../steerReturn.ts'

test('parseSteerOutcome accepts the four answers of steer_run', () => {
  for (const v of ['steered', 'no_turn', 'ended', 'refused']) assert.equal(parseSteerOutcome(v), v)
})

test('parseSteerOutcome throws on anything else, so the send reads as failed', () => {
  for (const v of [undefined, null, '', 'taken', 1, {}]) assert.throws(() => parseSteerOutcome(v), /steer outcome/)
})

test('parseSteerAck reads the object answer: outcome, the steer id and the quote set its record names', () => {
  assert.deepEqual(parseSteerAck({ outcome: 'steered', steer_id: 's-1', quote_set: 'set-1' }), { outcome: 'steered', steerId: 's-1', quoteSet: 'set-1' })
  assert.deepEqual(parseSteerAck({ outcome: 'refused', steer_id: 's-2', quote_set: null }), { outcome: 'refused', steerId: 's-2', quoteSet: null })
  assert.deepEqual(parseSteerAck({ outcome: 'no_turn' }), { outcome: 'no_turn', steerId: undefined, quoteSet: null })
  assert.equal(parseSteerAck({ outcome: 'steered', steer_id: '', quote_set: '' }).steerId, undefined)
  assert.equal(parseSteerAck({ outcome: 'steered', steer_id: '', quote_set: '' }).quoteSet, null)
})

test('parseSteerAck still takes the bare outcome string of an older backend: no set', () => {
  for (const v of ['steered', 'no_turn', 'ended', 'refused']) assert.deepEqual(parseSteerAck(v), { outcome: v, steerId: undefined, quoteSet: null })
})

test('parseSteerAck throws on a malformed answer, so the send reads as failed', () => {
  for (const v of [undefined, null, '', 'taken', 1, {}, { outcome: 'taken' }, { steer_id: 's' }, []]) assert.throws(() => parseSteerAck(v), /steer outcome/)
})

test('returnPlace: the composer only for a composer message, this run on screen, nothing new typed', () => {
  const cases = [
    [{ fromQueue: false, sameRunOnScreen: true, composerEmpty: true }, 'composer'],
    [{ fromQueue: false, sameRunOnScreen: true, composerEmpty: false }, 'queue'],
    [{ fromQueue: false, sameRunOnScreen: false, composerEmpty: true }, 'queue'],
    [{ fromQueue: true, sameRunOnScreen: true, composerEmpty: true }, 'queue'],
  ]
  for (const [at, place] of cases) assert.equal(returnPlace(at), place, JSON.stringify(at))
})

test('returnedDraft: text, images and quotes as sent; file paths become attached files', () => {
  const png = { media_type: 'image/png', data: 'AAAA' }
  const quote = { id: 'q1', kind: 'text', excerpt: 'x' }
  assert.deepEqual(returnedDraft({ text: 'use tabs', images: [png], filePaths: ['/repo/src/a.ts', 'C:\\w\\b.rs'], quotes: [quote] }), {
    text: 'use tabs', images: [png], quotes: [quote],
    files: [{ name: 'a.ts', path: '/repo/src/a.ts' }, { name: 'b.rs', path: 'C:\\w\\b.rs' }],
  })
})

test('composerEmptyBesides: the sent message\'s own quote cards do not count, anything else does', () => {
  const empty = { text: '  ', images: [], files: [], quotes: [{ id: 'q1' }] }
  assert.equal(composerEmptyBesides(empty, new Set(['q1'])), true)
  assert.equal(composerEmptyBesides(empty, new Set()), false)
  assert.equal(composerEmptyBesides({ ...empty, text: 'new' }, new Set(['q1'])), false)
  assert.equal(composerEmptyBesides({ ...empty, images: [{}] }, new Set(['q1'])), false)
  assert.equal(composerEmptyBesides({ ...empty, files: [{}] }, new Set(['q1'])), false)
  assert.equal(composerEmptyBesides({ ...empty, quotes: [{ id: 'q1' }, { id: 'q2' }] }, new Set(['q1'])), false)
})

test('isRunningNow: the live session\'s status first, else that run\'s in the runs list', () => {
  const runs = [{ id: 'r0', status: 'running' }, { id: 'r1', status: 'done' }]
  assert.equal(isRunningNow('running', runs, 'r1'), true, 'live wins over a stale list')
  assert.equal(isRunningNow('done', runs, 'r0'), false, 'the turn ended while the dialog was open')
  assert.equal(isRunningNow(undefined, runs, 'r0'), true, 'not live here: the list, for that id')
  assert.equal(isRunningNow(undefined, runs, 'r1'), false)
  assert.equal(isRunningNow(undefined, runs, 'gone'), false)
})

test('unsentSteer: a taken steer that was refused or failed comes back, held; nothing else does', () => {
  const msg = { text: 'use tabs' }
  assert.deepEqual(unsentSteer('returned', true, msg), { message: msg, hold: 'steer' })
  assert.deepEqual(unsentSteer('failed', true, msg), { message: msg, hold: 'failed' })
  for (const result of ['sent', 'declined']) assert.equal(unsentSteer(result, true, msg), null, result)
  assert.equal(unsentSteer('failed', true, undefined), null, 'failed before it was taken: the draft stays')
  assert.equal(unsentSteer('failed', false, msg), null, 'a typed message goes back into the composer')
})

test('wasScheduled: a decline that took the message is a "Send at" that queued it', () => {
  assert.equal(wasScheduled('declined', { text: 'hi' }), true)
})

test('wasScheduled: a decline that took nothing (Cancel, closed, refused late) was not handled', () => {
  assert.equal(wasScheduled('declined', undefined), false)
})

test('wasScheduled answers only for a decline', () => {
  for (const r of ['sent', 'failed', 'returned']) assert.equal(wasScheduled(r, { text: 'hi' }), false)
})
