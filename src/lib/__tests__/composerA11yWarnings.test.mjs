// The two composers (main, Controller) carry no a11y lint warnings: the main
// composer's resize grip is a keyboard-operable separator, both prompt boxes are
// named by their placeholder, the Controller's hidden file input and its
// settings Esc wrapper are out of the a11y tree. One rule is silenced, on the
// app's focusable separators only (grip, quote list, list pane, split view): it
// does not count a focusable separator as a widget.
// Source checks of the wiring; the keys' behaviour is a manual check in the app.
// Run: node --test src/lib/__tests__/composerA11yWarnings.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// Commented-out markup or code must not satisfy a check.
const stripHtml = (s) => s.replace(/<!--[\s\S]*?-->/g, '')
const stripJs = (s) => s.replace(/^\s*\/\/.*$/gm, '')
const run = src('../../components/sessions/RunComposer.vue')
const ctl = src('../../controller/components/SessionComposer.vue')
const runHtml = stripHtml(run)
const ctlHtml = stripHtml(ctl)
const runJs = stripJs(run)
const composable = stripJs(src('../../components/sessions/useRunComposer.ts'))

// The opening tag `<name ...>` that holds `marker`.
function tagWith(text, name, marker) {
  const at = text.indexOf(marker)
  assert.ok(at >= 0, `${marker} found`)
  const start = text.lastIndexOf(`<${name}`, at)
  return text.slice(start, text.indexOf('>', at) + 1)
}
const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
function hasAttrs(tag, attrs, what) {
  for (const attr of attrs) assert.match(tag, new RegExp(`\\s${escape(attr)}(?=[\\s/>])`), `${what} has ${attr}`)
}
// A function's body, from its declaration to the closing brace at the same indent.
function fnBody(text, decl, indent = '') {
  const at = text.indexOf(decl)
  assert.ok(at >= 0, `${decl} found`)
  return text.slice(at, text.indexOf(`\n${indent}}\n`, at))
}

test('the main composer\'s grip is a focusable separator and keeps its mouse handlers', () => {
  hasAttrs(tagWith(runHtml, 'div', 'class="group/grip'), [
    'role="separator"', 'aria-orientation="horizontal"', 'tabindex="0"',
    ':aria-label="t(\'run.resizeComposerLabel\')"', ':aria-valuenow="gripNow"',
    ':aria-valuemin="COMPOSER_MIN_PX"', ':aria-valuemax="Math.max(gripMax, gripNow)"',
    ':title="t(\'run.resizeComposer\')"', '@pointerdown="startComposerDrag"', '@dblclick="resetComposerHeight"',
    '@keydown="onGripKey"',
  ], 'grip')
  assert.match(tagWith(runHtml, 'div', 'class="group/grip'), /focus-visible:ring-2 focus-visible:ring-ring/)
  assert.doesNotMatch(tagWith(runHtml, 'div', 'class="group/grip'), /@focus=/)
})

test('the grip\'s value and bounds are live state, present before any focus', () => {
  assert.match(runJs, /^const \{ height: composerPx \} = useElementSize\(composerEl, undefined, \{ box: 'border-box' \}\)$/m)
  assert.match(runJs, /^const \{ height: windowPx \} = useWindowSize\(\)$/m)
  // Never below the minimum, so aria-valuemax >= aria-valuemin in any window.
  assert.match(runJs, /^const gripMax = computed\(\(\) => Math\.max\(COMPOSER_MIN_PX, composerMaxHeight\(windowPx\.value\)\)\)$/m)
  // Never below the minimum either, also before the first measurement (0).
  assert.match(runJs, /^const gripNow = computed\(\(\) => Math\.max\(COMPOSER_MIN_PX, Math\.round\(composerPx\.value\)\)\)$/m)
  assert.match(runJs, /^import \{ useElementSize, useWindowSize \} from '@vueuse\/core'$/m)
  assert.doesNotMatch(runJs, /syncGrip/)
})

test('the grip\'s keys: arrows step the height the drag sets, Home fits the text again', () => {
  const body = fnBody(runJs, 'function onGripKey(e: KeyboardEvent) {')
  // A modified arrow (Cmd+Down after Shift+Tab out of the prompt) is not a resize.
  assert.match(body, /^function onGripKey\(e: KeyboardEvent\) \{\n {2}if \(e\.altKey \|\| e\.ctrlKey \|\| e\.metaKey\) return\n/)
  assert.match(body, /if \(e\.key === 'Home'\) \{\s*e\.preventDefault\(\)\s*resetComposerHeight\(\)/)
  assert.match(body, /const next = stepDragHeight\(el\.offsetHeight, e\.key, COMPOSER_KEY_STEP_PX, COMPOSER_MIN_PX, gripMax\.value\)\s*if \(next == null\) return\s*e\.preventDefault\(\)\s*commitComposerHeight\(next\)/)
  assert.match(runJs, /^import \{ COMPOSER_KEY_STEP_PX, COMPOSER_MIN_PX, composerMaxHeight, stepDragHeight \} from '@\/lib\/autoGrow'$/m)
})

test('drag and keys store the height through one function', () => {
  assert.match(composable, /^ {2}function commitComposerHeight\(px: number\) \{\s*uiLayout\.setComposerHeight\(px\)\s*autoResizeComposer\(\)\s*\}$/m)
  const drag = fnBody(composable, 'function startComposerDrag(e: PointerEvent) {', '  ')
  assert.match(drag, /commitComposerHeight\(clampDragHeight\(startH \+ startY - ev\.clientY, COMPOSER_MIN_PX, max\(\)\)\)/)
  assert.match(drag, /const max = \(\) => composerMaxHeight\(window\.innerHeight\)/)
  assert.match(drag, /window\.addEventListener\('pointermove', onMove\)/)
  assert.doesNotMatch(composable, /const COMPOSER_MIN_PX = /)
  assert.match(composable, /^\s*startComposerDrag, resetComposerHeight, commitComposerHeight, composerEl,/m)
  assert.match(runJs, /^\s*commitComposerHeight,$/m)
})

test('both prompt boxes are named by their placeholder', () => {
  hasAttrs(tagWith(runHtml, 'textarea', 'ref="composerEl"'), [
    ':placeholder="chatPlaceholder"', ':aria-label="chatPlaceholder"',
    ':aria-controls="listAria.controls"', ':aria-activedescendant="listAria.activeDescendant"',
  ], 'main textarea')
  hasAttrs(tagWith(ctlHtml, 'textarea', 'ref="composerEl"'), [
    ':placeholder="placeholder"', ':aria-label="placeholder"',
    ':aria-controls="listAria.controls"', ':aria-activedescendant="listAria.activeDescendant"',
  ], 'Controller textarea')
})

test('the Controller\'s hidden file input is out of the a11y tree; Attach still opens it', () => {
  hasAttrs(tagWith(ctlHtml, 'input', 'ref="fileInputEl"'), [
    'aria-hidden="true"', 'tabindex="-1"', 'type="file"', 'multiple', 'class="hidden"', '@change="onPickFiles"',
  ], 'file input')
  assert.match(ctlHtml, /@click="fileInputEl\?\.click\(\)"/)
})

test('the Controller\'s settings Esc wrapper has no role; trigger and dialog keep theirs', () => {
  // `none`, not `presentation`: no-role-presentation-on-focusable flags any
  // wrapper holding a focusable child, and the Controller has no presentation rows.
  hasAttrs(tagWith(ctlHtml, 'div', 'ref="settingsRoot"'), [
    'role="none"', 'class="relative shrink-0"', '@keydown.esc.stop="settingsOpen = false"',
  ], 'settings wrapper')
  const trigger = tagWith(ctlHtml, 'button', 'aria-haspopup="dialog"')
  hasAttrs(trigger, [':aria-expanded="settingsOpen"'], 'settings trigger')
  hasAttrs(tagWith(ctlHtml, 'div', 'role="dialog"'), [':aria-label="t(\'controller.composer.runSettings\')"'], 'settings dialog')
})

test('only the grip\'s static-element rule is silenced, on the grip\'s own line', () => {
  const disables = [...run.matchAll(/eslint-disable[^\n]*/g)].map((m) => m[0])
  assert.deepEqual(disables.map((d) => d.split(' -- ')[0]), ['eslint-disable-next-line vuejs-accessibility/no-static-element-interactions'])
  assert.match(run, /eslint-disable-next-line vuejs-accessibility\/no-static-element-interactions -- [^\n]*-->\n\s*<div\n\s*role="separator"/)
  assert.doesNotMatch(ctl, /eslint-disable/)
})

test('the other focusable separators carry the same suppression, and only that one', () => {
  const line = (text) => [...text.matchAll(/<!-- eslint-disable[^\n]*-->/g)].map((m) => m[0])
  const before = /no-static-element-interactions -- [^\n]*-->\n\s*<div\n(\s*v-if="[^"\n]*"\n)?\s*role="separator"/
  for (const rel of ['../../components/sessions/ComposerQuoteBlock.vue', '../../components/listDetail/ListPaneResizer.vue', '../../components/sessions/SplitDivider.vue']) {
    const other = src(rel)
    assert.deepEqual(line(other), line(run), rel)
    assert.match(other, before, rel)
  }
})

test('the quote list\'s separator states its range, the limits its keys use', () => {
  const quote = src('../../components/sessions/ComposerQuoteBlock.vue')
  hasAttrs(tagWith(stripHtml(quote), 'div', 'role="separator"'), [
    ':aria-valuenow="listHeight"', ':aria-valuemin="ROW_PX"', ':aria-valuemax="listMax"',
  ], 'quote separator')
  // Rounded as the clamped height is, so the value never passes the max by half a pixel.
  assert.match(stripJs(quote), /^const listMax = computed\(\(\) => Math\.round\(maxListHeight\(ROW_PX, conversationPx\.value\)\)\)$/m)
})

test('the grip\'s name in en and vi', () => {
  const en = JSON.parse(src('../../i18n/locales/en/run.json'))
  const vi = JSON.parse(src('../../i18n/locales/vi/run.json'))
  assert.equal(en.resizeComposerLabel, 'Composer height')
  assert.equal(vi.resizeComposerLabel, 'Chiều cao ô soạn thảo')
})
