// Unit tests for lib/appLaunch.ts: telling a new app launch from a reload of
// the window, through a sessionStorage flag (a reload keeps it, a restart of
// the app starts with an empty sessionStorage).
// Run: node --test src/lib/__tests__/appLaunch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isNewAppLaunch } from '../appLaunch.ts'

const sessionOf = (entries = []) => {
  const m = new Map(entries)
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => { m.set(k, String(v)) } }
}

test('the first load after the app starts is a new launch', () => {
  assert.equal(isNewAppLaunch(sessionOf()), true)
})

test('a reload of the window (same sessionStorage) is not a new launch', () => {
  const session = sessionOf()
  isNewAppLaunch(session)
  assert.equal(isNewAppLaunch(session), false)
})

test('a sessionStorage that cannot be used is not taken as a new launch', (t) => {
  t.mock.method(console, 'warn', () => {})
  const broken = { getItem: () => { throw new Error('denied') }, setItem: () => { throw new Error('denied') } }
  assert.equal(isNewAppLaunch(broken), false)
})
