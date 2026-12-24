// UX-195: on the remote controller `/model` and `/effort` are never sent, on
// either engine. `/model` opens the run-settings popover on its model select,
// `/effort` shows a one-line notice; a palette pick does the same and inserts
// nothing. The name lists are built here, so this does not depend on the Host's
// or the engine's list.
// UX-200: on a Codex run `/init`, `/clear`, `/usage` are stopped the same way
// (the text stays, as on the desktop) and the palette does not offer them.
// UX-211: in a new session with an Effort select, `/effort` opens the popover on it.
// Run: node --test src/lib/__tests__/controllerOwnedSlash.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { runInNewContext } from 'node:vm'
import { composerOwnedSlash, paletteKeyAction, paletteSlashNames } from '../../controller/composerOwnedSlash.ts'
import { announce, clearAnnouncement } from '../liveAnnounce.ts'
import { pickSlashCommand } from '../slashPalette.ts'
import { visibleSlashCommands } from '../cliSlashHidden.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const COMPOSER = read('../../controller/components/SessionComposer.vue')

/** A top-level `function <name>(` … `}` block of the composer's script, as plain JS. */
function composerFn(name) {
  const m = COMPOSER.match(new RegExp(`^function ${name}\\([\\s\\S]*?^\\}`, 'm'))
  assert.ok(m, `SessionComposer.vue: function ${name} not found`)
  return stripTypeScriptTypes(m[0])
}

test('composerOwnedSlash: only a leading /model or /effort word is taken', () => {
  const cmd = (text) => composerOwnedSlash(text, false)?.cmd ?? null
  assert.deepEqual(
    ['/model', '/model sonnet', '  /effort high ', '/models', '/usage', 'hãy /model'].map(cmd),
    ['model', 'model', 'effort', null, null, null],
  )
})

test('composerOwnedSlash: /model opens the settings (locked mid-turn), /effort only explains', () => {
  assert.deepEqual(composerOwnedSlash('/model', false), { cmd: 'model', openSettings: true, hintKey: 'controller.composer.slashModel' })
  assert.deepEqual(composerOwnedSlash('/model sonnet', true), { cmd: 'model', openSettings: true, hintKey: 'controller.composer.slashModelRunning' })
  for (const running of [false, true]) {
    assert.deepEqual(composerOwnedSlash('/effort high', running), { cmd: 'effort', openSettings: false, hintKey: 'controller.composer.slashEffort' })
  }
})

test('composerOwnedSlash: in a new session with an Effort select, /effort opens it', () => {
  const draft = { cmd: 'effort', openSettings: true, focus: 'effort', hintKey: 'controller.composer.slashEffortDraft' }
  for (const engine of ['claude', 'codex']) {
    assert.deepEqual(composerOwnedSlash('/effort', false, engine, true), draft, engine)
    assert.deepEqual(composerOwnedSlash('/effort high', false, engine, true), draft, engine)
    // A started run, or a draft model without effort: the notice only.
    for (const running of [false, true]) {
      assert.deepEqual(composerOwnedSlash('/effort', running, engine, false), { cmd: 'effort', openSettings: false, hintKey: 'controller.composer.slashEffort' })
    }
  }
  // /model does not care about the Effort select.
  assert.deepEqual(composerOwnedSlash('/model', false, 'claude', true), { cmd: 'model', openSettings: true, hintKey: 'controller.composer.slashModel' })
})

test('paletteKeyAction: a typed /model or /effort beats another highlighted row', () => {
  assert.equal(paletteKeyAction('Enter', '/model', 'model-x'), 'pass')
  assert.equal(paletteKeyAction('Tab', '/model', 'model-x'), 'close')
  // Codex lists neither word, so a skill that fuzzy-matches it is highlighted.
  assert.equal(paletteKeyAction('Enter', '/effort', 'skill:effort'), 'pass')
  assert.equal(paletteKeyAction('Enter', '/mo', 'model'), 'pick')
  assert.equal(paletteKeyAction('Tab', '/model', 'model'), 'pick')
  assert.equal(paletteKeyAction('Enter', '/rev', 'review'), 'pick')
})

function press(key, { draft = '/model', items = ['model-x'], shiftKey = false } = {}) {
  const picks = [], sent = []
  let prevented = false
  const slashOpen = { value: true }
  const onKeydown = runInNewContext(`${composerFn('onKeydown')}\nonKeydown`, {
    isImeKey: () => false, paletteKeyAction,
    slashOpen, slashItems: { value: items }, slashIndex: { value: 0 },
    textAndCaret: () => ({ value: draft, caret: draft.length }),
    selectSlash: (cmd) => picks.push(cmd), submit: () => sent.push('submit'),
    mentionOpen: { value: false }, mentionItems: { value: [] }, mentionIndex: { value: 0 }, selectMention: () => {},
  })
  onKeydown({ key, shiftKey, repeat: false, isComposing: false, keyCode: 13, preventDefault: () => { prevented = true } })
  return { picks, sent, prevented, slashOpen: slashOpen.value }
}

test('the composer keys: Enter on a typed /model sends it on, Tab only closes, Shift+Enter adds a newline', () => {
  assert.deepEqual(press('Enter'), { picks: [], sent: ['submit'], prevented: true, slashOpen: false })
  assert.deepEqual(press('Tab'), { picks: [], sent: [], prevented: true, slashOpen: false })
  assert.deepEqual(press('Enter', { shiftKey: true }), { picks: [], sent: [], prevented: false, slashOpen: false })
  assert.deepEqual(press('Enter', { draft: '/effort', items: ['skill:effort'] }), { picks: [], sent: ['submit'], prevented: true, slashOpen: false })
})

test('the composer keys: the highlighted row is still picked otherwise', () => {
  assert.deepEqual(press('Enter', { draft: '/mo', items: ['model'] }), { picks: ['model'], sent: [], prevented: true, slashOpen: true })
  assert.deepEqual(press('Enter', { draft: '/model', items: ['model'] }), { picks: ['model'], sent: [], prevented: true, slashOpen: true })
  assert.deepEqual(press('Tab', { draft: '/rev', items: ['review'] }), { picks: ['review'], sent: [], prevented: true, slashOpen: true })
})

function pick(draft, name, { caret = draft.length, running = false, effort = false } = {}) {
  const actions = []
  const text = { value: draft }
  const slashOpen = { value: true }
  const selectSlash = runInNewContext(`${composerFn('selectSlash')}\nselectSlash`, {
    textAndCaret: () => ({ value: text.value, caret }),
    pickSlashCommand, composerOwnedSlash, props: { running }, effortChoices: { value: effort ? {} : null },
    slashQuery: { value: draft.slice(1, caret) }, slashOpen, text,
    runOwnedSlash: (a) => actions.push(a), composerEl: { value: null }, nextTick: (fn) => fn(),
  })
  selectSlash(name)
  return { text: text.value, actions, slashOpen: slashOpen.value }
}

test('a palette pick of model / effort acts at once and inserts nothing', () => {
  const model = pick('/mo', 'model')
  assert.deepEqual([model.text, model.slashOpen, model.actions.map((a) => a.cmd)], ['', false, ['model']])
  // Only the command token goes; the prompt after the caret stays.
  assert.deepEqual(pick('/mo fix it', 'model', { caret: 3 }).text, 'fix it')
  const effort = pick('/eff', 'effort', { running: true })
  assert.deepEqual([effort.text, effort.actions], ['', [{ cmd: 'effort', openSettings: false, hintKey: 'controller.composer.slashEffort' }]])
  const draft = pick('/eff', 'effort', { effort: true })
  assert.deepEqual([draft.text, draft.actions], ['', [{ cmd: 'effort', openSettings: true, focus: 'effort', hintKey: 'controller.composer.slashEffortDraft' }]])
})

test('a click on another row still inserts that row', () => {
  const click = pick('/model', 'model-x')
  assert.deepEqual([click.text, click.actions], ['/model-x', []])
})

function submitWith(draft, running, { hint = '', engine, effort = false } = {}) {
  const emitted = []
  const actions = []
  const text = { value: draft }
  const pendingImages = { value: [{ id: 'img-0', mime: 'image/png', data: 'AAAA', url: 'data:image/png;base64,AAAA' }] }
  const pendingFiles = { value: [{ id: 'file-0', name: 'a.txt', path: 'a.txt' }] }
  const pendingFileData = new Map([['file-0', { name: 'a.txt', mime: 'text/plain', data_base64: 'YQ==' }]])
  const slashHint = { value: hint }
  const submit = runInNewContext(`${composerFn('submit')}\nsubmit`, {
    composerOwnedSlash, props: { running, engine }, effortChoices: { value: effort ? {} : null }, runOwnedSlash: (a) => actions.push(a),
    primaryDisabled: { value: false }, text, pendingImages, pendingFiles, pendingFileData,
    collectMentions: () => [], emit: (...args) => emitted.push(args), nextTick: () => {}, autoResize: () => {},
    pasteError: { value: '' }, slashHint, mentionOpen: { value: false }, slashOpen: { value: false }, clearAnnouncement,
  })
  submit()
  return { emitted, actions, slashHint, text: text.value, images: pendingImages.value.length, files: pendingFiles.value.length, fileData: pendingFileData.size }
}

test('submit: a typed /model is not sent, even mid-turn; the attachments stay', () => {
  const r = submitWith('/model sonnet', true)
  assert.deepEqual(r.emitted, [])
  assert.deepEqual([r.text, r.images, r.files, r.fileData], ['', 1, 1, 1])
  assert.deepEqual(r.actions.map((a) => a.hintKey), ['controller.composer.slashModelRunning'])
  assert.deepEqual(submitWith('/effort', false).emitted, [])
  const draft = submitWith('/effort', false, { effort: true })
  assert.deepEqual([draft.emitted, draft.text, draft.actions.map((a) => a.hintKey)], [[], '', ['controller.composer.slashEffortDraft']])
})

test('submit: /usage and plain prompts are still sent', () => {
  const r = submitWith('/usage', false)
  assert.equal(r.emitted.length, 1)
  assert.equal(r.emitted[0][0], 'send')
  assert.equal(r.emitted[0][1].text, '/usage')
  assert.equal(r.emitted[0][1].attachments.length, 2)
  assert.deepEqual(r.actions, [])
  const body = COMPOSER.match(/^function submit\([\s\S]*?^\}/m)[0]
  const check = body.indexOf('composerOwnedSlash(')
  assert.notEqual(check, -1, 'submit does not check for /model or /effort')
  assert.ok(check < body.indexOf("emit('send'"), 'the check must come before the send')
})

test('submit: a sent turn clears the notice, only once the send is accepted', () => {
  const r = submitWith('fix the bug', false, { hint: 'old notice' })
  assert.equal(r.slashHint.value, 'old notice')
  r.emitted[0][1].accept()
  assert.equal(r.slashHint.value, '')
})

function runWith(action) {
  const tasks = []
  const selectors = []
  const focused = []
  const settingsOpen = { value: false }
  const slashHint = { value: '' }
  const tCalls = []
  const ctx = {
    t: (key, params) => { tCalls.push([key, params]); return `t:${key}` }, slashHint, announce, clearAnnouncement, slashHintTimer: null, settingsBySlash: false, settingsOpen,
    setTimeout: (cb, ms) => { tasks.push({ cb, ms }); return tasks.length }, clearTimeout: () => {},
    nextTick: (fn) => fn(),
    settingsRoot: { value: { querySelector: (sel) => { selectors.push(sel); return { focus: () => focused.push(sel) } } } },
  }
  runInNewContext(`${composerFn('runOwnedSlash')}\nrunOwnedSlash`, ctx)(action)
  return { tasks, selectors, focused, settingsOpen, slashHint, ctx, tCalls }
}

test('runOwnedSlash: /model opens the popover in a later task, then focuses the model select', () => {
  const r = runWith(composerOwnedSlash('/model', false))
  assert.equal(r.slashHint.value, 't:controller.composer.slashModel')
  // Still closed after the call: the palette mousedown reaching `document` in
  // this same event cannot close a popover that is not open yet.
  assert.equal(r.settingsOpen.value, false)
  const open = r.tasks.find((x) => x.ms === undefined || x.ms === 0)
  assert.ok(open, 'no deferred open')
  open.cb()
  assert.equal(r.settingsOpen.value, true)
  assert.equal(r.ctx.settingsBySlash, true)
  assert.deepEqual(r.focused, ['[data-controller-run-settings="model"] > button'])
  // The notice goes away by itself.
  const hide = r.tasks.find((x) => x.ms === 8000)
  hide.cb()
  assert.equal(r.slashHint.value, '')
})

test('runOwnedSlash: /effort only shows its notice', () => {
  const r = runWith(composerOwnedSlash('/effort', true))
  assert.equal(r.slashHint.value, 't:controller.composer.slashEffort')
  assert.deepEqual(r.tasks.map((x) => x.ms), [8000])
  assert.equal(r.settingsOpen.value, false)
  assert.deepEqual(r.selectors, [])
})

test('runOwnedSlash: /effort in a new session opens the popover on the Effort select', () => {
  const r = runWith(composerOwnedSlash('/effort', false, 'claude', true))
  assert.equal(r.slashHint.value, 't:controller.composer.slashEffortDraft')
  assert.equal(r.settingsOpen.value, false)
  r.tasks.find((x) => x.ms === undefined || x.ms === 0).cb()
  assert.equal(r.settingsOpen.value, true)
  assert.deepEqual(r.focused, ['[data-controller-run-settings="effort"] > button'])
  assert.ok(r.tasks.some((x) => x.ms === 8000), 'the notice does not go away by itself')
})

test('the template: the model select can take focus, the notice is info, closing gives focus back', () => {
  assert.match(COMPOSER, /<AppSelect\s+:model-value="shownPick"[^>]*data-controller-run-settings="model"/)
  // One live region for the composer's whole life: unmounting it when the
  // popover opens would drop the announcement, re-mounting it would repeat it.
  const hint = COMPOSER.match(/<p\b[^>]*role="status"[^>]*data-slash-hint[^>]*>/)
  assert.ok(hint, 'no slashHint live region')
  assert.doesNotMatch(hint[0], /v-if|v-show/, 'the slashHint live region is not always mounted')
  assert.match(hint[0], /:class="slashHint && !settingsOpen \? '[^']*text-info[^']*' : 'sr-only'"/)
  assert.doesNotMatch(hint[0], /text-destructive/)
  assert.match(COMPOSER, /watch\(settingsOpen,[\s\S]*?focusIfLost\(\(\) => composerEl\.value\)/)
})

test('the template: with the popover open, the notice sits at the top of it', () => {
  // The popover opens upward over the composer's notice line, so `/model`'s
  // notice (mid-turn: why the select is locked) must be readable inside it.
  const dialog = COMPOSER.match(/v-if="settingsOpen"\s+role="dialog"[^>]*>([\s\S]*?)controller\.composer\.modelSetting/)
  assert.ok(dialog, 'no run-settings dialog')
  const copy = dialog[1].match(/<p v-if="slashHint"[^>]*>\s*\{\{ slashHint \}\}/)
  assert.ok(copy, 'the dialog does not show slashHint above the model select')
  assert.match(copy[0], /text-info/)
  // Visual copy only: the composer line stays the one live region.
  assert.doesNotMatch(copy[0], /role=/)
  assert.match(copy[0], /aria-hidden="true"/)
})

test('i18n: every notice exists in en and vi', () => {
  const keys = [composerOwnedSlash('/model', false), composerOwnedSlash('/model', true), composerOwnedSlash('/effort', false), composerOwnedSlash('/effort', false, '', true)]
    .map((a) => a.hintKey)
  for (const lang of ['en', 'vi']) {
    const messages = JSON.parse(read(`../../i18n/locales/${lang}/controller.json`))
    for (const key of keys) {
      const value = key.split('.').slice(1).reduce((o, k) => o?.[k], messages)
      assert.equal(typeof value, 'string', `${lang} ${key}`)
      assert.ok(value.trim(), `${lang} ${key} is empty`)
    }
  }
})

test('composerOwnedSlash: on Codex only a leading /init, /clear or /usage word is stopped', () => {
  const cmd = (text) => composerOwnedSlash(text, false, 'codex')?.cmd ?? null
  assert.deepEqual(
    ['/usage', '/clear all', '  /init ', '/usages', 'please /usage', '/compact'].map(cmd),
    ['usage', 'clear', 'init', null, null, null],
  )
  // The text stays (nothing opens to replace it); the popover does not open.
  for (const running of [false, true]) {
    assert.deepEqual(composerOwnedSlash('/usage', running, 'codex'),
      { cmd: 'usage', openSettings: false, keepDraft: true, hintKey: 'run.codexSlashUnsupported' })
  }
})

test('composerOwnedSlash: Claude and an unknown engine still send /init, /clear, /usage', () => {
  for (const engine of ['claude', '', undefined]) {
    for (const text of ['/usage', '/clear', '/init']) assert.equal(composerOwnedSlash(text, false, engine), null, `${engine} ${text}`)
  }
})

test('submit: a Codex /usage is not sent; the text and the attachments stay', () => {
  const r = submitWith('/usage', false, { engine: 'codex' })
  assert.deepEqual(r.emitted, [])
  assert.deepEqual([r.text, r.images, r.files, r.fileData], ['/usage', 1, 1, 1])
  assert.deepEqual(r.actions.map((a) => a.hintKey), ['run.codexSlashUnsupported'])
  const run = runWith(r.actions[0])
  assert.equal(run.slashHint.value, 't:run.codexSlashUnsupported')
  // The params object comes from the vm context: compare its value, not its prototype.
  assert.deepEqual(run.tCalls.map(([key, params]) => [key, { ...params }]), [['run.codexSlashUnsupported', { cmd: 'usage' }]])
  assert.equal(run.settingsOpen.value, false)
  assert.deepEqual(run.tasks.map((x) => x.ms), [8000])
})

test('submit: a Codex /clear mid-turn is not steered', () => {
  const r = submitWith('/clear', true, { engine: 'codex' })
  assert.deepEqual(r.emitted, [])
  assert.equal(r.text, '/clear')
})

test('submit and the palette pass the composer engine', () => {
  const body = COMPOSER.match(/^function submit\([\s\S]*?^\}/m)[0]
  assert.match(body, /composerOwnedSlash\(text\.value, props\.running, props\.engine, !!effortChoices\.value\)/)
  assert.match(COMPOSER.match(/^function selectSlash\([\s\S]*?^\}/m)[0], /composerOwnedSlash\(`\/\$\{name\}`, props\.running, props\.engine, !!effortChoices\.value\)/)
  assert.match(COMPOSER, /const slashNames = computed\(\(\) => paletteSlashNames\([^\n]*props\.engine\)\)/)
})

test('paletteSlashNames: Codex offers no command it cannot run; Claude is unchanged', () => {
  const names = ['compact', 'clear', 'review', 'init', 'usage', 'skill:usage', 'clear-cache']
  assert.deepEqual(paletteSlashNames(names, 'codex'), ['compact', 'review', 'skill:usage', 'clear-cache'])
  const claude = [...names, 'color', '__remote-workflow']
  for (const engine of ['claude', '']) {
    assert.deepEqual(paletteSlashNames(claude, engine), visibleSlashCommands(claude, engine, new Set()), engine)
  }
})

test('the composer keys: a typed Codex /usage does not beat a highlighted row', () => {
  // Desktop parity: only /model and /effort win over the palette; the row is inserted, never sent.
  assert.equal(paletteKeyAction('Enter', '/usage', 'skill:usage'), 'pick')
  assert.deepEqual(press('Enter', { draft: '/usage', items: ['skill:usage'] }), { picks: ['skill:usage'], sent: [], prevented: true, slashOpen: true })
})

test('i18n: the Codex notice exists in en and vi with its command', () => {
  for (const lang of ['en', 'vi']) {
    const value = JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).codexSlashUnsupported
    assert.equal(typeof value, 'string', lang)
    assert.match(value, /\{cmd\}/, lang)
  }
})
