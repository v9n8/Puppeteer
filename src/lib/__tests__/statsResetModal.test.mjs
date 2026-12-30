// Stats "Reset usage statistics" dialog: rendered by the shared ui/Modal (role, Esc, modal stack),
// keeps the typed-RESET gate and the same i18n keys, and labels its input.
// Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/statsResetModal.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../views/StatsView.vue', import.meta.url), 'utf8')
const locale = (l) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${l}/stats.json`, import.meta.url), 'utf8'))

// The dialog is the <Modal ...> ... </Modal> slice that holds the reset title.
function dialog() {
  const title = src.indexOf('stats.resetModal.title')
  assert.ok(title > 0, 'reset title is used')
  const start = src.lastIndexOf('<Modal', title)
  assert.ok(start >= 0, 'reset title sits inside a <Modal>')
  const end = src.indexOf('</Modal>', title)
  assert.ok(end > start, '<Modal> is closed')
  return src.slice(start, end)
}

test('the reset dialog is the shared Modal bound to showReset', () => {
  const d = dialog()
  assert.match(d, /:open="showReset"/)
  assert.match(d, /@close="showReset = false"/)
  assert.match(d, /size="sm"/)
  assert.match(src, /import \{[^}]*\bModal\b[^}]*\} from '@\/components\/ui'/)
  assert.doesNotMatch(src, /fixed inset-0/)
  assert.doesNotMatch(src, /@click\.self/)
})

test('the dialog keeps its i18n keys and no locale key is added or removed', () => {
  const d = dialog()
  for (const k of ['title', 'line1', 'irreversible', 'resetEverything']) {
    assert.ok(d.includes(`stats.resetModal.${k}`), k)
  }
  assert.match(d, /stats\.resetModal\.typeToConfirm', \{ word: 'RESET' \}/)
  assert.ok(d.includes('common.cancel'))
  const keys = ['irreversible', 'line1', 'resetEverything', 'title', 'typeToConfirm']
  for (const l of ['en', 'vi']) {
    assert.deepEqual(Object.keys(locale(l).resetModal).sort(), keys, l)
  }
})

test('the destructive button stays gated on the typed word', () => {
  const d = dialog()
  assert.match(d, /:disabled="resetConfirm !== 'RESET' \|\| resetting"/)
  assert.match(d, /@keydown\.enter="enterUnlessIme\(\$event, doReset\)"/)
  assert.match(src, /async function doReset\(\) \{\n  if \(resetConfirm\.value !== 'RESET'\) return/)
})

test('doReset ignores a second trigger while a reset is in flight', () => {
  // Enter in the field is not blocked by the disabled button.
  const start = src.indexOf('async function doReset()')
  assert.ok(start >= 0, 'doReset exists')
  const body = src.slice(start, src.indexOf('\n}\n', start))
  const guard = body.indexOf('if (resetting.value) return')
  assert.ok(guard >= 0, 'doReset returns early while resetting')
  assert.ok(guard < body.indexOf('resetting.value = true'), 'the guard runs before the flag is set')
})

test('the typed-word input has an associated label', () => {
  // FormField renders the <label for> and points it at the Input's own id.
  const d = dialog()
  assert.match(d, /<FormField :label="t\('stats\.resetModal\.typeToConfirm', \{ word: 'RESET' \}\)">\s*<Input\s+id="stats-reset-confirm"/)
})
