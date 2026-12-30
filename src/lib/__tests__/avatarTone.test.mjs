// Unit tests for lib/avatarTone.ts (initials avatars).
// Run: node --test src/lib/__tests__/avatarTone.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { AVATAR_TONES, avatarTone, initials } from '../avatarTone.ts'

test('initials', () => {
  assert.equal(initials('Nguyen Thai'), 'NT')
  assert.equal(initials('ken'), 'KE')
  assert.equal(initials('thai.nph'), 'TN')
  assert.equal(initials('  '), '?')
})

test('avatarTone is stable and one of AVATAR_TONES', () => {
  assert.equal(avatarTone('octocat'), avatarTone('octocat'))
  for (const key of ['', 'a', 'octocat', 'Nguyen Thai']) assert.ok(AVATAR_TONES.includes(avatarTone(key)))
})
