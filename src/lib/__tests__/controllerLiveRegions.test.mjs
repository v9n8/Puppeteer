// UX-200: the controller composer's notices (paste saving, paste error, slash
// notice, selection problem) are live regions mounted for the composer's whole
// life: only their text changes, so a screen reader announces it. A notice
// raised again with the same text is cleared first and set on the next frame,
// so it is read again.
// Run: node --test src/lib/__tests__/controllerLiveRegions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { runInNewContext } from 'node:vm'
import { announce } from '../../controller/liveNotice.ts'
import { composerOwnedSlash } from '../../controller/composerOwnedSlash.ts'

const COMPOSER = readFileSync(new URL('../../controller/components/SessionComposer.vue', import.meta.url), 'utf8')

/** A top-level `function <name>(` … `}` block of the composer's script, as plain JS. */
function composerFn(name) {
  const m = COMPOSER.match(new RegExp(`^function ${name}\\([\\s\\S]*?^\\}`, 'm'))
  assert.ok(m, `SessionComposer.vue: function ${name} not found`)
  return stripTypeScriptTypes(m[0])
}

/** A fake requestAnimationFrame: callbacks wait until `flush()`. */
function frames() {
  const queue = []
  return { queue, frame: (cb) => queue.push(cb), flush: () => queue.splice(0).forEach((cb) => cb()) }
}

test('announce: a new text is set at once, the same text again is cleared and set on the next frame', () => {
  const f = frames()
  const box = { value: '' }
  announce(box, 'X', f.frame)
  assert.equal(box.value, 'X')
  assert.equal(f.queue.length, 0)
  announce(box, 'X', f.frame)
  assert.equal(box.value, '')
  assert.equal(f.queue.length, 1)
  f.flush()
  assert.equal(box.value, 'X')
  announce(box, 'Y', f.frame)
  assert.equal(box.value, 'Y')
  assert.equal(f.queue.length, 0)
})

test('announce: a notice set before the frame is not overwritten', () => {
  const f = frames()
  const box = { value: 'X' }
  announce(box, 'X', f.frame)
  box.value = 'Z'
  f.flush()
  assert.equal(box.value, 'Z')
})

test('the template: the four notices stay mounted, sr-only and empty-spaced when they have no text', () => {
  const regions = [...COMPOSER.matchAll(/<p\b([^>]*role="(?:status|alert)"[^>]*)>([\s\S]*?)<\/p>/g)]
  const expected = [
    ['pasteSaving', 'status', 'text-muted-foreground'],
    ['pasteError', 'alert', 'text-destructive'],
    ['slashHint', 'status', 'text-info'],
    ['selectionHint', 'status', 'text-warning'],
  ]
  assert.equal(regions.length, expected.length, 'the composer has exactly four live regions')
  regions.forEach(([, attrs, body], i) => {
    const [name, role, colour] = expected[i]
    assert.doesNotMatch(attrs, /v-if|v-show/, `${name} is not always mounted`)
    assert.match(attrs, new RegExp(`role="${role}"`), name)
    assert.match(attrs, new RegExp(`:class="${name}\\b[^"?]*\\? 'mb-2 text-2xs ${colour}' : 'sr-only'"`), name)
    assert.match(body, new RegExp(`\\{\\{ ${name}\\b`), `${name} text is not inside its region`)
  })
})

test('runOwnedSlash: the same notice twice is emptied, then read again on the next frame', () => {
  const f = frames()
  const slashHint = { value: '' }
  const run = runInNewContext(`${composerFn('runOwnedSlash')}\nrunOwnedSlash`, {
    t: (key) => `t:${key}`, slashHint, slashHintTimer: null, settingsBySlash: false, settingsOpen: { value: false },
    announce: (box, text) => announce(box, text, f.frame),
    setTimeout: () => 1, clearTimeout: () => {}, nextTick: (fn) => fn(), settingsRoot: { value: null },
  })
  const effort = composerOwnedSlash('/effort', false)
  run(effort)
  assert.equal(slashHint.value, 't:controller.composer.slashEffort')
  run(effort)
  assert.equal(slashHint.value, '')
  f.flush()
  assert.equal(slashHint.value, 't:controller.composer.slashEffort')
})

test('showPasteError: the same error twice is emptied, then read again on the next frame', () => {
  const f = frames()
  const pasteError = { value: '' }
  const show = runInNewContext(`${composerFn('showPasteError')}\nshowPasteError`, {
    pasteError, pasteErrorTimer: null,
    announce: (box, text) => announce(box, text, f.frame),
    setTimeout: () => 1, clearTimeout: () => {},
  })
  show('boom')
  assert.equal(pasteError.value, 'boom')
  show('boom')
  assert.equal(pasteError.value, '')
  f.flush()
  assert.equal(pasteError.value, 'boom')
})
