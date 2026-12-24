// UX-200: the controller composer's notices (paste saving, paste error, slash
// notice, selection problem) are live regions mounted for the composer's whole
// life: only their text changes, so a screen reader announces it. A notice
// raised again with the same text is cleared first and set again after a short
// pause (lib/liveAnnounce), so it is read again; a clear cancels that re-set.
// Run: node --test src/lib/__tests__/controllerLiveRegions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { runInNewContext } from 'node:vm'
import { announce, clearAnnouncement } from '../liveAnnounce.ts'
import { composerOwnedSlash } from '../../controller/composerOwnedSlash.ts'

const COMPOSER = readFileSync(new URL('../../controller/components/SessionComposer.vue', import.meta.url), 'utf8')

/** A top-level `function <name>(` … `}` block of the composer's script, as plain JS. */
function composerFn(name) {
  const m = COMPOSER.match(new RegExp(`^function ${name}\\([\\s\\S]*?^\\}`, 'm'))
  assert.ok(m, `SessionComposer.vue: function ${name} not found`)
  return stripTypeScriptTypes(m[0])
}

/** A fake Schedule: callbacks wait until `flush()`; a cancelled one never runs. */
function timers() {
  const queue = []
  return {
    queue,
    schedule: (cb, ms) => { const t = { cb, ms, live: true }; queue.push(t); return () => { t.live = false } },
    live: () => queue.filter((t) => t.live),
    flush: () => queue.splice(0).forEach((t) => t.live && t.cb()),
  }
}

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

/** runOwnedSlash sliced from the composer, with recorded 8 s timers. */
function slashRunner(f) {
  const tasks = []
  const slashHint = { value: '' }
  const run = runInNewContext(`${composerFn('runOwnedSlash')}\nrunOwnedSlash`, {
    t: (key) => `t:${key}`, slashHint, slashHintTimer: null, settingsBySlash: false, settingsOpen: { value: false },
    announce: (box, text) => announce(box, text, f.schedule), clearAnnouncement,
    setTimeout: (cb, ms) => { tasks.push({ cb, ms }); return tasks.length }, clearTimeout: () => {},
    nextTick: (fn) => fn(), settingsRoot: { value: null },
  })
  return { run, slashHint, tasks }
}

/** showPasteError sliced from the composer, with recorded 8 s timers. */
function pasteErrorShower(f) {
  const tasks = []
  const pasteError = { value: '' }
  const show = runInNewContext(`${composerFn('showPasteError')}\nshowPasteError`, {
    pasteError, pasteErrorTimer: null,
    announce: (box, text) => announce(box, text, f.schedule), clearAnnouncement,
    setTimeout: (cb, ms) => { tasks.push({ cb, ms }); return tasks.length }, clearTimeout: () => {},
  })
  return { show, pasteError, tasks }
}

const lastHide = (tasks) => tasks.filter((x) => x.ms === 8000).at(-1)

test('runOwnedSlash: the same notice twice is emptied, then read again after a short pause', () => {
  const f = timers()
  const { run, slashHint } = slashRunner(f)
  const effort = composerOwnedSlash('/effort', false)
  run(effort)
  assert.equal(slashHint.value, 't:controller.composer.slashEffort')
  run(effort)
  assert.equal(slashHint.value, '')
  f.flush()
  assert.equal(slashHint.value, 't:controller.composer.slashEffort')
})

test('showPasteError: the same error twice is emptied, then read again after a short pause', () => {
  const f = timers()
  const { show, pasteError } = pasteErrorShower(f)
  show('boom')
  assert.equal(pasteError.value, 'boom')
  show('boom')
  assert.equal(pasteError.value, '')
  f.flush()
  assert.equal(pasteError.value, 'boom')
})

test('runOwnedSlash: the 8 s clear while a re-set is pending keeps the notice cleared', () => {
  const f = timers()
  const { run, slashHint, tasks } = slashRunner(f)
  const effort = composerOwnedSlash('/effort', false)
  run(effort)
  run(effort)
  assert.equal(slashHint.value, '')
  lastHide(tasks).cb()
  assert.equal(slashHint.value, '')
  f.flush()
  assert.equal(slashHint.value, '')
})

test('showPasteError: the 8 s clear while a re-set is pending keeps the error cleared', () => {
  const f = timers()
  const { show, pasteError, tasks } = pasteErrorShower(f)
  show('boom')
  show('boom')
  lastHide(tasks).cb()
  f.flush()
  assert.equal(pasteError.value, '')
})

test('submit: an accepted send while re-sets are pending keeps both notices cleared', () => {
  const f = timers()
  const slashHint = { value: '' }
  const pasteError = { value: '' }
  for (const [box, text] of [[slashHint, 'X'], [pasteError, 'E']]) {
    announce(box, text, f.schedule)
    announce(box, text, f.schedule)
  }
  assert.deepEqual([slashHint.value, pasteError.value, f.live().length], ['', '', 2])
  const emitted = []
  const submit = runInNewContext(`${composerFn('submit')}\nsubmit`, {
    composerOwnedSlash, props: { running: false, engine: 'claude' }, effortChoices: { value: null }, runOwnedSlash: () => {},
    primaryDisabled: { value: false }, text: { value: 'fix the bug' }, pendingImages: { value: [] }, pendingFiles: { value: [] },
    pendingFileData: new Map(), collectMentions: () => [], emit: (...args) => emitted.push(args), nextTick: () => {}, autoResize: () => {},
    pasteError, slashHint, mentionOpen: { value: false }, slashOpen: { value: false }, clearAnnouncement,
  })
  submit()
  emitted[0][1].accept()
  f.flush()
  assert.deepEqual([slashHint.value, pasteError.value], ['', ''])
})

test('unmount: the composer cancels both pending re-sets', () => {
  for (const name of ['slashHint', 'pasteError']) {
    assert.match(COMPOSER, new RegExp(`onUnmounted\\(\\(\\) => \\{[^}]*clearAnnouncement\\(${name}\\)`), name)
  }
})
