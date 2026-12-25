// Source checks for components/ui/ToastHost.vue: the toast body no longer closes
// on click (text stays selectable), errors are announced as alerts, every toast
// has a close button, the action button shows a focus ring, and hover / focus
// pause the timer.
// Run: node --test src/lib/__tests__/toastHost.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const host = readFileSync(new URL('../../components/ui/ToastHost.vue', import.meta.url), 'utf8')
const toastDiv = host.match(/<div\s+v-for="t in state\.items"[\s\S]*?>/)?.[0] ?? ''

test('toast body does not close on click and keeps a text cursor', () => {
  assert.ok(toastDiv, 'toast element found')
  assert.doesNotMatch(host, /@click="dismiss/)
  assert.doesNotMatch(toastDiv, /cursor-pointer/)
})

test('role follows the variant: alert for errors, status otherwise', () => {
  assert.match(toastDiv, /:role="t\.variant === 'error' \? 'alert' : 'status'"/)
  assert.doesNotMatch(toastDiv, /\srole="status"/)
})

test('hover and focus pause the toast, leaving resumes it', () => {
  assert.match(toastDiv, /@mouseenter="pause\(t\.id\)"/)
  assert.match(toastDiv, /@focusin="pause\(t\.id\)"/)
  assert.match(toastDiv, /@mouseleave="/)
  assert.match(toastDiv, /@focusout="/)
})

test('every toast has the close button', () => {
  const close = host.match(/<button\b[^>]*:aria-label="tr\('common\.close'\)"[^>]*>/)?.[0] ?? ''
  assert.ok(close, 'close button found')
  assert.doesNotMatch(close, /v-if=/)
})

test('action button has a keyboard focus ring', () => {
  const action = host.match(/<button\b[^>]*@click\.stop="runAction[^>]*>/)?.[0] ?? ''
  assert.ok(action, 'action button found')
  assert.match(action, /focus-visible:ring-2 focus-visible:ring-ring/)
})

test('the raw detail renders as a small selectable line under the message', () => {
  const detail = host.match(/<span\b[^>]*v-if="t\.detail"[^>]*>\{\{ t\.detail \}\}<\/span>/)?.[0] ?? ''
  assert.ok(detail, 'detail line found')
  for (const cls of ['text-2xs', 'text-muted-foreground', 'select-text']) assert.match(detail, new RegExp(cls))
})
