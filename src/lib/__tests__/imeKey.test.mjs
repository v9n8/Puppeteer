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

// A held Enter repeats keydown (CA-R15): the composers must send once.
for (const [file, name, action] of [
  ['components/sessions/useRunComposer.ts', 'onComposerKeydown', 'handleSendFollowUp()'],
  ['controller/components/SessionComposer.vue', 'onKeydown', 'submit()'],
]) {
  test(`${name} in ${file} ignores a repeated Enter before sending`, () => {
    const body = handlerBody(file, name)
    const send = body.indexOf("=== 'Enter' && !e.shiftKey")
    assert.notEqual(send, -1, 'no send branch')
    const branch = body.slice(send)
    const repeat = branch.indexOf('e.repeat')
    assert.ok(repeat !== -1, 'no e.repeat check in the send branch')
    assert.ok(repeat < branch.indexOf(action), `e.repeat must be checked before ${action}`)
  })
}

function fakeEnter(ime, repeat = false) {
  return { isComposing: ime, keyCode: 13, repeat, prevented: false, preventDefault() { this.prevented = true } }
}

test('enterUnlessIme acts once on a held Enter but still takes the repeats', () => {
  const e = fakeEnter(false, true)
  let runs = 0
  enterUnlessIme(e, () => runs++)
  assert.equal(runs, 0)
  // Taken, so a held Enter in a textarea site adds no newlines either.
  assert.equal(e.prevented, true)
})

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
/** `@keydown.<key>="…"` and its keyup / keypress forms, any other modifiers. */
const keyListener = (key) => new RegExp(`@key(down|up|press)(?:\\.[a-z]+)*\\.${key}(?:\\.[a-z]+)*="([^"]*)"`, 'g')
const TEXT_FIELD = /^(input|textarea|Input|Textarea)$/

/**
 * Line of each `key` (Enter, Esc) listener on a text field that does not check
 * for IME. A keyup / keypress listener always counts: the keyup of the key that
 * confirms or cancels IME text looks like a plain key, so only keydown can be
 * guarded.
 */
function unguardedKeyLines(source, key = 'enter') {
  const out = []
  for (const tag of source.matchAll(OPEN_TAG)) {
    if (!TEXT_FIELD.test(tag[1])) continue
    const attrsAt = tag.index + 1 + tag[1].length
    for (const m of tag[2].matchAll(keyListener(key))) {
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
    for (const line of unguardedKeyLines(readFileSync(file, 'utf8'))) out.push(`${relative(root, file)}:${line}`)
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
  assert.deepEqual(unguardedKeyLines(src), [1, 3, 4, 5])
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
  assert.deepEqual(unguardedKeyLines(src), [4])
})

test('every Enter listener on a text field skips IME confirmation', () => {
  assert.deepEqual(unguardedEnterFields(SRC), [])
})

test('the scanner flags unguarded and keyup Esc listeners on text fields', () => {
  const src = [
    '<input @keydown.esc="go" />',
    '<Input @keydown.esc="!isImeKey($event) && go()" />',
    '<input @keyup.esc="go" />',
    '<Input @keydown.enter="go" />',
  ].join('\n')
  assert.deepEqual(unguardedKeyLines(src, 'esc'), [1, 3])
})

// The Esc that cancels an IME composition must not also drop the draft (CA-R15).
for (const file of [
  'views/SessionSearchView.vue',
  'components/sessions/RunSessionRail.vue',
  'components/sessions/RunWorkerSidebar.vue',
]) {
  test(`Esc on the text fields of ${file} skips IME cancellation`, () => {
    assert.deepEqual(unguardedKeyLines(readFileSync(SRC + file, 'utf8'), 'esc'), [])
  })
}
