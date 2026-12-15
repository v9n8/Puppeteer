// Which quote sets a live timeline names that the loaded rows don't have yet
// (a steer's record that arrived from the backend, a late ACK, another window):
// each is asked for once. Run: node --test src/lib/__tests__/quoteSetRefresh.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { unseenQuoteSets } from '../quoteSetRefresh.ts'

const user = (quoteSet, extra = {}) => ({ kind: 'user', text: 'hi', ...(quoteSet ? { quoteSet } : {}), ...extra })

test('a set no loaded row has is returned, once', () => {
  const asked = new Set()
  const entries = [user('s1'), { kind: 'text', text: 'a' }]
  assert.deepEqual(unseenQuoteSets(entries, new Map(), asked), ['s1'])
  assert.deepEqual(unseenQuoteSets(entries, new Map(), asked), [])
})

test('a set the loaded rows already have is not asked for', () => {
  assert.deepEqual(unseenQuoteSets([user('s1')], new Map([['s1', {}]]), new Set()), [])
})

test('entries without a set, and entries of other kinds, ask for nothing', () => {
  assert.deepEqual(unseenQuoteSets([user(), { kind: 'text', text: 'x', quoteSet: 's9' }], new Map(), new Set()), [])
})

test('the same unknown set on two entries is listed once; a later new set is listed on its own', () => {
  const asked = new Set()
  assert.deepEqual(unseenQuoteSets([user('s1'), user('s1', { steer: true })], new Map(), asked), ['s1'])
  assert.deepEqual(unseenQuoteSets([user('s1'), user('s2')], new Map(), asked), ['s2'])
})
