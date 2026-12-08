// Unit tests for lib/steerReturn.ts (what became of a steer, and where a
// returned one goes).
// Run: node --test src/lib/__tests__/steerReturn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { composerEmptyBesides, parseSteerOutcome, returnedDraft, returnPlace } from '../steerReturn.ts'

test('parseSteerOutcome accepts the four answers of steer_run', () => {
  for (const v of ['steered', 'no_turn', 'ended', 'refused']) assert.equal(parseSteerOutcome(v), v)
})

test('parseSteerOutcome throws on anything else, so the send reads as failed', () => {
  for (const v of [undefined, null, '', 'taken', 1, {}]) assert.throws(() => parseSteerOutcome(v), /steer outcome/)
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
