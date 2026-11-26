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
  ['components/settings/SettingsSearch.vue', 'onKeydown'],
  ['views/SessionSearchView.vue', 'onResultKey'],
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

// An opening tag: its name, then attributes whose quoted values may hold `<` or `>`.
const OPEN_TAG = /<([A-Za-z][\w-]*)((?:\s+[^\s"'<>/=]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'<>=`]+))?)*)\s*\/?>/g
const ENTER_LISTENER = /@key(down|up|press)(?:\.[a-z]+)*\.enter(?:\.[a-z]+)*="([^"]*)"/g
const TEXT_FIELD = /^(input|textarea|Input|Textarea)$/

/**
 * Line of each Enter listener on a text field that does not check for IME.
 * A keyup / keypress listener always counts: the keyup of the Enter that
 * confirms IME text looks like a plain Enter, so only keydown can be guarded.
 */
function unguardedEnterLines(source) {
  const out = []
  for (const tag of source.matchAll(OPEN_TAG)) {
    if (!TEXT_FIELD.test(tag[1])) continue
    const attrsAt = tag.index + 1 + tag[1].length
    for (const m of tag[2].matchAll(ENTER_LISTENER)) {
      if (m[1] === 'down' && /\b(enterUnlessIme|isImeKey)\(/.test(m[2])) continue
      out.push(source.slice(0, attrsAt + m.index).split('\n').length)
    }
  }
  return out
}

/** `path:line` of each unguarded Enter listener on a text field under `root`. */
function unguardedEnterFields(root) {
  const out = []
  for (const file of vueFiles(root)) {
    for (const line of unguardedEnterLines(readFileSync(file, 'utf8'))) out.push(`${relative(root, file)}:${line}`)
  }
  return out
}

test('the scanner flags unguarded and keyup Enter listeners on text fields only', () => {
  const src = [
    '<input @keydown.enter="go" />',
    '<Input @keydown.enter="enterUnlessIme($event, go)" />',
    '<Input @keyup.enter="go" />',
    '<textarea @keyup.enter="enterUnlessIme($event, go)"></textarea>',
    '<Textarea @keypress.enter="go" />',
    '<div role="button" @keyup.enter="go">',
    '<Input @keydown.esc="go" />',
  ].join('\n')
  assert.deepEqual(unguardedEnterLines(src), [1, 3, 4, 5])
})

test('the scanner finds the tag when an earlier attribute holds a < or >', () => {
  const src = [
    '<Input',
    '  :disabled="n < 1"',
    '  :class="a > b ? \'x\' : \'y\'"',
    '  @keyup.enter="go"',
    '/>',
    '<Button :disabled="n < 1" @keydown.enter="go" />',
  ].join('\n')
  assert.deepEqual(unguardedEnterLines(src), [4])
})

test('every Enter listener on a text field skips IME confirmation', () => {
  assert.deepEqual(unguardedEnterFields(SRC), [])
})
