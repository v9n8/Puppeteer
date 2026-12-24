// Unit tests for lib/imeKey.ts: an Enter that confirms IME text is not a send (CA-15).
// Run: node --test src/lib/__tests__/imeKey.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { enterUnlessIme, escUnlessIme, isImeKey } from '../imeKey.ts'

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
  ['components/sessions/useComposerKeys.ts', 'onComposerKeydown'],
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
  ['components/sessions/useComposerKeys.ts', 'onComposerKeydown', 'handleSendFollowUp()'],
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

test('escUnlessIme leaves a cancelling IME Esc to the input method', () => {
  const e = fakeEnter(true)
  let runs = 0
  escUnlessIme(e, () => runs++)
  assert.equal(runs, 0)
  assert.equal(e.prevented, false)
})

test('escUnlessIme runs the action on a plain Esc and takes the key', () => {
  const e = { ...fakeEnter(false), keyCode: 27 }
  let runs = 0
  escUnlessIme(e, () => runs++)
  assert.equal(runs, 1)
  assert.equal(e.prevented, true)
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
/** `@keydown.<key>="…"` and its keyup / keypress forms: event, modifier chain, handler. */
const keyListener = (key) =>
  new RegExp(`@key(down|up|press)((?:\\.[a-z]+)*\\.(?:${key})(?:\\.[a-z]+)*)="([^"]*)"`, 'g')
const ESC = 'esc|escape'
const TEXT_FIELD = /^(input|textarea|Input|Textarea)$/

/**
 * Line of each `key` (Enter, Esc) listener on a text field that does not check
 * for IME. A keyup / keypress listener always counts: the keyup of the key that
 * confirms or cancels IME text looks like a plain key, so only keydown can be
 * guarded. A `.prevent` modifier counts too: it runs before the handler's
 * check and takes the key from the input method (`.stop` does not).
 */
function unguardedKeyLines(source, key = 'enter') {
  const out = []
  for (const tag of source.matchAll(OPEN_TAG)) {
    if (!TEXT_FIELD.test(tag[1])) continue
    const attrsAt = tag.index + 1 + tag[1].length
    for (const m of tag[2].matchAll(keyListener(key))) {
      const guarded = /\b(enterUnlessIme|escUnlessIme|isImeKey)\(/.test(m[3])
      if (m[1] === 'down' && guarded && !m[2].includes('.prevent')) continue
      out.push(source.slice(0, attrsAt + m.index).split('\n').length)
    }
  }
  return out
}

/** `path:line` of each unguarded `key` listener on a text field under `root`. */
function unguardedKeyFields(root, key) {
  const out = []
  for (const file of vueFiles(root)) {
    for (const line of unguardedKeyLines(readFileSync(file, 'utf8'), key)) out.push(`${relative(root, file)}:${line}`)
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
  assert.deepEqual(unguardedKeyFields(SRC, 'enter'), [])
})

test('the scanner flags unguarded, keyup and .prevent Esc listeners on text fields', () => {
  const src = [
    '<input @keydown.esc="go" />',
    '<Input @keydown.esc="!isImeKey($event) && go()" />',
    '<input @keyup.esc="go" />',
    '<Input @keydown.enter="go" />',
    '<input @keydown.escape="go" />',
    '<Input @keydown.esc.prevent="escUnlessIme($event, go)" />',
    '<textarea @keydown.esc.stop="escUnlessIme($event, go)" />',
    '<div @keydown.esc.prevent="go">',
  ].join('\n')
  assert.deepEqual(unguardedKeyLines(src, ESC), [1, 3, 5, 6])
})

test('the scanner flags an Enter listener whose .prevent runs before the guard', () => {
  assert.deepEqual(unguardedKeyLines('<Input @keydown.enter.prevent="enterUnlessIme($event, go)" />'), [1])
})

// The Esc that cancels an IME composition must not also close or clear the field (CA-R15, CA-R16).
test('every Esc listener on a text field skips IME cancellation', () => {
  assert.deepEqual(unguardedKeyFields(SRC, ESC), [])
})

// That Esc also bubbles on to every script handler above the field: the shared window
// listeners of Modal / Drawer / useEscapeClose and a component's own Escape branches.
// None of them may close or clear on it (CA-R20).
const ESC_CHECK = /[=!]==\s*'Escape'|case 'Escape'/g
const HANDLER_START = /\bfunction\s+[\w$]+\s*\(|=>\s*\{/g
const IME_GUARD = /isImeKey\(|isComposing\s*\|\|\s*[\w$]+\.keyCode\s*===\s*229/

/** Line of each Escape check whose handler has no IME guard up to the end of that line. */
function unguardedEscHandlerLines(source) {
  const out = []
  for (const m of source.matchAll(ESC_CHECK)) {
    let start = 0
    for (const h of source.slice(0, m.index).matchAll(HANDLER_START)) start = h.index
    const lineEnd = source.indexOf('\n', m.index)
    if (!IME_GUARD.test(source.slice(start, lineEnd === -1 ? undefined : lineEnd))) {
      out.push(source.slice(0, m.index).split('\n').length)
    }
  }
  return out
}

test('the handler scanner wants an IME guard before or on the Escape line', () => {
  const src = [
    'function a(e) {',
    "  if (e.key === 'Escape') close()",
    '}',
    'function b(e) {',
    '  if (isImeKey(e)) return',
    "  if (e.key === 'Escape') close()",
    '}',
    'function c(e) {',
    "  if (e.key !== 'Escape' || isImeKey(e)) return",
    '}',
    'function d(e) {',
    "  if (e.key === 'Enter' && !e.isComposing) save()",
    "  else if (e.key === 'Escape') cancel()",
    '}',
    'const f = (e) => {',
    '  if (e.isComposing || e.keyCode === 229) return',
    '  switch (e.key) {',
    "    case 'Escape': close()",
    '  }',
    '}',
  ].join('\n')
  assert.deepEqual(unguardedEscHandlerLines(src), [2, 13])
})

for (const file of ['components/ui/Modal.vue', 'components/ui/Drawer.vue', 'components/ui/ContextMenu.vue', 'composables/useEscapeClose.ts']) {
  test(`${file} leaves an IME-cancelling Esc alone`, () => {
    assert.deepEqual(unguardedEscHandlerLines(readFileSync(SRC + file, 'utf8')), [])
  })
}

test('every Escape branch in a component with a text field skips IME cancellation', () => {
  const found = []
  for (const path of vueFiles(SRC)) {
    const source = readFileSync(path, 'utf8')
    const template = source.slice(Math.max(0, source.indexOf('<template')))
    if (!/<(input|textarea|Input|Textarea)[\s/>]/.test(template)) continue
    for (const line of unguardedEscHandlerLines(source)) found.push(`${relative(SRC, path)}:${line}`)
  }
  assert.deepEqual(found, [])
})
