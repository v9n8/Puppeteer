// Source guards for the composer's shared model picker
// (components/sessions/modelPicker/): template rules no pure function covers,
// in the style of v3R11Layout.test.mjs.
// Run: node --test src/lib/__tests__/modelPickerLayout.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync, statSync } from 'node:fs'

const src = new URL('../../', import.meta.url)
const DIR = 'components/sessions/modelPicker/'
const FILES = [
  'ComposerModelPicker.vue', 'ModelPickerRail.vue', 'ModelPickerList.vue', 'ModelPickerEffort.vue',
  'ModelPickerAccount.vue', 'ModelPickerPermission.vue', 'modeIcons.ts',
]
const has = (p) => existsSync(new URL(p, src))
function read(p) {
  assert.ok(has(p), `${p} is missing`)
  return readFileSync(new URL(p, src), 'utf8')
}

test('every picker file exists, stays under 32 KB and reads no store, Tauri call or run session', () => {
  for (const f of FILES) {
    const body = read(DIR + f)
    assert.ok(statSync(new URL(DIR + f, src)).size < 32_000, `${f} is 32 KB or more`)
    assert.doesNotMatch(body, /from '@\/stores|from '@\/lib\/tauri'|from '@tauri-apps/, f)
    assert.doesNotMatch(body, /\binvoke\(|useRunSession\(/, f)
  }
})

test('the picker is a teleported dialog opened by a named button, with every region', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  assert.match(vue, /<Teleport to="body">/)
  assert.match(vue, /role="dialog"/)
  assert.match(vue, /:aria-label="t\('modelPicker\.dialog'\)"/)
  assert.match(vue, /aria-haspopup="dialog"/)
  assert.match(vue, /:aria-expanded="isOpen"/)
  assert.match(vue, /defineExpose\(\{ open, close \}\)/)
  for (const part of ['ModelPickerRail', 'ModelPickerList', 'ModelPickerEffort', 'ModelPickerAccount', 'ModelPickerPermission']) {
    assert.match(vue, new RegExp(`<${part}\\b`), part)
  }
})

test('Esc closes an open sub-popover first, then the picker', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  const handler = vue.match(/function onEsc\(\)[\s\S]*?\n\}/)
  assert.ok(handler, 'onEsc not found')
  const body = handler[0]
  const sub = body.indexOf('if (sub.value)')
  const close = body.indexOf("hide('esc')")
  assert.ok(sub >= 0 && close > sub, 'the sub-popover must be closed before the picker')
  assert.equal((vue.match(/@keydown\.esc\.stop="onEsc"/g) ?? []).length, 2, 'Esc handled on the button root and the teleported panel')
})

// The panel and the footer menus leave with a transition that keeps the row just
// used (and its focus) in the DOM, so focusIfLost would see nothing lost and focus
// would fall to <body> once they are removed: focus has to move out first.
test('closing moves focus out of the panel before it leaves: to the button it was opened by, else dropped for the host', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  const hide = vue.match(/function hide\([^)]*\)[\s\S]*?\n\}/)
  assert.ok(hide, 'hide() not found')
  assert.match(hide[0], /const toButton = via\.value === 'trigger' \|\| reason === 'toggle'/)
  const move = hide[0].indexOf("moveFocusOut(panel.value, toButton ? triggerButton : null)")
  const closed = hide[0].indexOf('isOpen.value = false')
  assert.ok(move >= 0 && closed > move, 'focus moves out before the panel starts leaving')
  assert.doesNotMatch(vue, /focusIfLost/, 'focusIfLost cannot see focus on a leaving row')
})

test('closing a footer menu (Esc, a pick, its current row) focuses its footer button', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  const closeSub = vue.match(/function closeSub\(\)[\s\S]*?\n\}/)
  assert.ok(closeSub, 'closeSub() not found')
  assert.match(closeSub[0], /focusIn\(`\[data-picker-sub-trigger="\$\{which\}"\]`\)/)
  for (const fn of ['onEsc', 'toggleSub', 'pickAccount']) {
    const body = vue.match(new RegExp(`function ${fn}\\([^)]*\\)[\\s\\S]*?\\n\\}`))
    assert.ok(body, `${fn}() not found`)
    assert.match(body[0], /closeSub\(\)/, fn)
  }
})

test('the button\'s accessible name starts with its visible text', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  assert.match(vue, /:aria-label="triggerName"/)
  assert.match(vue, /pickerTriggerName\(\[shortLabel\.value, /)
})

test('a press outside the button and the panel closes the picker', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  assert.match(vue, /addEventListener\('pointerdown', onPointerDown, true\)/)
  assert.match(vue, /removeEventListener\('pointerdown', onPointerDown, true\)/)
  assert.match(vue, /hide\('outside'\)/)
  assert.match(vue, /data-model-picker-panel/)
})

test('the model list: search first, every row a plain button, ★ before the name, the current row tinted', () => {
  const vue = read(DIR + 'ModelPickerList.vue')
  assert.match(vue, /data-model-picker-search/)
  assert.match(vue, /aria-current/)
  assert.match(vue, /bg-primary\/10/)
  const star = vue.indexOf('<Star')
  const name = vue.indexOf('modelLabels(row).full')
  assert.ok(star >= 0 && name > star, 'the ★ comes before the model name')
  assert.doesNotMatch(vue, /@keydown/, 'no model shortcut')
  assert.doesNotMatch(vue, /Show more|showMore/i)
})

test('the rail: no ★ tab or + button; a disabled tab explains itself on hover and focus and does nothing on click', () => {
  const vue = read(DIR + 'ModelPickerRail.vue')
  assert.match(vue, /aria-disabled="true"/)
  assert.match(vue, /<InfoTip/)
  assert.match(vue, /t\('modelPicker\.engineLocked'/)
  assert.doesNotMatch(vue, /\bPlus\b|\bStar\b/)
  const pick = vue.match(/function pick\([^)]*\)[\s\S]*?\n\}/)
  assert.ok(pick, 'pick() not found')
  const ret = pick[0].indexOf('if (tab.disabled) return')
  const emitAt = pick[0].indexOf("emit('view'")
  assert.ok(ret >= 0 && emitAt > ret, 'a disabled tab returns before any emit')
})

test('the effort column has no heading, tints the level in force and explains a model without levels', () => {
  const vue = read(DIR + 'ModelPickerEffort.vue')
  assert.doesNotMatch(vue, /Reasoning/)
  assert.match(vue, /aria-current/)
  assert.match(vue, /bg-primary\/10/)
  assert.match(vue, /t\('run\.slashNoEffort'\)/)
  const star = vue.indexOf('<Star')
  const label = vue.indexOf('{{ row.label }}')
  assert.ok(star >= 0 && label > star, 'the ★ comes before the level name')
})

test('the account sub-popover keeps the account menu rows: reason, expired, ★ before the name, current tinted', () => {
  const vue = read(DIR + 'ModelPickerAccount.vue')
  assert.match(vue, /accountReasonId/)
  assert.match(vue, /aria-current/)
  assert.match(vue, /bg-primary\/10/)
  assert.match(vue, /t\('run\.accountMenu\.expiredShort'\)/)
  const star = vue.indexOf('<Star')
  const label = vue.indexOf('{{ a.label }}')
  assert.ok(star >= 0 && label > star, 'the ★ comes before the account name')
})

test('the permission sub-popover is a bar of the given modes with the default starred', () => {
  const vue = read(DIR + 'ModelPickerPermission.vue')
  assert.match(vue, /aria-pressed/)
  assert.match(vue, /v-for="m in modes"/)
  assert.match(vue, /isDefault/)
  assert.match(vue, /grid-cols-5/)
})

test('the picker strings exist in en and vi with the same keys', () => {
  const keys = (obj, prefix = '') => Object.entries(obj).flatMap(([k, v]) =>
    (v && typeof v === 'object' ? keys(v, `${prefix}${k}.`) : [`${prefix}${k}`]))
  const en = JSON.parse(read('i18n/locales/en/modelPicker.json'))
  const vi = JSON.parse(read('i18n/locales/vi/modelPicker.json'))
  assert.ok(keys(en).length > 0)
  assert.deepEqual(keys(vi).sort(), keys(en).sort())
})

test('the panel keeps one narrow fixed width, so switching the engine tab never resizes it', () => {
  const vue = read(DIR + 'ComposerModelPicker.vue')
  assert.match(vue, /data-model-picker-panel[\s\S]*?class="[^"]*\bw-\[400px\] max-w-\[calc\(100vw-1rem\)\]/)
  assert.doesNotMatch(vue, /\bw-max\b|\bw-\[560px\]/)
  assert.match(vue, /grid-cols-\[44px_minmax\(0,1fr\)_136px\]/)
})
