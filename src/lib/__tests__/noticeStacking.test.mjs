// UX-160 (was CA-45): a new release is offered in one dialog, not a corner toast;
// toasts stay above dialogs so the What's new toast is never hidden by it.
// Also: a failed tool-record scan leaves a trace in the console.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/noticeStacking.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('the update popup is a scrolling Modal with a text-only body and the three offer buttons', () => {
  const src = read('components/UpdateDialog.vue')
  assert.match(src, /<Modal\b[^>]*\bscroll-body\b/, 'a Modal whose body scrolls under a fixed footer')
  assert.doesNotMatch(src, /v-html|innerHTML/, 'notes are text, never HTML')
  for (const key of ['update.updateNow', 'update.remindLater', 'update.skip']) {
    assert.ok(src.includes(`'${key}'`), `offer label ${key}`)
  }
  assert.match(src, /tabindex="0"/, 'the notes area takes focus')
  assert.match(src, /@close="close"/, 'Esc and the close control are Remind me later')
  assert.match(src, /:dismiss-on-overlay="false"/, 'a stray click outside does not dismiss')
})

test('the popup is mounted in the main window only, never in a remote-desktop window', () => {
  const app = read('App.vue')
  assert.match(app, /<UpdateDialog v-if="[^"]*!isRemoteMode\(\)[^"]*"\s*\/>/)
  assert.equal(app.match(/<UpdateDialog\b/g).length, 1, 'one mount')
  assert.doesNotMatch(app, /UpdateNotifier/)
  assert.equal(existsSync(new URL('../../components/UpdateNotifier.vue', import.meta.url)), false, 'the corner toast is gone')
})

test('an offer waits behind another dialog and is looked at again each second', () => {
  const src = read('components/UpdateDialog.vue')
  assert.match(src, /hasOpenModal\(\)/)
  assert.match(src, /visibleInterval\(tryOpen, 1000\)/)
})

test('toasts sit above the dialogs, so a toast never hides behind the update popup', () => {
  const toast = Number(read('components/ui/ToastHost.vue').match(/\bz-\[(\d+)\]/)?.[1])
  // lib/modalStack.ts: a dialog's z-index is 50 + its place in the stack.
  assert.ok(toast > 50 + 10, `ToastHost z-${toast} must clear a deep stack of dialogs`)
})

test('a failed tool-record scan is logged with its run id', () => {
  const src = read('components/sessions/useRunLog.ts')
  const fn = src.match(/async function loadHistoryToolEntries\(runId: string\) \{([\s\S]*?)\n {2}\}/)
  assert.ok(fn, 'loadHistoryToolEntries not found')
  assert.match(fn[1], /catch \((\w+)\) \{\s*console\.warn\([^)]*\brunId\b[^)]*\1\)/)
})

test('"Remind me later" outlives the dialog: the memory is module-scoped in the composable, not made in the component', () => {
  const dialog = read('components/UpdateDialog.vue')
  const composable = read('composables/useUpdateCheck.ts')
  // The dialog unmounts when app.auto_update is turned off and on; a Set made in its setup starts empty again
  // and the popup of the same version returns within the same app run.
  assert.doesNotMatch(dialog, /new Set\b/, 'the dialog keeps no memory of its own')
  assert.match(dialog, /\bremind\(key\)/, 'a close is remembered through the composable')
  const moduleScope = composable.slice(0, composable.indexOf('export function useUpdateCheck'))
  assert.match(moduleScope, /^const reminded = new Set<string>\(\)/m, 'one Set per webview, outside any function')
  assert.match(composable, /return \{[^}]*\breminded\b[^}]*\bremind\b/, 'exposed to the dialog')
  assert.doesNotMatch(composable, /localStorage|sessionStorage|invoke\('[a-z_]*remind/, 'memory only, never stored')
})
