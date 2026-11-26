// Unit tests for lib/imeKey.ts: an Enter that confirms IME text is not a send (CA-15).
// Run: node --test src/lib/__tests__/imeKey.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isImeKey } from '../imeKey.ts'

test('a key pressed while composing is an IME key', () => {
  assert.equal(isImeKey({ key: 'Enter', isComposing: true, keyCode: 13 }), true)
  // compositionend already fired, but the webview still reports 229.
  assert.equal(isImeKey({ key: 'Enter', isComposing: false, keyCode: 229 }), true)
})

test('a plain Enter or letter is not', () => {
  assert.equal(isImeKey({ key: 'Enter', isComposing: false, keyCode: 13 }), false)
  assert.equal(isImeKey({ key: 'a', isComposing: false, keyCode: 65 }), false)
})

const SRC = new URL('../../', import.meta.url).pathname

/** Source from `function <name>(` on; the first Enter branch after it is the handler's. */
function handlerBody(file, name) {
  const s = readFileSync(SRC + file, 'utf8')
  const at = s.indexOf(`function ${name}(`)
  assert.notEqual(at, -1, `${file}: ${name} not found`)
  return s.slice(at)
}

for (const [file, name] of [
  ['components/sessions/useRunComposer.ts', 'onComposerKeydown'],
  ['controller/components/SessionComposer.vue', 'onKeydown'],
]) {
  test(`${name} in ${file} bails out on an IME key before any Enter branch`, () => {
    const body = handlerBody(file, name)
    const guard = body.indexOf('isImeKey(e)')
    const enter = body.indexOf("=== 'Enter'")
    assert.ok(guard !== -1, 'no isImeKey(e) guard')
    assert.ok(enter !== -1, 'no Enter branch')
    assert.ok(guard < enter, 'isImeKey(e) must come before the first Enter branch')
  })
}
