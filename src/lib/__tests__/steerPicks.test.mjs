// UX-179: a steer goes into the turn in flight and cannot change its model or
// effort, so it is held when the picks name other ones; a queued chip shows
// the picks it goes out with.
// Run: node --test src/lib/__tests__/steerPicks.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { picksLabel, steerFits } from '../steerPicks.ts'

const picks = (extra) => ({ engine: 'claude', permissionMode: 'default', ...extra })

test('fits when the picks name the turn\'s model and effort', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: 'high' }, picks({ model: 'claude-opus-4-5', effort: 'high' })), true)
})

test('does not fit when the picks name another model', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5' }, picks({ model: 'claude-sonnet-4-5' })), false)
})

test('does not fit when only the effort differs', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: 'high' }, picks({ model: 'claude-opus-4-5', effort: 'low' })), false)
})

test('fits without picks (not known yet, or a legacy chip)', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: 'high' }, null), true)
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: 'high' }, undefined), true)
})

test('the model is not compared when the turn names none', () => {
  for (const model of ['', null, undefined]) {
    assert.equal(steerFits({ model, effort: 'high' }, picks({ model: 'claude-sonnet-4-5', effort: 'high' })), true, String(model))
  }
  assert.equal(steerFits(null, picks({ model: 'claude-sonnet-4-5', effort: 'high' })), true)
})

test('the effort is not compared when the picks or the turn have none', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: 'high' }, picks({ model: 'claude-opus-4-5' })), true)
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: null }, picks({ model: 'claude-opus-4-5', effort: 'max' })), true)
  assert.equal(steerFits({ model: 'claude-opus-4-5', effort: '' }, picks({ model: 'claude-opus-4-5', effort: 'max' })), true)
})

test('a [1m] suffix counts: the same model with a longer context is another model', () => {
  assert.equal(steerFits({ model: 'claude-opus-4-5' }, picks({ model: 'claude-opus-4-5[1m]' })), false)
  assert.equal(steerFits({ model: 'claude-opus-4-5[1m]' }, picks({ model: 'claude-opus-4-5[1m]' })), true)
})

const t = (key) => ({ 'settings.ai.effort.high': 'High', 'settings.ai.effort.xhigh': 'Extra high' })[key] ?? key

test('a chip label is the short model and the effort name', () => {
  assert.equal(picksLabel(picks({ model: 'claude-opus-4-5', effort: 'high' }), t), 'opus-4-5 · High')
  assert.equal(picksLabel(picks({ model: 'gpt-5.2-codex', effort: 'xhigh' }), t), 'gpt-5.2-codex · Extra high')
})

test('a chip label without an effort is the model alone', () => {
  assert.equal(picksLabel(picks({ model: 'claude-opus-4-5[1m]' }), t), 'opus-4-5[1m]')
})

test('a legacy chip without picks has no label', () => {
  assert.equal(picksLabel(null, t), '')
  assert.equal(picksLabel(undefined, t), '')
})

test('an effort level the app does not know is shown as is', () => {
  assert.equal(picksLabel(picks({ model: 'claude-opus-4-5', effort: 'turbo' }), t), 'opus-4-5 · turbo')
})
