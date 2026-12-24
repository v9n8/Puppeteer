// Esc on an open select list / menu / pinned tip inside a dialog closes only
// that popup: the Modal behind it and the text typed in it stay. Modal closes
// on a window keydown, so each popup must stop the Esc it takes.
// Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/escapeInModal.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

test('AppSelect leaves Esc to useEscapeClose', () => {
  const src = read('../../components/AppSelect.vue')
  assert.match(src, /import \{ useEscapeClose \} from '@\/composables\/useEscapeClose'/)
  assert.match(src, /useEscapeClose\(isOpen\)/)
  const onKeydown = src.match(/function onKeydown\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/)
  assert.ok(onKeydown, 'onKeydown not found')
  assert.doesNotMatch(onKeydown[1], /'Escape'/, 'the bubbling handler must not close on Esc')
})

test('DropdownMenu stops the Esc that closes it', () => {
  const src = read('../../components/ui/DropdownMenu.vue')
  const branch = src.match(/if \([^)]*pressed === 'Escape'[^)]*\) \{([\s\S]*?)\}/)
  assert.ok(branch, 'Escape branch not found')
  assert.match(branch[1], /stopPropagation\(\)/)
  assert.match(branch[1], /closeToTrigger\(\)/)
})

test('InfoTip stops the Esc that closes a pinned tip', () => {
  const src = read('../../components/ui/InfoTip.vue')
  const onKeydown = src.match(/function onKeydown\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/)
  assert.ok(onKeydown, 'onKeydown not found')
  assert.match(onKeydown[1], /pinned\.value[\s\S]*stopPropagation\(\)/)
})
