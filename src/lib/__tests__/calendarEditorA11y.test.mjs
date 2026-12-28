// AG-35: a stray click on the dimmed overlay must not discard a half-typed
// Calendar event; Esc, the X and Cancel still close the editor.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/calendarEditorA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('the event editor ignores overlay clicks but still closes on Esc, X and Cancel', () => {
  const src = read('components/calendar/EventEditorModal.vue')
  const modal = src.match(/<Modal\b[^>]*>/)?.[0] ?? ''
  assert.match(modal, /:dismiss-on-overlay="false"/, 'a stray click outside does not dismiss')
  assert.match(modal, /@close="emit\('close'\)"/, 'Esc and the X still close')
  assert.match(src, /@click="emit\('close'\)">\{\{ t\('common\.cancel'\) \}\}/, 'Cancel still closes')
})
