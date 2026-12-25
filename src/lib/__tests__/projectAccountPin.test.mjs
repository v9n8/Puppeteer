// Unit tests for lib/projectAccountPin.ts (a project linked to a removed account).
// Run: node --test src/lib/__tests__/projectAccountPin.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isMissingPin, livePin, withMissingPinOption } from '../projectAccountPin.ts'

const accounts = [{ id: 'a1' }, { id: 'a2' }]
const base = [
  { value: '', label: 'Default (Work)' },
  { value: 'a1', label: 'Work' },
  { value: 'a2', label: 'Home' },
]
const WARNING = 'Account no longer exists'

test('isMissingPin: only an id that is not in the list is missing', () => {
  assert.equal(isMissingPin('gone', accounts), true)
  assert.equal(isMissingPin('a1', accounts), false)
  assert.equal(isMissingPin(null, accounts), false)
  assert.equal(isMissingPin(undefined, accounts), false)
  assert.equal(isMissingPin('', accounts), false)
  assert.equal(isMissingPin('  ', accounts), false)
})

test('isMissingPin: an empty list (loading, or no account at all) never warns', () => {
  assert.equal(isMissingPin('gone', []), false)
  assert.deepEqual(withMissingPinOption(base, 'gone', [], WARNING), base)
})

test('withMissingPinOption: a dangling id adds a disabled warning row valued with it', () => {
  const out = withMissingPinOption(base, 'gone', accounts, WARNING)
  assert.deepEqual(out.slice(0, base.length), base)
  assert.deepEqual(out.at(-1), { value: 'gone', label: WARNING, disabled: true })
  assert.equal(out.length, base.length + 1)
})

test('withMissingPinOption: a live, empty or absent link leaves the options unchanged', () => {
  for (const id of ['a1', '', null, undefined]) {
    assert.deepEqual(withMissingPinOption(base, id, accounts, WARNING), base, String(id))
  }
})

test('livePin: a live link is kept, a missing one falls through to the default', () => {
  assert.equal(livePin('a1', accounts, true), 'a1')
  assert.equal(livePin('gone', accounts, true), null)
  assert.equal(livePin('gone', [], true), null)
  assert.equal(livePin(null, accounts, true), null)
  assert.equal(livePin('', accounts, true), null)
})

test('livePin: before the accounts load the link is kept as is', () => {
  assert.equal(livePin('gone', [], false), 'gone')
  assert.equal(livePin(undefined, [], false), null)
})
