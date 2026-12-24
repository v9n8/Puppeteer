// Unit tests for lib/dialogTrap.ts (focus moves into a dialog when it opens, and
// Tab / Shift+Tab cycle inside it): the decisions run on fake elements. The last
// tests read the source of lib/dialogTrapDom (the DOM Tab step over them), ui/Modal
// (which wires them), UpdateDialog and lib/updatePopup (whose own trap Modal
// replaced); dialogFocusRuntime.test.mjs mounts the real Modal.
// Run: node --test src/lib/__tests__/dialogTrap.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { TABBABLE, isTabbable, nextFocusIndex, openFocusTarget, tabTargets, tabbablesIn } from '../dialogTrap.ts'

// ── Fakes ───────────────────────────────────────────────────────────────────
function fakeDoc() {
  const doc = { activeElement: null }
  const all = []
  function node(name, parent = null) {
    const n = {
      name,
      parentNode: parent,
      removed: false,
      contains(x) {
        for (let p = x; p; p = p.parentNode) if (p === n) return true
        return false
      },
      get isConnected() {
        for (let p = n; p; p = p.parentNode) if (p.removed) return false
        return true
      },
      focus() { doc.activeElement = n },
    }
    all.push(n)
    return n
  }
  doc.body = node('body')
  return { doc, node }
}

/** A dialog in <body>: its panel, three controls and a static text node; an opener and a menu row outside. */
function scene() {
  const { doc, node } = fakeDoc()
  const panel = node('panel', doc.body)
  const a = node('a', panel)
  const b = node('b', panel)
  const c = node('c', panel)
  const text = node('text', panel)
  const opener = node('opener', doc.body)
  const menuRow = node('menuRow', doc.body)
  return { doc, node, panel, a, b, c, text, opener, menuRow, items: [a, b, c] }
}

const name = (n) => (n ? n.name : String(n))
const TAB = { key: 'Tab', shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, isComposing: false, keyCode: 9, defaultPrevented: false }
const tab = (over = {}) => ({ ...TAB, ...over })

function targets(s, e, active, over = {}) {
  return tabTargets(e, {
    isTop: true,
    panel: s.panel,
    active,
    body: s.doc.body,
    tabbables: () => s.items,
    ...over,
  })
}
/** The first choice: what Tab lands on when every control takes focus. */
const target = (...args) => targets(...args)?.[0] ?? null

// ── openFocusTarget ─────────────────────────────────────────────────────────
test('openFocusTarget: focus the dialog\'s own code put inside the panel is left alone', () => {
  const s = scene()
  for (const active of [s.b, s.text, s.panel]) {
    assert.equal(openFocusTarget({ open: true, panel: s.panel, isTop: true, active }), null, name(active))
  }
})

test('openFocusTarget: focus on <body>, on nothing or on the opener moves to the panel', () => {
  const s = scene()
  for (const active of [s.doc.body, null, s.opener]) {
    assert.equal(name(openFocusTarget({ open: true, panel: s.panel, isTop: true, active })), 'panel', name(active))
  }
})

test('openFocusTarget: closed, not rendered or not the top dialog by then: nothing is focused', () => {
  const s = scene()
  assert.equal(openFocusTarget({ open: false, panel: s.panel, isTop: true, active: s.opener }), null)
  assert.equal(openFocusTarget({ open: true, panel: null, isTop: true, active: s.opener }), null)
  assert.equal(openFocusTarget({ open: true, panel: undefined, isTop: true, active: s.opener }), null)
  assert.equal(openFocusTarget({ open: true, panel: s.panel, isTop: false, active: s.opener }), null)
})

// ── tabTargets ──────────────────────────────────────────────────────────────
test('tabTargets: Tab on the last control wraps to the first, Shift+Tab on the first to the last', () => {
  const s = scene()
  assert.equal(name(target(s, tab(), s.c)), 'a')
  assert.equal(name(target(s, tab({ shiftKey: true }), s.a)), 'c')
})

test('tabTargets: from a middle control Tab goes to the next one, Shift+Tab to the previous one', () => {
  const s = scene()
  assert.equal(name(target(s, tab(), s.b)), 'c')
  assert.equal(name(target(s, tab({ shiftKey: true }), s.b)), 'a')
  assert.equal(name(target(s, tab(), s.a)), 'b')
})

test('tabTargets: a control that refuses focus is followed by the next ones in the same direction, then the panel', () => {
  const s = scene()
  const names = (list) => list.map(name)
  assert.deepEqual(names(targets(s, tab(), s.b)), ['c', 'a', 'b', 'panel'])
  assert.deepEqual(names(targets(s, tab({ shiftKey: true }), s.b)), ['a', 'c', 'b', 'panel'])
  assert.deepEqual(names(targets(s, tab(), s.doc.body)), ['a', 'b', 'c', 'panel'])
  assert.deepEqual(names(targets(s, tab({ shiftKey: true }), s.panel)), ['c', 'b', 'a', 'panel'])
})

test('tabTargets: from the panel itself or a non-tabbable node inside it Tab enters at the first, Shift+Tab at the last', () => {
  const s = scene()
  for (const active of [s.panel, s.text]) {
    assert.equal(name(target(s, tab(), active)), 'a', name(active))
    assert.equal(name(target(s, tab({ shiftKey: true }), active)), 'c', name(active))
  }
})

test('tabTargets: focus lost to <body>, to nothing or with a removed element enters the top dialog', () => {
  const s = scene()
  // Removed from the page like a real node: no parent, so only isConnected tells it was lost.
  const gone = s.node('gone')
  gone.removed = true
  for (const active of [s.doc.body, null, gone]) {
    assert.equal(name(target(s, tab(), active)), 'a', name(active))
    assert.equal(name(target(s, tab({ shiftKey: true }), active)), 'c', name(active))
  }
})

test('tabTargets: focus in a layer outside the panel (a teleported menu row) is left alone, controls not even read', () => {
  const s = scene()
  let read = 0
  const to = tabTargets(tab(), {
    isTop: true, panel: s.panel, active: s.menuRow, body: s.doc.body,
    tabbables: () => { read++; return s.items },
  })
  assert.equal(to, null)
  assert.equal(read, 0)
})

test('tabTargets: a panel with no control keeps focus on the panel itself', () => {
  const s = scene()
  assert.deepEqual(targets(s, tab(), s.doc.body, { tabbables: () => [] }).map(name), ['panel'])
  assert.deepEqual(targets(s, tab({ shiftKey: true }), s.panel, { tabbables: () => [] }).map(name), ['panel'])
})

test('tabTargets: modifiers, IME composition, a key a handler already took, or another key are left alone', () => {
  const s = scene()
  for (const over of [
    { ctrlKey: true }, { altKey: true }, { metaKey: true },
    { isComposing: true }, { keyCode: 229 }, { defaultPrevented: true }, { key: 'Enter' },
  ]) {
    assert.equal(target(s, tab(over), s.b), null, JSON.stringify(over))
  }
})

test('tabTargets: a dialog that is not on top, or not rendered, leaves Tab alone', () => {
  const s = scene()
  assert.equal(target(s, tab(), s.doc.body, { isTop: false }), null)
  assert.equal(target(s, tab(), s.doc.body, { panel: null }), null)
})

// ── Tabbable filter ─────────────────────────────────────────────────────────
function candidate(name, {
  tabIndex = 0, contentEditable = false, attrs = {}, disabled = false, hiddenInput = false, inert = false, box = true,
  visibility = 'visible', media = false,
} = {}) {
  return {
    name,
    visibility,
    tabIndex,
    isContentEditable: contentEditable,
    getAttribute: (k) => attrs[k] ?? null,
    matches(selector) {
      if (selector === ':disabled, input[type="hidden"]') return disabled || hiddenInput
      if (selector === 'audio[controls], video[controls]') return media
      throw new Error(`matches: not modelled: ${selector}`)
    },
    closest(selector) {
      if (selector !== '[inert]') throw new Error(`closest: not modelled: ${selector}`)
      return inert ? {} : null
    },
    getClientRects: () => (box ? [{}] : []),
  }
}

test('TABBABLE lists the elements that can be in the Tab order', () => {
  assert.equal(TABBABLE,
    'button, input, select, textarea, a[href], iframe, details > summary:first-of-type, audio[controls], video[controls], [tabindex], [contenteditable="true"]')
})

test('isTabbable / tabbablesIn: skips disabled, tabindex -1, hidden inputs, inert, unlaid-out and invisible ones; DOM order kept', () => {
  const all = [
    candidate('button'),
    candidate('disabled', { disabled: true }),
    candidate('minusOne', { tabIndex: -1, attrs: { tabindex: '-1' } }),
    candidate('hiddenInput', { hiddenInput: true }),
    candidate('inert', { inert: true }),
    candidate('noBox', { box: false }),
    candidate('invisible', { visibility: 'hidden' }),
    candidate('collapsed', { visibility: 'collapse' }),
    candidate('region', { attrs: { tabindex: '0' } }),
    candidate('link'),
    candidate('frame'),
    candidate('summary'),
    // Media with controls read tabIndex -1 per spec, yet native Tab stops on them.
    candidate('video', { tabIndex: -1, media: true }),
    candidate('videoOut', { tabIndex: -1, media: true, attrs: { tabindex: '-1' } }),
    candidate('editable', { tabIndex: -1, contentEditable: true }),
    candidate('editableOut', { tabIndex: -1, contentEditable: true, attrs: { tabindex: '-1' } }),
  ]
  let asked = null
  const root = { querySelectorAll: (selector) => { asked = selector; return all } }
  const read = []
  // The computed visibility comes from the caller (getComputedStyle in the app).
  const visibilityOf = (el) => { read.push(el.name); return el.visibility }
  assert.deepEqual(tabbablesIn(root, visibilityOf).map((n) => n.name), ['button', 'region', 'link', 'frame', 'summary', 'video', 'editable'])
  assert.equal(asked, TABBABLE)
  assert.ok(read.includes('invisible') && read.includes('collapsed'), 'visibility is read for laid-out candidates')
  assert.equal(isTabbable(all[0], visibilityOf), true)
  assert.equal(isTabbable(all[2], visibilityOf), false)
  assert.equal(isTabbable(all[6], visibilityOf), false)
})

test('nextFocusIndex: Tab and Shift+Tab cycle inside the list', () => {
  assert.equal(nextFocusIndex(0, 4, false), 1)
  assert.equal(nextFocusIndex(3, 4, false), 0, 'Tab from the last wraps to the first')
  assert.equal(nextFocusIndex(0, 4, true), 3, 'Shift+Tab from the first wraps to the last')
  assert.equal(nextFocusIndex(2, 4, true), 1)
  assert.equal(nextFocusIndex(-1, 4, false), 0, 'focus outside the dialog: Tab enters at the first')
  assert.equal(nextFocusIndex(-1, 4, true), 3, 'Shift+Tab enters at the last')
  assert.equal(nextFocusIndex(0, 1, false), 0)
  assert.equal(nextFocusIndex(0, 0, false), -1)
})

// ── Source: wiring ──────────────────────────────────────────────────────────
const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// A commented-out line must not satisfy an assertion.
const code = (src) => src.replace(/<!--[\s\S]*?-->/g, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '')

test('lib/dialogTrap imports only ./imeKey.ts (safe for any bundle, the controller\'s too)', () => {
  const imports = code(read('../dialogTrap.ts')).match(/^import .*$/gm) ?? []
  assert.deepEqual(imports, ["import { isImeKey } from './imeKey.ts'"])
})

test('ui/Modal focuses its panel after the open render and handles Tab on its window listener while open', () => {
  const src = code(read('../../components/ui/Modal.vue'))
  assert.match(src, /^import \{ openFocusTarget \} from '@\/lib\/dialogTrap'$/m)
  assert.match(src, /^import \{ trapTab \} from '@\/lib\/dialogTrapDom'$/m)
  const dialogTag = src.match(/<div\s[^>]*role="dialog"[^>]*>/)
  assert.ok(dialogTag, 'dialog panel not found')
  assert.match(dialogTag[0], /\stabindex="-1"/)
  const panelClass = src.match(/const panelClass = computed\(\(\) =>\s*cn\(\s*'([^']*)'/)
  assert.ok(panelClass, 'panelClass base string not found')
  assert.match(panelClass[1], /(^| )outline-none( |$)/)
  const watcher = src.match(/watch\(\s*\(\) => props\.open,([\s\S]*?)\{ immediate: true \},?\s*\)/)
  assert.ok(watcher, 'open watcher not found')
  const opened = watcher[1].match(/if \(open\) \{([\s\S]*?)\} else \{/)
  assert.ok(opened, 'open branch not found')
  assert.match(opened[1], /^\s*removeKey = addKeydownNextTick\(window, onKey\)$/m)
  assert.match(opened[1], /^\s*dialogFocus\.opened\(\)\n\s*focusIn\(\)\s*$/m, 'focus moves in after the opener is recorded')
  const onKey = src.match(/function onKey\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/)
  assert.ok(onKey, 'onKey not found')
  assert.match(onKey[1], /^\s*if \(isImeKey\(e\)\) return\n\s*if \(e\.key === 'Escape' && isTopModal\(modalId\)\) close\(\)\n\s*else if \(e\.key === 'Tab'\) trapTab\(e, \{ isTop: isTopModal\(modalId\), panel: panel\.value \}\)\s*$/)
  assert.doesNotMatch(src, /function trapTab/, 'the DOM step lives in lib/dialogTrapDom')
  const focusIn = src.match(/function focusIn\(\) \{([\s\S]*?)\n\}/)
  assert.ok(focusIn, 'focusIn not found')
  assert.match(focusIn[1], /^\s*void nextTick\(\(\) => \{\s*openFocusTarget\(\{[^}]*\}\)\?\.focus\(\)\s*\}\)\s*$/)
})

test('lib/dialogTrapDom imports only ./dialogTrap.ts; trapTab prevents the key, then the first target that takes focus wins', () => {
  const src = code(read('../dialogTrapDom.ts'))
  assert.deepEqual(src.match(/^import .*$/gm) ?? [], ["import { tabbablesIn, tabTargets } from './dialogTrap.ts'"])
  const trapTab = src.match(/^export function trapTab\(e: KeyboardEvent, s: \{ isTop: boolean; panel: HTMLElement \| null \| undefined \}\): void \{([\s\S]*?)\n\}/m)
  assert.ok(trapTab, 'trapTab not found')
  assert.match(trapTab[1], /^\s*const \{ panel \} = s\n\s*const targets = tabTargets\(e, \{\n\s*isTop: s\.isTop,\n\s*panel,\n\s*active: document\.activeElement,\n\s*body: document\.body,\n/,
    'the caller\'s isTop and panel, the live focus')
  assert.match(trapTab[1], /const targets = tabTargets\(e, \{[\s\S]*\}\)\n\s*if \(!targets\) return\n\s*e\.preventDefault\(\)\n\s*for \(const el of targets\) \{\n\s*el\.focus\(\)\n\s*if \(document\.activeElement === el\) return\n\s*\}\s*$/,
    'the first candidate that takes focus wins')
  assert.match(trapTab[1], /^\s*tabbables: \(\) => \(panel \? tabbablesIn\(panel, \(el\) => getComputedStyle\(el\)\.visibility\) : \[\]\),$/m)
})

test('ui/Modal names the dialog by its #header slot when one is used', () => {
  const src = code(read('../../components/ui/Modal.vue'))
  const dialogTag = src.match(/<div\s[^>]*role="dialog"[^>]*>/)
  assert.ok(dialogTag, 'dialog panel not found')
  assert.match(dialogTag[0], /:aria-labelledby="!hideHeader && \(title \|\| slots\.header\) \? titleId : undefined"/)
  assert.match(src, /<div v-if="slots\.header" :id="titleId"[^>]*>\s*<slot name="header" \/>\s*<\/div>\s*<h3 v-else :id="titleId"[^>]*>\{\{ title \}\}<\/h3>/)
})

test('UpdateDialog leaves Tab to Modal and keeps its own first focus; nextFocusIndex moved out of lib/updatePopup', () => {
  const src = code(read('../../components/UpdateDialog.vue'))
  assert.doesNotMatch(src, /'Tab'|nextFocusIndex|addEventListener\('keydown'|FOCUSABLE/)
  assert.match(src, /await nextTick\(\)\n\s*focusPrimary\(\)/)
  assert.doesNotMatch(read('../updatePopup.ts'), /nextFocusIndex/)
})
