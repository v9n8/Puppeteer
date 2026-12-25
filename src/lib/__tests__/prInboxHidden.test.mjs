// Unit tests for lib/prInboxHidden.ts (PRs the user hid from the review list).
// Run: node --test src/lib/__tests__/prInboxHidden.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  hiddenPrKey,
  hiddenPrsIn,
  pruneHiddenPrKeys,
  sanitizeHiddenPrKeys,
  withoutHiddenPrs,
} from '../prInboxHidden.ts'

const pr = (number, repo = 'web') => ({ owner: 'acme', repo, number, title: `PR ${number}` })

test('hiddenPrKey is owner/repo#number', () => {
  assert.equal(hiddenPrKey(pr(7, 'api')), 'acme/api#7')
})

test('sanitizeHiddenPrKeys keeps non-empty strings once, else an empty list', () => {
  assert.deepEqual(sanitizeHiddenPrKeys(['acme/web#1', '', 3, null, 'acme/web#1', 'acme/web#2']), ['acme/web#1', 'acme/web#2'])
  assert.deepEqual(sanitizeHiddenPrKeys(undefined), [])
  assert.deepEqual(sanitizeHiddenPrKeys('acme/web#1'), [])
  assert.deepEqual(sanitizeHiddenPrKeys({ 0: 'acme/web#1' }), [])
})

test('withoutHiddenPrs drops exactly the hidden PRs, in order', () => {
  const items = [pr(1), pr(2), pr(3), pr(2, 'api')]
  assert.deepEqual(withoutHiddenPrs(items, ['acme/web#2', 'acme/x#9']), [pr(1), pr(3), pr(2, 'api')])
  assert.deepEqual(withoutHiddenPrs(items, []), items)
})

test('hiddenPrsIn lists the hidden PRs present in the round, once each', () => {
  // Reviewer-account rounds can list one PR per account.
  const items = [pr(1), pr(2), pr(2), pr(3)]
  assert.deepEqual(hiddenPrsIn(items, ['acme/web#2', 'acme/web#9']), [pr(2)])
  assert.deepEqual(hiddenPrsIn(items, []), [])
})

test('pruneHiddenPrKeys drops a key whose PR left the list after an error-free round', () => {
  const hidden = ['acme/web#1', 'acme/web#2']
  assert.deepEqual(pruneHiddenPrKeys(hidden, { items: [pr(1), pr(3)], errors: [], fetched_accounts: ['a'] }, ['a']), ['acme/web#1'])
  assert.deepEqual(pruneHiddenPrKeys(hidden, { items: [], errors: [], fetched_accounts: ['a'] }, ['a']), [])
})

test('pruneHiddenPrKeys keeps every key when an account failed this round', () => {
  const hidden = ['acme/web#1', 'acme/web#2']
  const round = { items: [pr(1)], errors: [{ account_id: 'a', account_label: 'Work', message: 'rate limit' }], fetched_accounts: [] }
  assert.equal(pruneHiddenPrKeys(hidden, round, ['a']), hidden)
})

test('pruneHiddenPrKeys keeps every key when an account was skipped (no PAT) this round', () => {
  // A skipped account is in neither `errors` nor `fetched_accounts`; its PRs
  // are missing from an error-free round and come back with the PAT.
  const hidden = ['acme/web#1', 'acme/web#2']
  const round = { items: [pr(1)], errors: [], fetched_accounts: ['a'] }
  assert.equal(pruneHiddenPrKeys(hidden, round, ['a', 'b']), hidden)
})

test('pruneHiddenPrKeys keeps every key while the configured accounts are unknown', () => {
  const hidden = ['acme/web#1']
  assert.equal(pruneHiddenPrKeys(hidden, { items: [], errors: [], fetched_accounts: ['a'] }, null), hidden)
})
