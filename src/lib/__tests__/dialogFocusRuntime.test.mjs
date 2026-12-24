// Runtime tests for focus return in the real ui/Modal and ui/DropdownMenu (with
// lib/dialogFocus behind them): the SFCs are compiled by Vite and mounted by Vue's
// custom renderer on the in-memory element tree of ./codexContextRuntime/. The
// tree has no focus model, so a local wrapper of its node ops adds one, like a
// browser's: focus() works on a connected, enabled element; removing an element
// that holds focus drops it to <body>.
//
// Run: node --test src/lib/__tests__/dialogFocusRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, body, findAll, nodeOps } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, markRaw, nextTick, ref } = await import('vue')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')

const T = { timeout: 120_000 }
globalThis.ResizeObserver = class { observe() {} disconnect() {} }

// ── Focus model ─────────────────────────────────────────────────────────────
function isConnected(node) {
  for (let n = node; n; n = n.parentNode) if (n === body) return true
  return false
}
function addFocus(el) {
  // Vue never wraps a real DOM element in a reactive proxy (`ref(el)` keeps the
  // element); a plain object it would, and `panel.value.contains(x)` would then
  // compare x with the proxy.
  markRaw(el)
  Object.defineProperty(el, 'isConnected', { get: () => isConnected(el), configurable: true })
  el.focus = () => { if (isConnected(el) && !el.disabled) document.activeElement = el }
  el.matches = (selector) => {
    if (selector === ':disabled') return el.disabled
    if (selector === '[role^="menuitem"]') return String(el.attrs.role ?? '').startsWith('menuitem')
    throw new Error(`matches: selector not modelled: ${selector}`)
  }
  const query = el.querySelector.bind(el)
  el.querySelector = (selector) => {
    // DropdownMenu's trigger lookup.
    if (selector === 'button, [href], [tabindex]:not([tabindex="-1"])') {
      return findAll(el, (n) => n !== el && n.nodeType === 1 &&
        (n.tagName === 'BUTTON' || n.attrs.href !== undefined ||
          (n.attrs.tabindex !== undefined && String(n.attrs.tabindex) !== '-1')))[0] ?? null
    }
    return query(selector)
  }
  return el
}
addFocus(body)
const focusNodeOps = {
  ...nodeOps,
  createElement: (tag) => addFocus(nodeOps.createElement(tag)),
  remove(child) {
    const lost = child.contains(document.activeElement)
    nodeOps.remove(child)
    if (lost) document.activeElement = body
  },
}
const { createApp } = createRenderer(focusNodeOps)

// Document listeners (DropdownMenu's Esc / outside press), so `fire` can reach them
// after the bubbling path; dom.mjs keeps its own copy private.
const docListeners = {}
const addDocListener = document.addEventListener
const removeDocListener = document.removeEventListener
document.addEventListener = (type, fn, opt) => { (docListeners[type] ??= new Set()).add(fn); addDocListener(type, fn, opt) }
document.removeEventListener = (type, fn, opt) => { docListeners[type]?.delete(fn); removeDocListener(type, fn, opt) }

let vite, Modal, DropdownMenu, DropdownItem, i18n
before(async () => {
  vite = await startVite()
  Modal = (await vite.load('src/components/ui/Modal.vue')).default
  DropdownMenu = (await vite.load('src/components/ui/DropdownMenu.vue')).default
  DropdownItem = (await vite.load('src/components/ui/DropdownItem.vue')).default
  ;({ i18n } = await vite.load('src/i18n/index.ts'))
  // The fake document has no selector engine: answer lib/dialogFocus's aria-modal lookup.
  document.querySelector = (selector) =>
    selector === '[aria-modal="true"]' ? findAll(body, (n) => n.attrs?.['aria-modal'] === 'true')[0] ?? null : null
}, T)
after(async () => { await vite?.close() })

async function mount(render) {
  const root = focusNodeOps.createElement('div')
  body.append(root)
  document.activeElement = body
  const app = createApp(defineComponent({ setup: () => render }))
  app.config.warnHandler = () => {}
  app.use(i18n)
  app.mount(root)
  await settle()
  return {
    unmount() {
      app.unmount()
      focusNodeOps.remove(root)
    },
  }
}

// Elements carry the whole app through Vue's back-references: compare short labels so a
// failing assertion does not try to print them.
const label = (n) => (n === body ? 'body' : n ? `${n.tagName}[${n.attrs['data-t'] ?? n.attrs.role ?? ''}]` : String(n))
const byAttr = (name, value) => findAll(body, (n) => n.attrs?.[name] === value)[0] ?? null

/**
 * Bubbles an event from `target` up to document. With `checkpoint`, microtasks (Vue's
 * render) run between the listeners of two elements, as they do for a real user
 * click or key in a browser; without it everything runs in one go, as for a
 * scripted `.click()`. Returns the event.
 */
async function fire(target, type, init = {}, { checkpoint = false } = {}) {
  const event = {
    type, target, currentTarget: null, defaultPrevented: false, stopped: false, isComposing: false, keyCode: 0, ...init,
    stopPropagation() { this.stopped = true },
    stopImmediatePropagation() { this.stopped = true },
    preventDefault() { this.defaultPrevented = true },
  }
  const path = []
  for (let n = target; n; n = n.parentNode) path.push(n)
  for (const node of path) {
    if (event.stopped) break
    const fns = [...(node.handlers?.[type] ?? [])]
    if (!fns.length) continue
    event.currentTarget = node
    for (const fn of fns) fn(event)
    if (checkpoint) await nextTick()
  }
  if (!event.stopped) {
    event.currentTarget = document
    for (const fn of [...(docListeners[type] ?? [])]) fn(event)
  }
  return event
}

test('Modal: closing returns focus to the element that opened it', T, async () => {
  const open = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'X' }, 'X'),
    h(Modal, { open: open.value, title: 'Dialog' }, { default: () => h('button', { 'data-t': 'inner' }, 'Inner') }),
  ])
  try {
    const x = byAttr('data-t', 'X')
    x.focus()
    open.value = true
    await settle()
    byAttr('data-t', 'inner').focus()
    open.value = false
    await settle()
    assert.ok(!byAttr('role', 'dialog'), 'the dialog is gone')
    assert.equal(label(document.activeElement), label(x))
  } finally { m.unmount() }
})

test('Modal: unmounted while open (parent v-if) still returns focus', T, async () => {
  const show = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'X' }, 'X'),
    show.value ? h(Modal, { open: true, title: 'Dialog' }, { default: () => h('button', { 'data-t': 'inner' }, 'Inner') }) : null,
  ])
  try {
    const x = byAttr('data-t', 'X')
    x.focus()
    show.value = true
    await settle()
    byAttr('data-t', 'inner').focus()
    show.value = false
    await settle()
    assert.equal(label(document.activeElement), label(x))
  } finally { m.unmount() }
})

test('Modal: mounted already open records its opener and returns to it', T, async () => {
  const show = ref(false)
  const open = ref(true)
  const m = await mount(() => [
    h('button', { 'data-t': 'X' }, 'X'),
    show.value ? h(Modal, { open: open.value, title: 'Dialog' }, { default: () => h('button', { 'data-t': 'inner' }, 'Inner') }) : null,
  ])
  try {
    const x = byAttr('data-t', 'X')
    x.focus()
    show.value = true
    await settle()
    byAttr('data-t', 'inner').focus()
    open.value = false
    await settle()
    assert.equal(label(document.activeElement), label(x))
  } finally { m.unmount() }
})

// A ⋯ menu whose row opens a confirm-like dialog; Cancel closes it.
async function mountMenuWithDialog() {
  const dialogOpen = ref(false)
  const m = await mount(() => [
    h(DropdownMenu, null, {
      trigger: () => h('button', { 'data-t': 'trigger' }, 'More'),
      default: () => h(DropdownItem, { onClick: () => { dialogOpen.value = true } }, () => 'Delete'),
    }),
    h(Modal, { open: dialogOpen.value, title: 'Delete?' }, {
      default: () => h('button', { 'data-t': 'cancel', onClick: () => { dialogOpen.value = false } }, 'Cancel'),
    }),
  ])
  const trigger = byAttr('data-t', 'trigger')
  trigger.focus()
  await fire(trigger, 'click')
  await settle()
  const row = byAttr('role', 'menuitem')
  assert.ok(row, 'the menu is open')
  row.focus()
  return { m, trigger, row }
}

test('DropdownMenu → dialog, real-click order: Cancel lands on the trigger, never behind the dialog', T, async () => {
  const { m, trigger, row } = await mountMenuWithDialog()
  try {
    await fire(row, 'click', {}, { checkpoint: true })
    assert.ok(byAttr('role', 'dialog'), 'the dialog rendered before the menu closed')
    assert.notEqual(label(document.activeElement), label(trigger), 'no focus behind the open dialog')
    await settle()
    assert.ok(!byAttr('role', 'menu'), 'the menu closed')
    await fire(byAttr('data-t', 'cancel'), 'click')
    await settle()
    assert.ok(!byAttr('role', 'dialog'))
    assert.equal(label(document.activeElement), label(trigger))
  } finally { m.unmount() }
})

test('DropdownMenu → dialog, scripted order: Cancel lands on the trigger', T, async () => {
  const { m, trigger, row } = await mountMenuWithDialog()
  try {
    await fire(row, 'click')
    assert.equal(label(document.activeElement), label(trigger), 'the menu handed focus back before the dialog rendered')
    await settle()
    assert.ok(byAttr('role', 'dialog'))
    byAttr('data-t', 'cancel').focus()
    await fire(byAttr('data-t', 'cancel'), 'click')
    await settle()
    assert.equal(label(document.activeElement), label(trigger))
  } finally { m.unmount() }
})

// A menu with rows and a small form (search field, plain button), like the
// session-link and checklist menus.
async function mountFormMenu() {
  const m = await mount(() => [
    h(DropdownMenu, null, {
      trigger: () => h('button', { 'data-t': 'trigger' }, 'More'),
      default: () => [
        h(DropdownItem, null, () => 'Row'),
        h('div', { onClick: (e) => e.stopPropagation() }, [
          h('input', { type: 'text', 'data-t': 'field' }),
          h('button', { type: 'button', 'data-t': 'plain' }, 'Add'),
        ]),
      ],
    }),
  ])
  const trigger = byAttr('data-t', 'trigger')
  trigger.focus()
  await fire(trigger, 'click')
  await settle()
  assert.ok(byAttr('role', 'menu'), 'the menu is open')
  return { m, trigger }
}

test('DropdownMenu: Tab from a row closes the menu, focus on the trigger, key not prevented', T, async () => {
  const { m, trigger } = await mountFormMenu()
  try {
    const row = byAttr('role', 'menuitem')
    row.focus()
    const e = await fire(row, 'keydown', { key: 'Tab' })
    assert.equal(label(document.activeElement), label(trigger))
    assert.equal(e.defaultPrevented, false, 'focus moves on from the trigger')
    await settle()
    assert.ok(!byAttr('role', 'menu'), 'the menu closed')
  } finally { m.unmount() }
})

test('DropdownMenu: Shift+Tab from the focused panel itself closes the menu too', T, async () => {
  const { m, trigger } = await mountFormMenu()
  try {
    const panel = byAttr('role', 'menu')
    panel.focus()
    await fire(panel, 'keydown', { key: 'Tab', shiftKey: true })
    assert.equal(label(document.activeElement), label(trigger))
    await settle()
    assert.ok(!byAttr('role', 'menu'), 'the menu closed')
  } finally { m.unmount() }
})

test('DropdownMenu: Tab / Shift+Tab from a field or plain button inside the panel keeps the menu open', T, async () => {
  const { m } = await mountFormMenu()
  try {
    for (const [t, shiftKey] of [['field', false], ['field', true], ['plain', false]]) {
      const el = byAttr('data-t', t)
      el.focus()
      const e = await fire(el, 'keydown', { key: 'Tab', shiftKey })
      await settle()
      assert.equal(e.defaultPrevented, false)
      assert.ok(byAttr('role', 'menu'), `the menu stays open after Tab from ${t}${shiftKey ? ' (Shift)' : ''}`)
      assert.equal(label(document.activeElement), label(el), 'native Tab moves focus, not the menu')
    }
  } finally { m.unmount() }
})
