// Unit tests for lib/dialogFocus.ts (focus goes back to whatever opened a dialog
// or a menu when it closes), run on the real Vue scheduler with a fake document:
// a dialog's watcher records the opener and schedules the return before the
// render that removes its panel; the return runs once that render has run.
// The last tests read the source of ui/Modal, ui/DropdownMenu and SyncDiffModal;
// dialogFocusRuntime.test.mjs mounts the real Modal and DropdownMenu,
// overlayFocusRuntime.test.mjs the Drawer, ContextMenu and image viewer.
// Run: node --test src/lib/__tests__/dialogFocus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  focusReturnTarget,
  heirOf,
  openerFor,
  registerMenu,
  returnFocusFrom,
  trackDialogFocus,
} from '../dialogFocus.ts'
import { pushModal, removeModal } from '../modalStack.ts'

const settle = () => new Promise((r) => setTimeout(r, 0))

// A tiny DOM: nodes hang off `parent`; a node is connected while its chain
// reaches <body> without a detached link; focus() works like a browser's
// (only on a connected, enabled node); removing a panel with focus inside
// drops focus to <body>.
function scene() {
  const doc = {
    activeElement: null,
    body: null,
    lightbox: null,
    querySelector: (sel) => (sel === '[aria-modal="true"]' ? doc.lightbox : null),
  }
  function node(name, parent, { attached = true } = {}) {
    const n = {
      name,
      parent,
      detached: !attached,
      disabled: false,
      get isConnected() { return reachesBody(n) },
      matches: (sel) => sel === ':disabled' && n.disabled,
      contains(other) {
        for (let p = other; p; p = p.parent) if (p === n) return true
        return false
      },
      focus: () => { if (n.isConnected && !n.disabled) doc.activeElement = n },
    }
    return n
  }
  function reachesBody(n) {
    for (let p = n; p; p = p.parent) {
      if (p.detached) return false
      if (p === doc.body) return true
    }
    return false
  }
  doc.body = node('body', null)
  doc.activeElement = doc.body
  function detach(n) {
    const lost = n.contains(doc.activeElement)
    n.detached = true
    if (lost) doc.activeElement = doc.body
  }

  const live = []
  // Mirrors ui/Modal: the `open` watcher (stack + focus tracking) runs before the
  // render that adds / removes the panel; tests call the two steps in the order
  // one scheduler flush would.
  function dialog(name) {
    const id = Symbol(name)
    const panel = node(`${name} panel`, doc.body, { attached: false })
    let rendered = false
    const f = trackDialogFocus(id, () => (rendered ? panel : null), doc)
    const d = {
      panel,
      button: node(`${name} button`, panel),
      isOpen: false,
      watchOpen() { pushModal(id); f.opened(); d.isOpen = true },
      watchClose() { removeModal(id); f.closed(); d.isOpen = false },
      render() {
        rendered = d.isOpen
        if (rendered) panel.detached = false
        else detach(panel)
      },
      open() { d.watchOpen(); d.render() },
      close() { d.watchClose(); d.render() },
      tracker: f,
    }
    live.push(d)
    return d
  }
  // Mirrors ui/DropdownMenu: registered while open; an item / Esc / Tab closes
  // it through returnFocusFrom, then the panel goes.
  function menu(parent = doc.body) {
    const trigger = node('trigger', parent)
    const panel = node('menu panel', doc.body, { attached: false })
    const row = node('row', panel)
    const sub = node('submenu panel', panel)
    const subRow = node('submenu row', sub)
    let unregister = null
    const m = {
      trigger, panel, row, subRow,
      open() {
        panel.detached = false
        unregister = registerMenu({ panel: () => (panel.detached ? null : panel), returnTo: () => trigger })
      },
      closeToTrigger() {
        returnFocusFrom(panel, trigger, doc)
        m.close()
      },
      close() {
        unregister?.()
        unregister = null
        detach(panel)
      },
    }
    live.push({ close: () => m.close(), get isOpen() { return !!unregister } })
    return m
  }
  // Mirrors ui/Drawer: tracked but not on lib/modalStack. While open its aria-modal
  // panel is the top layer; after `close()` the panel stays in the page (the leave
  // transition) until `leaveEnd()`.
  function drawer(name) {
    const panel = node(`${name} panel`, doc.body, { attached: false })
    const f = trackDialogFocus(Symbol(name), () => (panel.detached ? null : panel), doc)
    const d = {
      panel,
      button: node(`${name} button`, panel),
      isOpen: false,
      open() { f.opened(); d.isOpen = true; panel.detached = false; doc.lightbox = panel },
      close() { f.closed(); d.isOpen = false },
      leaveEnd() {
        detach(panel)
        if (doc.lightbox === panel) doc.lightbox = null
      },
    }
    live.push({ close: () => { d.close(); d.leaveEnd() }, get isOpen() { return d.isOpen } })
    return d
  }
  const extraIds = []
  return {
    doc, node, detach, dialog, menu, drawer,
    pushUntracked() { const id = Symbol('overlay'); extraIds.push(id); pushModal(id) },
    async cleanup() {
      for (const d of live) if (d.isOpen) d.close()
      for (const id of extraIds) removeModal(id)
      await settle()
    },
  }
}

// Runs a scenario and always resets the shared module state (stack, tracked dialogs, menus).
async function play(fn) {
  const s = scene()
  try { await fn(s) } finally { await s.cleanup() }
}

test('dialogFocus: closing with focus on <body> returns it to the opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  assert.equal(s.doc.activeElement, s.doc.body, 'the panel is gone, focus fell to <body>')
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: focus still inside the closing panel when the return runs goes to the opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.watchClose() // the return runs before the panel is removed
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: an opener removed from the page is skipped without an error', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  s.detach(x)
  await settle()
  assert.equal(s.doc.activeElement, s.doc.body)
}))

test('dialogFocus: a disabled opener is not focused', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  x.disabled = true
  let tried = false
  const focus = x.focus
  x.focus = function () { tried = true; focus.call(this) }
  a.close()
  await settle()
  assert.equal(tried, false, 'focus() was not called on the disabled opener')
  assert.equal(s.doc.activeElement, s.doc.body)
}))

test('dialogFocus: a dialog opened with focus on <body> or nothing moves no focus', () => play(async (s) => {
  const a = s.dialog('A')
  a.open()
  a.close()
  await settle()
  assert.equal(s.doc.activeElement, s.doc.body)

  s.doc.activeElement = null
  const b = s.dialog('B')
  b.open()
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, null)
}))

test('dialogFocus: focus the action moved outside the dialog stays there', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  const y = s.node('Y', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  y.focus()
  await settle()
  assert.equal(s.doc.activeElement, y)
}))

test('dialogFocus: the opener behind a dialog that is still open is not focused', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  const c = s.dialog('C')
  c.open()
  x.focus() // a control behind C, focused by script
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  await settle()
  assert.notEqual(s.doc.activeElement, x)
}))

test('dialogFocus: an open overlay that is not tracked (WindowsOverlay) blocks the return', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  s.pushUntracked()
  a.close()
  await settle()
  assert.notEqual(s.doc.activeElement, x)
}))

test('dialogFocus: an aria-modal layer outside the stack (a drawer) blocks the return', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  s.doc.lightbox = s.node('lightbox', s.doc.body)
  a.close()
  await settle()
  assert.notEqual(s.doc.activeElement, x)
}))

test('dialogFocus: closing a dialog opened from inside another returns focus into the one below', () => play(async (s) => {
  const d = s.dialog('D')
  d.open() // opened with focus on <body>: no opener of its own
  const x = s.node('X', d.panel)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: a dialog that opens after one closed takes over its opener (close, render, open)', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  const b = s.dialog('B')
  b.open() // same flush, focus on <body>
  await settle()
  assert.notEqual(s.doc.activeElement, x, 'no focus behind B')
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: a dialog that opens before the closing one rendered takes over its opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  const b = s.dialog('B')
  b.watchOpen() // records A's button, about to go
  a.watchClose()
  a.render()
  b.render()
  await settle()
  assert.notEqual(s.doc.activeElement, x, 'no focus behind B')
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: the next dialog keeps the field it focused, and still ends on the first opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.close()
  const b = s.dialog('B')
  b.open()
  b.button.focus()
  await settle()
  assert.equal(s.doc.activeElement, b.button)
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: two dialogs in a row, the second after the first returned, both end on the opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
  const b = s.dialog('B')
  b.open()
  b.button.focus()
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('dialogFocus: closed() without opened() does nothing', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  const a = s.dialog('A')
  x.focus()
  a.tracker.closed()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('focusReturnTarget: decision table', () => {
  const s = scene()
  const x = s.node('X', s.doc.body)
  const panel = s.node('panel', s.doc.body)
  const inPanel = s.node('in panel', panel)
  const other = s.node('other', s.doc.body)
  const base = { opener: x, active: s.doc.body, body: s.doc.body, closedPanel: panel, top: null }
  assert.equal(focusReturnTarget(base), x)
  assert.equal(focusReturnTarget({ ...base, active: null }), x)
  assert.equal(focusReturnTarget({ ...base, active: inPanel }), x)
  assert.equal(focusReturnTarget({ ...base, opener: null }), null)
  assert.equal(focusReturnTarget({ ...base, active: other }), null)
  assert.equal(focusReturnTarget({ ...base, top: 'unknown' }), null)
  assert.equal(focusReturnTarget({ ...base, top: other }), null)
  const below = s.node('below', s.doc.body)
  const inBelow = s.node('in below', below)
  assert.equal(focusReturnTarget({ ...base, opener: inBelow, top: below }), inBelow)
  x.disabled = true
  assert.equal(focusReturnTarget(base), null)
  x.disabled = false
  s.detach(x)
  assert.equal(focusReturnTarget(base), null)
})

test('heirOf: only a later dialog without an opener of its own inherits', () => {
  const s = scene()
  const x = s.node('X', s.doc.body)
  const closedPanel = s.node('A panel', s.doc.body)
  const inA = s.node('in A', closedPanel)
  const own = s.node('own', s.doc.body)
  const gone = s.node('gone', s.doc.body, { attached: false })
  const a = { opener: x, seq: 5 }
  assert.equal(heirOf(a, [{ opener: own, seq: 6 }], closedPanel), null)
  const none = { opener: null, seq: 6 }
  assert.equal(heirOf(a, [none], closedPanel), none)
  const inside = { opener: inA, seq: 7 }
  assert.equal(heirOf(a, [inside], closedPanel), inside)
  const detached = { opener: gone, seq: 7 }
  assert.equal(heirOf(a, [detached], closedPanel), detached)
  assert.equal(heirOf(a, [{ opener: null, seq: 4 }], closedPanel), null, 'a dialog below never inherits')
  const newest = { opener: null, seq: 9 }
  assert.equal(heirOf(a, [none, newest], closedPanel), newest)
  assert.equal(heirOf({ opener: null, seq: 5 }, [none], closedPanel), null)
  assert.equal(heirOf({ opener: gone, seq: 5 }, [none], closedPanel), null)
})

test('openerFor: focus in an open menu resolves to its trigger; <body> or nothing is no opener', () => {
  const s = scene()
  const x = s.node('X', s.doc.body)
  const panel = s.node('menu panel', s.doc.body)
  const row = s.node('row', panel)
  const trigger = s.node('trigger', s.doc.body)
  const menus = [{ panel: () => panel, returnTo: () => trigger }]
  assert.equal(openerFor(x, s.doc.body, menus), x)
  assert.equal(openerFor(row, s.doc.body, menus), trigger)
  assert.equal(openerFor(panel, s.doc.body, menus), trigger)
  assert.equal(openerFor(s.doc.body, s.doc.body, menus), null)
  assert.equal(openerFor(null, s.doc.body, menus), null)
  assert.equal(openerFor(row, s.doc.body, [{ panel: () => null, returnTo: () => trigger }]), row)
})

test('returnFocusFrom: focus in the menu (or its submenu) goes to the trigger', () => play(async (s) => {
  const m = s.menu()
  m.open()
  m.row.focus()
  returnFocusFrom(m.panel, m.trigger, s.doc)
  assert.equal(s.doc.activeElement, m.trigger)
  m.subRow.focus()
  returnFocusFrom(m.panel, m.trigger, s.doc)
  assert.equal(s.doc.activeElement, m.trigger)
}))

test('returnFocusFrom: focus outside the menu, or no usable trigger, moves nothing', () => play(async (s) => {
  const m = s.menu()
  m.open()
  const y = s.node('Y', s.doc.body)
  y.focus()
  returnFocusFrom(m.panel, m.trigger, s.doc)
  assert.equal(s.doc.activeElement, y)
  m.row.focus()
  returnFocusFrom(m.panel, null, s.doc)
  returnFocusFrom(null, m.trigger, s.doc)
  m.trigger.disabled = true
  returnFocusFrom(m.panel, m.trigger, s.doc)
  m.trigger.disabled = false
  const gone = s.node('gone', s.doc.body, { attached: false })
  returnFocusFrom(m.panel, gone, s.doc)
  assert.equal(s.doc.activeElement, m.row)
}))

test('returnFocusFrom: never behind a dialog on top; a menu inside the top dialog still returns', () => play(async (s) => {
  const m = s.menu()
  m.open()
  m.row.focus()
  const d = s.dialog('D')
  d.open()
  m.row.focus() // the dialog focuses nothing, the row keeps focus
  returnFocusFrom(m.panel, m.trigger, s.doc)
  assert.equal(s.doc.activeElement, m.row)
  m.close()

  const inner = s.menu(d.panel)
  inner.open()
  inner.row.focus()
  returnFocusFrom(inner.panel, inner.trigger, s.doc)
  assert.equal(s.doc.activeElement, inner.trigger)
}))

test('menu item opens a dialog, real-click order: the dialog renders before the menu closes', () => play(async (s) => {
  const m = s.menu()
  m.open()
  m.row.focus()
  const d = s.dialog('D')
  d.open() // flush between the row's and the panel's click listeners
  m.closeToTrigger()
  assert.notEqual(s.doc.activeElement, m.trigger, 'no focus behind the dialog')
  d.close()
  await settle()
  assert.equal(s.doc.activeElement, m.trigger)
}))

test('menu item opens a dialog, scripted order: the menu closes first', () => play(async (s) => {
  const m = s.menu()
  m.open()
  m.row.focus()
  m.closeToTrigger()
  assert.equal(s.doc.activeElement, m.trigger)
  const d = s.dialog('D')
  d.open()
  d.close()
  await settle()
  assert.equal(s.doc.activeElement, m.trigger)
}))

test('drawer: its own panel, still leaving, does not block the return to its opener', () => play(async (s) => {
  const x = s.node('X', s.doc.body)
  x.focus()
  const d = s.drawer('D')
  d.open()
  d.button.focus()
  d.close()
  await settle()
  assert.equal(s.doc.lightbox, d.panel, 'the panel is still in the page')
  assert.equal(s.doc.activeElement, x)

  d.leaveEnd()
  d.open()
  s.doc.activeElement = s.doc.body // a WebKit click inside the drawer
  d.close()
  await settle()
  assert.equal(s.doc.activeElement, x)
}))

test('drawer: a dialog opened from inside the open drawer returns into it', () => play(async (s) => {
  const e = s.node('E', s.doc.body)
  e.focus()
  const d = s.drawer('D')
  d.open()
  d.button.focus()
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  await settle()
  assert.equal(s.doc.activeElement, d.button)
  assert.equal(d.isOpen, true)
}))

test('drawer: a dialog opened from behind the open drawer does not return there', () => play(async (s) => {
  const d = s.drawer('D')
  d.open()
  const x = s.node('X', s.doc.body)
  x.focus() // a control behind D, focused by script
  const a = s.dialog('A')
  a.open()
  a.button.focus()
  a.close()
  await settle()
  assert.notEqual(s.doc.activeElement, x)
}))

test('drawer: a dialog opened as the drawer closes takes over the drawer\'s opener', () => play(async (s) => {
  const e = s.node('E', s.doc.body)
  e.focus()
  const d = s.drawer('D')
  d.open()
  d.button.focus()
  // One handler closes the drawer and opens the editor (Calendar's Edit).
  const b = s.dialog('B')
  d.close()
  b.open()
  await settle()
  assert.notEqual(s.doc.activeElement, e, 'no focus behind B')
  d.leaveEnd()
  b.close()
  await settle()
  assert.equal(s.doc.activeElement, e)
}))

test('drawer: a menu in a confirm over the drawer returns into the confirm; the confirm returns into the drawer', () => play(async (s) => {
  const d = s.drawer('D')
  d.open()
  d.button.focus()
  const a = s.dialog('A')
  a.open()
  const r = s.node('R', a.panel)
  r.focus()
  const m = s.menu()
  m.open()
  m.row.focus()
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, r, 'the confirm, not the drawer, is the top layer')
  m.close()
  a.close()
  await settle()
  assert.equal(s.doc.activeElement, d.button)
}))

test('returnFocusFrom lostToBody: focus in the menu, or lost to <body>, goes to the return target', () => play(async (s) => {
  const m = s.menu()
  m.open()
  const r = s.node('R', s.doc.body)
  m.row.focus()
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, r)
  m.subRow.focus()
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, r)

  s.doc.activeElement = s.doc.body
  returnFocusFrom(m.panel, r, s.doc)
  assert.equal(s.doc.activeElement, s.doc.body, 'not without the option (DropdownMenu)')
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, r)
  s.doc.activeElement = null
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, r)
}))

test('returnFocusFrom lostToBody: focus the action put outside the menu stays there', () => play(async (s) => {
  const m = s.menu()
  m.open()
  const r = s.node('R', s.doc.body)
  const y = s.node('Y', s.doc.body)
  y.focus()
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, y)
}))

test('returnFocusFrom lostToBody: no return target (opened from <body> or nothing) moves nothing', () => play(async (s) => {
  const m = s.menu()
  m.open()
  for (const active of [s.doc.body, null]) {
    const target = openerFor(active, s.doc.body, [])
    assert.equal(target, null)
    m.row.focus()
    returnFocusFrom(m.panel, target, s.doc, { lostToBody: true })
    assert.equal(s.doc.activeElement, m.row)
    s.doc.activeElement = s.doc.body
    returnFocusFrom(m.panel, target, s.doc, { lostToBody: true })
    assert.equal(s.doc.activeElement, s.doc.body)
  }
}))

test('returnFocusFrom lostToBody: a removed or disabled return target is skipped without an error', () => play(async (s) => {
  const m = s.menu()
  m.open()
  const gone = s.node('gone', s.doc.body)
  s.detach(gone)
  const off = s.node('off', s.doc.body)
  off.disabled = true
  for (const target of [gone, off]) {
    m.row.focus()
    returnFocusFrom(m.panel, target, s.doc, { lostToBody: true })
    assert.equal(s.doc.activeElement, m.row)
    s.doc.activeElement = s.doc.body
    returnFocusFrom(m.panel, target, s.doc, { lostToBody: true })
    assert.equal(s.doc.activeElement, s.doc.body)
  }
}))

test('returnFocusFrom lostToBody: never behind a dialog on top', () => play(async (s) => {
  const m = s.menu()
  m.open()
  const r = s.node('R', s.doc.body)
  const d = s.dialog('D')
  d.open()
  s.doc.activeElement = s.doc.body
  returnFocusFrom(m.panel, r, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, s.doc.body)
}))

test('point menu → dialog: a dialog opening while focus is in the closing menu records its return target', () => play(async (s) => {
  const m = s.menu()
  m.open() // registered with its return target (the fixture's trigger stands for it)
  m.row.focus()
  const d = s.dialog('D')
  d.watchOpen() // the item asked the menu to close; it is still registered
  returnFocusFrom(m.panel, m.trigger, s.doc, { lostToBody: true })
  assert.equal(s.doc.activeElement, m.row, 'blocked: the dialog is on top')
  d.render()
  m.close()
  d.close()
  await settle()
  assert.equal(s.doc.activeElement, m.trigger)
}))

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

test('ui/Modal records the opener on open and returns focus on close and on unmount while open', () => {
  const src = read('../../components/ui/Modal.vue')
  assert.match(src, /import \{ trackDialogFocus \} from '@\/lib\/dialogFocus'/)
  assert.match(src, /const dialogFocus = trackDialogFocus\(modalId, \(\) => panel\.value\)/)
  const watcher = src.match(/watch\(\s*\(\) => props\.open,([\s\S]*?)\{ immediate: true \},?\s*\)/)
  assert.ok(watcher, 'open watcher not found')
  const branches = watcher[1].match(/if \(open\) \{([\s\S]*?)\} else \{([\s\S]*?)\}/)
  assert.ok(branches, 'open / else branches not found')
  assert.match(branches[1], /dialogFocus\.opened\(\)/)
  assert.match(branches[2], /dialogFocus\.closed\(\)/)
  const unmount = src.match(/onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(unmount, 'onBeforeUnmount not found')
  assert.match(unmount[1], /dialogFocus\.closed\(\)/)
  const dialogTag = src.match(/<div\s[^>]*role="dialog"[^>]*>/)
  assert.ok(dialogTag, 'dialog panel not found')
  assert.match(dialogTag[0], /ref="panel"/)
  // The overlay click sits on a scrim hidden from screen readers, not on the backdrop
  // that holds the dialog (lint refuses role="presentation" there: the X inside is focusable).
  const backdrop = src.match(/<div\s[^>]*class="ui-backdrop[^>]*>/)
  assert.ok(backdrop, 'backdrop not found')
  assert.doesNotMatch(backdrop[0], /@click|role=/)
  assert.match(src, /<div aria-hidden="true" class="absolute inset-0 -z-10" @click="onOverlayClick" \/>/)
})

test('ui/DropdownMenu returns focus to its trigger on item, Esc and Tab, not on an outside click', () => {
  const src = read('../../components/ui/DropdownMenu.vue')
  assert.match(src, /import \{ registerMenu, returnFocusFrom \} from '@\/lib\/dialogFocus'/)
  assert.match(src, /function closeToTrigger\(\) \{\s*returnFocusFrom\(panel\.value, triggerButton\(\)\)\s*close\(\)\s*\}/)
  const onDoc = src.match(/function onDoc\(e: Event\) \{([\s\S]*?)\n\}/)
  assert.ok(onDoc, 'onDoc not found')
  assert.match(onDoc[1], /close\(\)/)
  assert.doesNotMatch(onDoc[1], /closeToTrigger/)
  const onPanelKeydown = src.match(/function onPanelKeydown\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/)
  assert.ok(onPanelKeydown, 'onPanelKeydown not found')
  assert.match(onPanelKeydown[1], /'Tab'[\s\S]*closeToTrigger\(\)/)
  assert.doesNotMatch(onPanelKeydown[1], /preventDefault/, 'Tab goes on from the trigger')
  const panelTag = src.match(/<div\s[^>]*role="menu"[^>]*>/)
  assert.ok(panelTag, 'menu panel not found')
  assert.match(panelTag[0], /tabindex="-1"/)
  assert.match(panelTag[0], /@click="closeToTrigger"/)
  assert.match(panelTag[0], /@keydown="onPanelKeydown"/)
  assert.match(src, /<span\s[^>]*role="presentation"[^>]*@click="toggle"/)
  const setOpen = src.match(/function setOpen\(v: boolean\) \{([\s\S]*?)\n\}/)
  assert.ok(setOpen, 'setOpen not found')
  assert.match(setOpen[1], /unregisterMenu\?\.\(\)/)
  assert.match(setOpen[1], /registerMenu\(\{ panel: \(\) => panel\.value, returnTo: triggerButton \}\)/)
  const unmount = src.match(/onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(unmount, 'onBeforeUnmount not found')
  assert.match(unmount[1], /unregisterMenu\?\.\(\)/)
})

test('SyncDiffModal leaves the return and Tab to Modal and keeps its own focus-in', () => {
  const src = read('../../components/SyncDiffModal.vue')
  assert.doesNotMatch(src, /\bopener\b/)
  assert.match(src, /await nextTick\(\)\s*root\.value\?\.focus\(\)/)
  assert.doesNotMatch(src, /function onKeydown|@keydown|'Tab'|FOCUSABLE/)
})
