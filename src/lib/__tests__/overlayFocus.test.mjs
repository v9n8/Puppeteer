// Source checks for focus return from the overlays outside ui/Modal: ui/Drawer
// (dialog role, name, open / close tracking, overlay click), the Calendar drawer's
// name, the PromptImages and Slack image viewers (also their place on lib/modalStack,
// focus-in and Tab trap), and ui/ContextMenu (return target, Esc, Tab, outside press,
// menu → dialog hand-over). The behaviour is exercised in overlayFocusRuntime.test.mjs
// and imageViewerStackRuntime.test.mjs; these pin the wiring a refactor could drop.
// Run: node --test src/lib/__tests__/overlayFocus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// A commented-out line must not satisfy an assertion.
const code = (src) => src.replace(/<!--[\s\S]*?-->/g, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '')
const block = (src, re, what) => {
  const m = src.match(re)
  assert.ok(m, `${what} not found`)
  return m
}
const tag = (src, re, what) => block(src, re, what)[0]

// The overlay click sits on a scrim hidden from screen readers (the ui/Modal pattern).
const SCRIM = (handler) => new RegExp(`<div aria-hidden="true" class="absolute inset-0 -z-10" @click="${handler}" />`)

test('Drawer: the panel is a named modal dialog', () => {
  const src = code(read('../../components/ui/Drawer.vue'))
  const panel = tag(src, /<div\s[^>]*role="dialog"[^>]*>/, 'dialog panel')
  assert.match(panel, /\sref="panel"/)
  assert.match(panel, /\saria-modal="true"/)
  assert.match(panel, /\s:aria-label="ariaLabel"/)
  assert.match(panel, /\s:aria-labelledby="title && !slots\.header \? titleId : undefined"/)
  assert.match(src, /<h3 :id="titleId"/)
  assert.match(src, /^\s*ariaLabel\?: string$/m)
  assert.match(src, /^const titleId = useId\(\)$/m)
})

test('Drawer: records the opener on open (also mounted open) and returns on close and unmount', () => {
  const src = code(read('../../components/ui/Drawer.vue'))
  assert.match(src, /^import \{ trackDialogFocus \} from '@\/lib\/dialogFocus'$/m)
  assert.match(src, /^const dialogFocus = trackDialogFocus\(Symbol\('drawer'\), \(\) => panel\.value\)$/m)
  const watcher = block(src, /watch\(\s*\(\) => props\.open,([\s\S]*?)\{ immediate: true \},?\s*\)/, 'open watcher')
  const branches = block(watcher[1], /if \(open\) \{([\s\S]*?)\} else \{([\s\S]*?)\}/, 'open / else branches')
  assert.match(branches[1], /dialogFocus\.opened\(\)/)
  assert.match(branches[2], /dialogFocus\.closed\(\)/)
  const unmount = block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')
  assert.match(unmount[1], /dialogFocus\.closed\(\)/)
})

test('Drawer: the overlay click is on a scrim and still honours dismissOnOverlay', () => {
  const raw = read('../../components/ui/Drawer.vue')
  const src = code(raw)
  assert.doesNotMatch(tag(src, /<div\s[^>]*class="ui-backdrop[^>]*>/, 'backdrop'), /@click|role=/)
  assert.match(src, SCRIM('onOverlayClick'))
  assert.match(block(src, /function onOverlayClick\(\) \{([\s\S]*?)\n\}/, 'onOverlayClick')[1], /if \(!props\.dismissOnOverlay\) return/)
  assert.doesNotMatch(src, /@click\.self/)
  assert.doesNotMatch(raw, /eslint-disable/)
})

test('Calendar event drawer: the drawer is named "Event details"; the Video icon has one scoped lint exception', () => {
  const raw = read('../../components/calendar/EventDetailDrawer.vue')
  assert.match(tag(code(raw), /<Drawer\s[^>]*>/, 'Drawer'), /\s:aria-label="t\('calendar\.view\.eventDetails'\)"/)
  // The lucide icon is an <svg>, not a media element: the rule misreads its name.
  const disables = [...raw.matchAll(/eslint-disable[^\n]*/g)].map((m) => m[0])
  assert.equal(disables.length, 1, disables.join('\n'))
  assert.match(raw, /<!-- eslint-disable-next-line vuejs-accessibility\/media-has-caption -- [^\n]+ -->\n\s*<Video\s/)
})

test('PromptImages: the viewer records the opener when it opens, returns when it shuts, not when stepping', () => {
  const raw = read('../../components/sessions/PromptImages.vue')
  const src = code(raw)
  assert.match(src, /^const dialogFocus = trackDialogFocus\(viewerId, \(\) => viewer\.value\)$/m)
  const watcher = block(src, /watch\(shown, \(now, before\) => \{([\s\S]*?)\n\}\)/, 'shown watcher')
  const opens = block(watcher[1], /if \(now !== null && before === null\) \{([\s\S]*?)\}/, 'shut → shown branch')
  const shuts = block(watcher[1], /else if \(now === null && before !== null\) \{([\s\S]*?)\}/, 'shown → shut branch')
  assert.match(opens[1], /dialogFocus\.opened\(\)/)
  assert.match(shuts[1], /dialogFocus\.closed\(\)/)
  assert.equal(watcher[1].match(/dialogFocus\.(opened|closed)\(\)/g).length, 2, 'no other open / close in the watcher')
  assert.match(block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')[1], /dialogFocus\.closed\(\)/)
  const dialog = tag(src, /<div\s[^>]*role="dialog"[^>]*>/, 'viewer')
  assert.match(dialog, /\sref="viewer"/)
  assert.match(dialog, /\s:aria-label="t\('streamLog\.promptImages\.alt'\)"/)
  assert.doesNotMatch(dialog, /@click/)
  assert.match(src, SCRIM('close'))
  assert.doesNotMatch(src, /@click\.self/)
  assert.doesNotMatch(raw, /eslint-disable/)
})

test('SlackImageLightbox: records the opener on mount, returns on unmount, named after the image', () => {
  const raw = read('../../components/slack/SlackImageLightbox.vue')
  const src = code(raw)
  assert.match(src, /^const dialogFocus = trackDialogFocus\(lightboxId, \(\) => panel\.value\)$/m)
  assert.match(block(src, /onMounted\(\(\) => \{([\s\S]*?)\n\}\)/, 'onMounted')[1], /dialogFocus\.opened\(\)/)
  assert.match(block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')[1], /dialogFocus\.closed\(\)/)
  const dialog = tag(src, /<div\s[^>]*role="dialog"[^>]*>/, 'viewer')
  assert.match(dialog, /\sref="panel"/)
  assert.match(dialog, /\s:aria-label="current\.title \|\| current\.name"/)
  assert.doesNotMatch(dialog, /@click/)
  assert.match(src, SCRIM("emit\\('close'\\)"))
  assert.doesNotMatch(src, /@click\.self/)
  assert.doesNotMatch(raw, /eslint-disable/)
})

// The viewer's dialog element: a stack z-index instead of `z-50`, focusable by script only.
function assertStackedDialogTag(dialog) {
  assert.match(dialog, /\s:style="\{ zIndex \}"/)
  assert.match(dialog, /\stabindex="-1"/)
  const classes = block(dialog, /\sclass="([^"]*)"/, 'class')[1].split(' ')
  assert.ok(classes.includes('outline-none'), classes.join(' '))
  assert.ok(!classes.includes('z-50'), classes.join(' '))
}

// Tab goes to the shared step with `isTop` from the stack; Esc and the arrows wait for the top.
const onKeyShape = (id, panel) => new RegExp(String.raw`^\s*if \(e\.key === 'Tab'\) \{\n\s*trapTab\(e, \{ isTop: isTopModal\(${id}\), panel: ${panel} \}\)\n\s*return\n\s*\}\n\s*if \(!isTopModal\(${id}\)\) return\n\s*if \(e\.key === 'Escape'\) \{`)

test('PromptImages: on lib/modalStack under the symbol lib/dialogFocus tracks, focus in after the opener is recorded', () => {
  const src = code(read('../../components/sessions/PromptImages.vue'))
  assert.match(src, /^import \{ isTopModal, pushModal, removeModal \} from '@\/lib\/modalStack'$/m)
  assert.match(src, /^const viewerId = Symbol\('prompt-images'\)$/m)
  assert.equal(src.match(/Symbol\(/g)?.length, 1, 'one symbol for the stack and the focus return')
  assert.match(src, /^const zIndex = ref\(50\)$/m)
  const watcher = block(src, /watch\(shown, \(now, before\) => \{([\s\S]*?)\n\}\)/, 'shown watcher')
  const opens = block(watcher[1], /if \(now !== null && before === null\) \{([\s\S]*?)\}/, 'shut → shown branch')[1]
  const shuts = block(watcher[1], /else if \(now === null && before !== null\) \{([\s\S]*?)\}/, 'shown → shut branch')[1]
  assert.match(opens, /^\s*zIndex\.value = pushModal\(viewerId\)\n\s*window\.addEventListener\('keydown', onKey, true\)\n\s*dialogFocus\.opened\(\)\n\s*focusIn\(\)\s*$/)
  assert.match(shuts, /^\s*removeModal\(viewerId\)\n\s*window\.removeEventListener\('keydown', onKey, true\)\n\s*dialogFocus\.closed\(\)\s*$/)
  const unmount = block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')[1]
  assert.match(unmount, /^\s*removeModal\(viewerId\)\n\s*window\.removeEventListener\('keydown', onKey, true\)\n\s*dialogFocus\.closed\(\)\s*$/)
  assert.match(block(src, /function onKey\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/, 'onKey')[1], onKeyShape('viewerId', 'viewer\\.value'))
  const focusIn = block(src, /function focusIn\(\) \{([\s\S]*?)\n\}/, 'focusIn')[1]
  assert.match(focusIn, /^\s*void nextTick\(\(\) => \{\n\s*openFocusTarget\(\{ open: shown\.value !== null, panel: viewer\.value, isTop: isTopModal\(viewerId\), active: document\.activeElement \}\)\?\.focus\(\)\n\s*\}\)\s*$/)
  assertStackedDialogTag(tag(src, /<div\s[^>]*role="dialog"[^>]*>/, 'viewer'))
})

test('SlackImageLightbox: on lib/modalStack from its first render under the symbol lib/dialogFocus tracks, focus in on mount', () => {
  const src = code(read('../../components/slack/SlackImageLightbox.vue'))
  assert.match(src, /^import \{ isTopModal, pushModal, removeModal \} from '@\/lib\/modalStack'$/m)
  assert.match(src, /^const lightboxId = Symbol\('slack-lightbox'\)$/m)
  assert.equal(src.match(/Symbol\(/g)?.length, 1, 'one symbol for the stack and the focus return')
  // Top level of setup (column 0): the z-index is known before the first render.
  const push = block(src, /^const zIndex = pushModal\(lightboxId\)$/m, 'top-level push')
  const track = block(src, /^const dialogFocus = trackDialogFocus\(lightboxId, /m, 'focus tracking')
  assert.ok(push.index < track.index, 'pushed before focus tracking starts')
  assert.match(block(src, /function onKey\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/, 'onKey')[1], onKeyShape('lightboxId', 'panel\\.value'))
  const mounted = block(src, /onMounted\(\(\) => \{([\s\S]*?)\n\}\)/, 'onMounted')[1]
  assert.match(mounted, /^\s*window\.addEventListener\('keydown', onKey, true\)\n\s*dialogFocus\.opened\(\)\n\s*openFocusTarget\(\{ open: true, panel: panel\.value, isTop: isTopModal\(lightboxId\), active: document\.activeElement \}\)\?\.focus\(\)\s*$/)
  const unmount = block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')[1]
  assert.match(unmount, /^\s*removeModal\(lightboxId\)\n\s*window\.removeEventListener\('keydown', onKey, true\)\n\s*dialogFocus\.closed\(\)\s*$/)
  assertStackedDialogTag(tag(src, /<div\s[^>]*role="dialog"[^>]*>/, 'viewer'))
})

test('SlackImageLightbox: closes itself when the thread has no image left to show', () => {
  const src = code(read('../../components/slack/SlackImageLightbox.vue'))
  // Otherwise it stays mounted and on lib/modalStack with nothing on screen, taking Esc and the arrows.
  assert.match(src, /^watch\(current, \(c\) => \{\n {2}if \(!c\) emit\('close'\)\n\}\)$/m)
  assert.match(src, /^import \{ computed, onBeforeUnmount, onMounted, ref, watch \} from 'vue'$/m)
})

test('Modal, both image viewers and the Mermaid full view share one DOM Tab step (lib/dialogTrapDom)', () => {
  const files = {
    '../../components/ui/Modal.vue': "import { trapTab } from '@/lib/dialogTrapDom'",
    '../../components/sessions/PromptImages.vue': "import { trapTab } from '@/lib/dialogTrapDom'",
    '../../components/slack/SlackImageLightbox.vue': "import { trapTab } from '@/lib/dialogTrapDom'",
    '../mermaidExpand.ts': "import { trapTab } from './dialogTrapDom'",
  }
  for (const [file, importLine] of Object.entries(files)) {
    const src = code(read(file))
    assert.ok(src.split('\n').includes(importLine), `${file}: ${importLine}`)
    assert.match(src, /\btrapTab\(e, \{ isTop: isTopModal\(\w+\), panel: [\w.]+ \}\)/, `${file} calls the shared step`)
    for (const copy of ['tabTargets(', 'tabbablesIn(', 'document.activeElement === el', 'function trapTab']) {
      assert.ok(!src.includes(copy), `${file} keeps no copy of the step: ${copy}`)
    }
  }
})

const contextMenu = () => code(read('../../components/ui/ContextMenu.vue'))

test('ContextMenu: records where focus was on the closed → open transition, before moving focus in', () => {
  const src = contextMenu()
  assert.match(src, /^import \{ openerFor, registerMenu, returnFocusFrom \} from '@\/lib\/dialogFocus'$/m)
  const watcher = block(src, /watch\(\s*\(\) => \[props\.open, props\.x, props\.y\] as const,([\s\S]*?)\{ immediate: true \},?\s*\)/, 'watcher')[1]
  const record = block(watcher, /if \(open && !was\) \{([\s\S]*?)\}/, 'closed → open branch')
  assert.match(record[1], /returnTo = openerFor\(document\.activeElement, document\.body, \[\]\)/)
  assert.ok(record.index < watcher.indexOf('place()'), 'recorded before place() moves focus')
  assert.match(watcher, /const was = !!prev\?\.\[0\]/)
  assert.match(watcher, /if \(!open && was && !closedByOutside\) returnFocus\(\)/)
})

test('ContextMenu: an item, Esc and Tab close it through the shared return; Esc in a submenu is the submenu\'s', () => {
  const src = contextMenu()
  assert.match(src, /function returnFocus\(\) \{\s*returnFocusFrom\(panel\.value, returnTo, document, \{ lostToBody: true \}\)\s*\}/)
  assert.match(src, /function closeAndReturn\(\) \{\s*returnFocus\(\)\s*emit\('close'\)\s*\}/)
  const panel = tag(src, /<div\s[^>]*role="menu"[^>]*>/, 'menu panel')
  assert.match(panel, /\s@click="closeAndReturn"/)
  assert.match(panel, /\s@keydown="onPanelKeydown"/)
  assert.match(panel, /\stabindex="-1"/)
  const esc = block(src, /if \(pressed === 'Escape'\) \{([\s\S]*?)\n {2}\}/, 'Escape branch')[1]
  // In order: the submenu's own Esc returns early, then the key is stopped and the menu closes.
  assert.match(esc, /\.closest\('\[data-submenu-panel\]'\)\) return\n[\s\S]*\bstopPropagation\(\)[\s\S]*\bcloseAndReturn\(\)/)
  const tab = block(src, /function onPanelKeydown\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/, 'onPanelKeydown')[1]
  assert.match(tab, /if \(e\.key !== 'Tab' \|\| isImeKey\(e\)\) return/)
  assert.match(tab, /closeAndReturn\(\)/)
  assert.doesNotMatch(tab, /preventDefault/, 'Tab goes on from the return target')
})

test('ContextMenu: an outside press closes it without moving focus', () => {
  const body = block(contextMenu(), /function onGlobalPointer\(e: PointerEvent\) \{([\s\S]*?)\n\}/, 'onGlobalPointer')[1]
  assert.match(body, /closedByOutside = true\s*emit\('close'\)/)
  assert.doesNotMatch(body, /returnFocus|closeAndReturn/)
})

test('ContextMenu: registered for the menu → dialog hand-over while open', () => {
  const src = contextMenu()
  const watcher = block(src, /watch\(\s*\(\) => \[props\.open, props\.x, props\.y\] as const,([\s\S]*?)\{ immediate: true \},?\s*\)/, 'watcher')[1]
  const toggle = block(watcher, /if \(open !== prev\?\.\[0\]\) \{([\s\S]*?)\n {4}\}/, 'open change branch')[1]
  assert.match(toggle, /unregisterMenu\?\.\(\)[\s\S]*unregisterMenu = open \? registerMenu\(\{ panel: \(\) => panel\.value, returnTo: \(\) => returnTo \}\) : null/)
  assert.match(block(src, /onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/, 'onBeforeUnmount')[1], /unregisterMenu\?\.\(\)/)
})
