// Unit tests for lib/imeKey.ts: an Enter that confirms IME text is not a send (CA-15).
// Run: node --test src/lib/__tests__/imeKey.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { enterUnlessIme, isImeKey } from '../imeKey.ts'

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

function fakeEnter(ime) {
  return { isComposing: ime, keyCode: 13, prevented: false, preventDefault() { this.prevented = true } }
}

test('enterUnlessIme runs the action on a plain Enter and takes the key', () => {
  const e = fakeEnter(false)
  let runs = 0
  enterUnlessIme(e, () => runs++)
  assert.equal(runs, 1)
  assert.equal(e.prevented, true)
})

test('enterUnlessIme leaves a confirming IME Enter to the input method', () => {
  const e = fakeEnter(true)
  let runs = 0
  enterUnlessIme(e, () => runs++)
  assert.equal(runs, 0)
  assert.equal(e.prevented, false)
})

function* vueFiles(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) yield* vueFiles(p)
    else if (p.endsWith('.vue')) yield p
  }
}

/** `path:line` of each Enter listener on a text field that does not check for IME. */
function unguardedEnterFields(root) {
  const out = []
  for (const file of vueFiles(root)) {
    const s = readFileSync(file, 'utf8')
    for (const m of s.matchAll(/@keydown(?:\.[a-z]+)*\.enter(?:\.[a-z]+)*="([^"]*)"/g)) {
      const tagStart = s.lastIndexOf('<', m.index)
      const tag = (s.slice(tagStart + 1).match(/^[A-Za-z][\w-]*/) || [''])[0]
      if (!/^(input|textarea|Input|Textarea)$/.test(tag)) continue
      if (/\b(enterUnlessIme|isImeKey)\(/.test(m[1])) continue
      out.push(`${relative(root, file)}:${s.slice(0, m.index).split('\n').length}`)
    }
  }
  return out
}

test('every Enter listener on a text field skips IME confirmation', () => {
  assert.deepEqual(unguardedEnterFields(SRC), [])
})
