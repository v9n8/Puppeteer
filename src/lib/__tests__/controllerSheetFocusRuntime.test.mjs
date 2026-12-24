// Runtime tests for the phone controller's bottom sheets (ThemeSheet, PushSheet)
// as dialogs: the real SFCs are compiled by Vite and mounted, behind a parent
// `v-if` as in controller/App.vue, by Vue's custom renderer on the in-memory
// element tree of ./codexContextRuntime/. The tree has no focus model, so a local
// wrapper of its node ops adds one, like a browser's (as in
// dialogFocusRuntime.test.mjs): focus() works on a connected, enabled element;
// removing an element that holds focus drops it to <body>.
//
// Run: node --test src/lib/__tests__/controllerSheetFocusRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, body, dispatch, findAll, nodeOps, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, markRaw, ref } = await import('vue')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')

const T = { timeout: 120_000 }

// ── Focus model ─────────────────────────────────────────────────────────────
function isConnected(node) {
  for (let n = node; n; n = n.parentNode) if (n === body) return true
  return false
}
function addFocus(el) {
  // Keep Vue from wrapping the element in a reactive proxy (`ref(el)`), so
  // `panel.value.contains(x)` compares elements, not a proxy.
  markRaw(el)
  Object.defineProperty(el, 'isConnected', { get: () => isConnected(el), configurable: true })
  el.focus = (options) => {
    // Kept so a test can check the call (the sheet's focus-in must not scroll the page).
    el.lastFocusOptions = options
    if (isConnected(el) && !el.disabled) document.activeElement = el
  }
  el.matches = (selector) => {
    if (selector === ':disabled') return el.disabled
    throw new Error(`matches: selector not modelled: ${selector}`)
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

const fakePush = () => ({
  state: { busy: false, vapidKey: null, error: null, test: null, events: null },
  ui: () => 'off',
  enable() {}, disable() {}, sendTest() {},
})

let vite, i18n
const SHEETS = [
  { name: 'ThemeSheet', file: 'src/controller/components/ThemeSheet.vue', titleKey: 'controller.theme.title', props: () => ({}) },
  { name: 'PushSheet', file: 'src/controller/components/PushSheet.vue', titleKey: 'controller.push.title', props: () => ({ push: fakePush() }) },
]
before(async () => {
  vite = await startVite()
  for (const s of SHEETS) s.component = (await vite.load(s.file)).default
  ;({ i18n } = await vite.load('src/i18n/controller.ts'))
  // The fake document has no selector engine: answer lib/dialogFocus's aria-modal lookup.
  document.querySelector = (selector) =>
    selector === '[aria-modal="true"]' ? findAll(body, (n) => n.attrs?.['aria-modal'] === 'true')[0] ?? null : null
}, T)
after(async () => { await vite?.close() })

/** The sheet behind a `v-if` like App.vue: the opener sets the flag, the sheet's `close` clears it. */
async function mountSheet(sheet) {
  const open = ref(false)
  const hasOpener = ref(true)
  const errors = []
  const root = focusNodeOps.createElement('div')
  body.append(root)
  document.activeElement = body
  const app = createApp(defineComponent({
    setup: () => () => [
      hasOpener.value ? h('button', { 'data-t': 'opener', onClick: () => { open.value = true } }, 'Open') : null,
      h('button', { 'data-t': 'other' }, 'Other'),
      open.value ? h(sheet.component, { ...sheet.props(), onClose: () => { open.value = false } }) : null,
    ],
  }))
  app.config.errorHandler = (err) => { errors.push(err) }
  app.config.warnHandler = () => {}
  app.use(i18n)
  app.mount(root)
  await settle()
  return {
    open, hasOpener, errors,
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
const closeButton = () => findAll(body, (n) => n.tagName === 'BUTTON' && textOf(n) === 'Close')[0] ?? null
const backdrop = () => findAll(body, (n) => n.attrs?.['aria-hidden'] === 'true' && !!n.handlers?.click)[0] ?? null

/** Focus the opener and activate it, as a keyboard or screen-reader user does. */
async function openFromOpener() {
  const opener = byAttr('data-t', 'opener')
  opener.focus()
  dispatch(opener, 'click')
  await settle()
  return opener
}

for (const sheet of SHEETS) {
  test(`${sheet.name}: the panel is a named modal dialog and takes focus on open`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      await openFromOpener()
      const panel = byAttr('role', 'dialog')
      assert.ok(panel, 'a role="dialog" panel is rendered')
      assert.equal(panel.attrs['aria-modal'], 'true')
      const title = i18n.global.t(sheet.titleKey)
      assert.notEqual(title, sheet.titleKey, 'the title key resolves')
      assert.equal(panel.attrs['aria-label'], title)
      assert.equal(String(panel.attrs.tabindex), '-1')
      assert.equal(label(document.activeElement), label(panel), 'focus moved into the sheet')
      assert.deepEqual(panel.lastFocusOptions, { preventScroll: true }, 'the focus-in does not scroll')
      assert.ok(backdrop(), 'the backdrop tap target is hidden from the accessibility tree')
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })

  test(`${sheet.name}: Close returns focus to the opener`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      const opener = await openFromOpener()
      const close = closeButton()
      close.focus()
      dispatch(close, 'click')
      await settle()
      assert.ok(!byAttr('role', 'dialog'), 'the sheet is gone')
      assert.equal(label(document.activeElement), label(opener))
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })

  test(`${sheet.name}: a backdrop tap returns focus to the opener`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      const opener = await openFromOpener()
      const tap = backdrop()
      assert.ok(tap, 'the backdrop tap target is found')
      dispatch(tap, 'click')
      await settle()
      assert.ok(!byAttr('role', 'dialog'), 'the sheet is gone')
      assert.equal(label(document.activeElement), label(opener))
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })

  test(`${sheet.name}: opened with no focused opener (a touch tap), closing focuses nothing`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      m.open.value = true
      await settle()
      assert.equal(label(document.activeElement), label(byAttr('role', 'dialog')))
      m.open.value = false
      await settle()
      assert.equal(label(document.activeElement), 'body')
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })

  test(`${sheet.name}: an opener that is gone or disabled at close is not focused`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      await openFromOpener()
      m.hasOpener.value = false
      await settle()
      m.open.value = false
      await settle()
      assert.equal(label(document.activeElement), 'body', 'removed opener')

      m.hasOpener.value = true
      await settle()
      const opener = await openFromOpener()
      opener.attrs.disabled = ''
      m.open.value = false
      await settle()
      assert.equal(label(document.activeElement), 'body', 'disabled opener')
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })

  test(`${sheet.name}: focus an action moved outside the sheet stays there`, T, async () => {
    const m = await mountSheet(sheet)
    try {
      await openFromOpener()
      const other = byAttr('data-t', 'other')
      other.focus()
      m.open.value = false
      await settle()
      assert.equal(label(document.activeElement), label(other))
      assert.deepEqual(m.errors, [])
    } finally {
      m.unmount()
    }
  })
}
