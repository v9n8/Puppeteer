// The fullscreen views (components/sessions/MessageFullscreen.vue) have their own
// ⌘F bar and, for a whole turn, a show / hide steps button: the bar sits outside
// the searched body, and the nested log gets the dialog's steps and query. The
// buttons sit in the dialog header (ui/Modal `actions` slot), outside the element
// that names the dialog.
// Static checks; Esc and focus are covered by fullscreenEscRuntime.test.mjs, the
// find and steps logic by fullscreenToolsRuntime.test.mjs.
// Run: node --test src/lib/__tests__/fullscreenFind.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// Comments stripped: a commented-out line must not satisfy the check.
const code = (src) => src.replace(/<!--[\s\S]*?-->/g, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '')
const template = (src) => src.slice(src.indexOf('<template>'))

/** The element opened by the tag at `at`, up to its matching `</div>`. */
function divAt(src, at) {
  const tags = /<(\/?)div\b[^>]*>/g
  tags.lastIndex = at
  let depth = 0
  for (let m; (m = tags.exec(src));) {
    depth += m[1] ? -1 : 1
    if (depth === 0) return src.slice(at, m.index + m[0].length)
  }
  return src.slice(at)
}

test('the fullscreen view searches its body with a bar outside it', () => {
  const src = code(read('../../components/sessions/MessageFullscreen.vue'))
  assert.match(src, /usePageFind\(bodyEl\)/)
  const tpl = template(src)
  const bar = tpl.match(/<div v-if="find\.open\.value"[^>]*>\s*<FindBar :find="find"/)
  assert.ok(bar, 'FindBar wrapper shown while find is open')
  const body = divAt(tpl, tpl.indexOf('<div ref="bodyEl"'))
  assert.doesNotMatch(body, /<FindBar/, 'the bar\'s n/N must not be searched')
  assert.match(body.slice(0, body.indexOf('>')), /tabindex="-1"/, 'focus can return to the body when the bar closes')
  assert.match(body, /<slot :log="tools\.nestedLog\.value" \/>/)
  // One Esc handler on the whole Modal panel: none on single elements of the template.
  assert.doesNotMatch(tpl, /@keydown\.esc/)
})

test('the header has a find button behind the feature and a steps button for a whole turn only', () => {
  const tpl = template(code(read('../../components/sessions/MessageFullscreen.vue')))
  const actions = tpl.match(/<template #actions>([\s\S]*?)<\/template>/)
  assert.ok(actions, '#actions slot not found')
  const findBtn = actions[1].match(/<Button\s[^>]*v-if="find\.enabled\.value"[^>]*>/)
  assert.ok(findBtn, 'find button gated on text_tools.find_in_page')
  assert.match(findBtn[0], /t\('find\.open', \{ mod \}\)/)
  assert.match(findBtn[0], /:aria-pressed="find\.open\.value"/)
  const stepsBtn = actions[1].match(/<Button\s[^>]*v-if="turn"[^>]*>/)
  assert.ok(stepsBtn, 'steps button for the whole-turn view only')
  assert.match(stepsBtn[0], /'streamLog\.activity\.collapse' : 'streamLog\.activity\.expand'/)
  assert.match(stepsBtn[0], /@click="tools\.toggleSteps\(\)"/)
})

test('the fullscreen view never writes the main log\'s steps state', () => {
  const src = code(read('../../components/sessions/MessageFullscreen.vue'))
  assert.doesNotMatch(src, /applyStepsToAll/)
  assert.match(src, /initialStepsOpen: \(\) => uiLayout\.stepsCommand\.open/)
  const tools = code(read('../../components/sessions/useFullscreenTools.ts'))
  assert.doesNotMatch(tools, /useUILayoutStore|applyStepsToAll|useFeaturesStore/, 'dependencies are injected')
})

test('ui/Modal puts the actions slot after the title, outside it, before the X', () => {
  const src = template(code(read('../../components/ui/Modal.vue')))
  const title = src.indexOf('<h3 v-else :id="titleId"')
  const slot = src.indexOf('<slot name="actions" />')
  const x = src.indexOf('v-if="closable"', title)
  assert.ok(title !== -1 && slot !== -1 && x !== -1, 'title, actions slot and X found')
  assert.ok(title < slot && slot < x, 'title, then actions, then the X')
  assert.match(src.slice(title, slot), /<\/h3>\s*$/, 'the slot is not inside the naming element')
})

test('StreamLog hands the whole-turn flag and the dialog\'s log props to the nested log', () => {
  const src = template(code(read('../../components/StreamLog.vue')))
  const dialog = src.match(/<component\s+:is="desktop\.MessageFullscreen"\s+v-if="turnActionsOn && desktop"[^>]*>/)
  assert.ok(dialog, 'MessageFullscreen not found')
  assert.match(dialog[0], /:turn="!!fullscreen\?\.entries"/)
  assert.match(src, /<template v-if="fullscreen" #default="\{ log \}">\s*<StreamLog\s+v-if="fullscreen\.entries"\s+no-turn-actions\s+v-bind="log"/)
})

test('the view comes from the desktop parts: its find and steps state never reach the phone', () => {
  // usePageFind and the stores pull Tauri and the desktop strings (controllerGraph.test.mjs).
  assert.doesNotMatch(code(read('../../components/StreamLog.vue')), /import MessageFullscreen/)
  const parts = code(read('../../components/streamLogDesktopParts.ts'))
  assert.match(parts, /^import MessageFullscreen from '\.\/sessions\/MessageFullscreen\.vue'$/m)
  assert.match(parts, /^\s+MessageFullscreen,$/m)
})

test('find.open has en and vi copy with the shortcut', () => {
  for (const lang of ['en', 'vi']) {
    const msg = JSON.parse(read(`../../i18n/locales/${lang}/find.json`)).open
    assert.ok(typeof msg === 'string' && msg.includes('{mod}F'), lang)
  }
})
