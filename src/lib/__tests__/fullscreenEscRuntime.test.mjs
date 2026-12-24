// Runtime tests for Esc and focus in the fullscreen view (components/sessions/
// MessageFullscreen.vue) while its ⌘F bar is open: wherever focus is in the
// dialog — the panel itself, a header button, the body, the bar's input — Esc
// closes the bar first and the next Esc the dialog; an overlay above the dialog
// keeps its own Esc; and focus stays in the dialog however the bar closes. The
// real SFC (with ui/Modal and FindBar) is mounted on the focus-aware element tree
// of ./dialogFocusRuntime/harness.mjs, with real Pinia stores.
//
// Run: node --test src/lib/__tests__/fullscreenEscRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, findAll, fire, h, label, mount, settle, startRuntime, stopRuntime } from './dialogFocusRuntime/harness.mjs'

const FIND_ON = [{ module: 'text_tools', enabled: true, props: [{ id: 'text_tools.find_in_page', effective: true }] }]

let MessageFullscreen, pinia
before(async () => {
  ({ MessageFullscreen } = await startRuntime({ MessageFullscreen: 'src/components/sessions/MessageFullscreen.vue' }))
  const { createPinia, setActivePinia } = await import('pinia')
  pinia = createPinia()
  setActivePinia(pinia)
}, T)
after(stopRuntime)

const first = (pred) => findAll(body, pred)[0] ?? null
const panel = () => first((n) => n.attrs?.role === 'dialog')
const bodyEl = () => first((n) => n.attrs?.tabindex === '-1' && /(^| )px-5( |$)/.test(n.attrs.class ?? ''))
const findButton = () => first((n) => n.tagName === 'BUTTON' && /^Find \(/.test(n.attrs['aria-label'] ?? ''))
const stepsButton = () => first((n) => n.tagName === 'BUTTON' && /steps/i.test(n.attrs['aria-label'] ?? ''))
const barInput = () => first((n) => n.tagName === 'INPUT')
const barClose = () => first((n) => n.tagName === 'BUTTON' && n.attrs['aria-label'] === 'Close search')
const focused = () => label(document.activeElement)
const esc = (target, init = {}) => fire(target, 'keydown', { key: 'Escape', keyCode: 27, ...init })

async function openView() {
  // Mutated, never replaced: once the store exists, its refs live in this object.
  pinia.state.value.features ??= {}
  Object.assign(pinia.state.value.features, { tree: FIND_ON, loaded: true, error: null })
  let closes = 0
  const m = await mount(() => [
    h(MessageFullscreen, { open: true, title: 'Turn', sources: [], owner: null, turn: true, onClose: () => { closes++ } }, {
      default: () => h('p', 'Some text'),
    }),
  ])
  assert.ok(panel() && bodyEl(), 'the dialog is open')
  return { m, closes: () => closes }
}

async function openFind() {
  await fire(findButton(), 'click')
  await settle()
  assert.ok(barInput(), 'the bar is open')
  assert.ok(document.activeElement === barInput(), 'the bar\'s input has focus')
}

test('with the bar open, Esc on the panel, a header button or the body closes the bar, not the dialog', T, async () => {
  const v = await openView()
  try {
    for (const [name, target] of [['panel', panel], ['find button', findButton], ['steps button', stepsButton], ['body', bodyEl]]) {
      await openFind()
      const el = target()
      assert.ok(el, name)
      el.focus()
      const e = await esc(el)
      await settle()
      assert.ok(!barInput(), `${name}: the bar closed`)
      assert.equal(v.closes(), 0, `${name}: the dialog stays open`)
      assert.ok(e.stopped, `${name}: the dialog never sees that Esc`)
    }
    panel().focus()
    await esc(panel())
    assert.equal(v.closes(), 1, 'bar closed: the next Esc closes the dialog')
  } finally { v.m.unmount() }
})

test('Esc in the bar\'s input closes the bar and focus goes to the body, still in the dialog', T, async () => {
  const v = await openView()
  try {
    await openFind()
    await esc(barInput())
    await settle()
    assert.ok(!barInput())
    assert.equal(v.closes(), 0)
    assert.ok(document.activeElement === bodyEl(), `focus on ${focused()}`)
  } finally { v.m.unmount() }
})

test('the bar\'s X and the feature turned off both leave focus in the dialog', T, async () => {
  const v = await openView()
  try {
    await openFind()
    barClose().focus()
    await fire(barClose(), 'click')
    await settle()
    assert.ok(!barInput(), 'X closed the bar')
    assert.ok(document.activeElement === bodyEl(), `focus on ${focused()}`)

    await openFind()
    pinia.state.value.features.tree = []
    await settle()
    assert.ok(!barInput(), 'feature off closed the bar')
    assert.ok(document.activeElement === bodyEl(), `focus on ${focused()}`)
  } finally { v.m.unmount() }
})

test('closing the bar from the header find button leaves focus on that button', T, async () => {
  const v = await openView()
  try {
    await openFind()
    findButton().focus()
    await fire(findButton(), 'click')
    await settle()
    assert.ok(!barInput(), 'the button closed the bar')
    assert.ok(document.activeElement === findButton(), `focus on ${focused()}`)
  } finally { v.m.unmount() }
})

test('an IME Esc on the panel leaves the bar and the dialog open', T, async () => {
  const v = await openView()
  try {
    await openFind()
    panel().focus()
    for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
      await esc(panel(), init)
      await settle()
      assert.ok(barInput(), 'the bar stays open')
    }
    assert.equal(v.closes(), 0)
  } finally { v.m.unmount() }
})

test('an overlay above the dialog that takes Esc on window capture keeps the bar open', T, async () => {
  const v = await openView()
  // QuoteNotePopover's way: a window capture listener that stops the Esc.
  let overlayEsc = 0
  const overlay = (e) => { if (e.key === 'Escape') { overlayEsc++; e.stopPropagation() } }
  try {
    await openFind()
    panel().focus()
    window.addEventListener('keydown', overlay, true)
    await esc(panel())
    await settle()
    assert.equal(overlayEsc, 1, 'the overlay took it')
    assert.ok(barInput(), 'the bar stays open')
    assert.equal(v.closes(), 0)
  } finally {
    window.removeEventListener('keydown', overlay, true)
    v.m.unmount()
  }
})
