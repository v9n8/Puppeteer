// Unit tests for lib/runSearch.ts (the History list's free-text search).
// Run: node --test src/lib/__tests__/runSearch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { runMatchesSearch } from '../runSearch.ts'

const run = (extra = {}) => ({
  id: 'run-7f3a9c21-4b6e-4d0a-9e55-1c2b3d4e5f60',
  session_id: 'a1b2c3d4-e5f6-4789-abcd-ef0123456789',
  title: 'Fix login redirect',
  engine: 'claude',
  status: 'done',
  run_type: 'analyze_issue',
  ref_number: 42,
  ...extra,
})
const label = 'Issue #42'

test('a pasted full session id matches, in any case', () => {
  assert.equal(runMatchesSearch(run(), label, 'a1b2c3d4-e5f6-4789-abcd-ef0123456789'), true)
  assert.equal(runMatchesSearch(run(), label, 'A1B2C3D4-E5F6-4789-ABCD-EF0123456789'), true)
})

test('a partial session id matches', () => {
  assert.equal(runMatchesSearch(run(), label, 'ef01'), true)
  assert.equal(runMatchesSearch(run(), label, 'e5f6-4789'), true)
})

test('the run id matches, full or partial', () => {
  assert.equal(runMatchesSearch(run(), label, 'run-7f3a9c21-4b6e-4d0a-9e55-1c2b3d4e5f60'), true)
  assert.equal(runMatchesSearch(run(), label, '7f3a9c21'), true)
})

test('title, label, engine, status, run type and #ref still match; other text does not', () => {
  for (const q of ['login redirect', 'issue #42', 'claude', 'done', 'analyze_issue', '#42']) {
    assert.equal(runMatchesSearch(run(), label, q), true, q)
  }
  assert.equal(runMatchesSearch(run(), label, 'nothing like this'), false)
})

test('a run without a session id, title or ref still matches on its other fields', () => {
  const bare = run({ session_id: null, title: null, ref_number: null })
  assert.equal(runMatchesSearch(bare, label, 'claude'), true)
  assert.equal(runMatchesSearch(bare, label, '7f3a9c21'), true)
  assert.equal(runMatchesSearch(bare, label, 'a1b2c3d4'), false)
  assert.equal(runMatchesSearch(bare, label, 'null'), false)
})

test('a query shorter than 4 characters does not match through the ids', () => {
  assert.equal(runMatchesSearch(run(), label, '7f3'), false)
  assert.equal(runMatchesSearch(run(), label, 'e5f'), false)
  assert.equal(runMatchesSearch(run(), label, '7f3a'), true)
  assert.equal(runMatchesSearch(run(), label, 'e5f6'), true)
})

test('a short query still matches the title and the other shown fields', () => {
  assert.equal(runMatchesSearch(run(), label, 'fix'), true)
  assert.equal(runMatchesSearch(run(), label, '#42'), true)
  assert.equal(runMatchesSearch(run(), label, '42'), true)
})
