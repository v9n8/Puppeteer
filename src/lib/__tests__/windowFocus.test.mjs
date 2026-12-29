// Run: node --test src/lib/__tests__/windowFocus.test.mjs
// One focusWindow for every pop-out window: unminimize -> show -> setFocus, and a
// window that is mid-teardown answers false instead of throwing.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { focusWindow } from '../windowFocus.ts'

const fakeWindow = (calls, failAt = null) => {
  const step = (name) => async () => {
    calls.push(name)
    if (name === failAt) throw new Error(`${name} failed`)
  }
  return { unminimize: step('unminimize'), show: step('show'), setFocus: step('setFocus') }
}

test('focusWindow unminimizes, shows, then focuses, and answers true', async () => {
  const calls = []
  assert.equal(await focusWindow(fakeWindow(calls)), true)
  assert.deepEqual(calls, ['unminimize', 'show', 'setFocus'])
})

test('focusWindow answers false without throwing when a step fails', async () => {
  const calls = []
  assert.equal(await focusWindow(fakeWindow(calls, 'show')), false)
  assert.deepEqual(calls, ['unminimize', 'show'])
})

const FILES = [
  'calendarWindow', 'prInboxWindow', 'settingsWindow',
  'statsWindow', 'itemWindow', 'sessionWindow',
]
for (const name of FILES) {
  test(`${name} uses the shared focusWindow`, () => {
    const code = readFileSync(new URL(`../${name}.ts`, import.meta.url), 'utf8')
    assert.doesNotMatch(code, /function focusWindow/)
    assert.match(code, /import \{ focusWindow \} from '@\/lib\/windowFocus'/)
  })
}
