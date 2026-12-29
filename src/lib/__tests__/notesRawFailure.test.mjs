// The notes store keeps the raw rejection in `failure` next to the translated
// `error`, so a toast can still tell a feature refusal (`feature_disabled: …`)
// from any other failure and keep its "Turn on in Features" action. Static
// check: the repo has no Pinia store tests.
// Run: node --test src/lib/__tests__/notesRawFailure.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const store = read('stores/notes.ts')
const lines = store.split('\n')

test('every translated error assignment is followed by the raw failure', () => {
  const set = lines.flatMap((l, i) => (/^\s*error\.value = backendErrorText\(e, i18n\.global\.t\)$/.test(l) ? [i] : []))
  assert.equal(set.length, 9)
  for (const i of set) assert.match(lines[i + 1], /^\s*failure\.value = e$/, `line ${i + 1}`)
})

test('fetchNotes clears both and the store exports failure', () => {
  assert.match(store, /const failure = ref<unknown>\(null\)/)
  assert.match(store, /error\.value = null\n\s*failure\.value = null/)
  assert.match(store, /return \{[^}]*\berror, failure,/)
})

test('the notes write toasts pass the raw failure, not the translated error', () => {
  const calls = {
    'components/notes/RegularNoteCreate.vue': 1,
    'components/items/RegularNoteDetail.vue': 2,
  }
  for (const [rel, n] of Object.entries(calls)) {
    const src = read(rel)
    assert.equal(src.split('toastError(notes.failure, {').length - 1, n, rel)
    assert.ok(!src.includes('toastError(notes.error'), `${rel} still passes notes.error`)
  }
})
