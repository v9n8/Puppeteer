// Runtime tests for composables/useEscapeClose: one Esc closes only the newest open
// popover or list (a list inside a popover goes first), then the next one, and only
// then reaches the ui/Modal behind them; a dialog opened over an open popover takes
// the Esc first; a layer unmounted while open leaves nothing behind; an IME Esc closes
// nothing. The real composable and ui/Modal are mounted on the element tree of
// ./dialogFocusRuntime/harness.mjs, with a key dispatched like a browser's (window
// capture listeners, the elements, window bubble listeners).
//
// Run: node --test src/lib/__tests__/escapeCloseRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, defineComponent, fire, h, load, mount, ref, settle, startRuntime, stopRuntime } from './dialogFocusRuntime/harness.mjs'

let Modal, useEscapeClose, hasEscapeLayer
before(async () => {
  ;({ Modal } = await startRuntime({ Modal: 'src/components/ui/Modal.vue' }))
  ;({ useEscapeClose } = await load('src/composables/useEscapeClose.ts'))
  ;({ hasEscapeLayer } = await load('src/lib/escapeLayers.ts'))
}, T)
after(stopRuntime)

// A popover or list: closes on Esc through the composable, renders `child` while open.
function layer(open, child) {
  return defineComponent({
    setup() {
      useEscapeClose(open)
      return () => (open.value ? h('div', child ? [h(child)] : []) : null)
    },
  })
}

const esc = (init = {}) => fire(body, 'keydown', { key: 'Escape', keyCode: 27, ...init }, { checkpoint: true })
// A Modal (closed until `modalOpen` turns true) around `content`; counts its closes.
function inModal(modalOpen, content) {
  let closes = 0
  const render = () => [h(Modal, { open: modalOpen.value, title: 'Host', onClose: () => { closes++; modalOpen.value = false } }, {
    default: () => (content ? [h(content)] : []),
  })]
  return { render, closes: () => closes }
}

test('a list inside a popover inside a Modal: Esc closes the list, then the popover, then the Modal', T, async () => {
  const popover = ref(false)
  const list = ref(false)
  const host = inModal(ref(true), layer(popover, layer(list)))
  const m = await mount(host.render)
  try {
    popover.value = true
    await settle()
    list.value = true
    await settle()
    const e1 = await esc()
    await settle()
    assert.deepEqual([popover.value, list.value, host.closes()], [true, false, 0], 'Esc 1 closes only the list')
    assert.equal(e1.stopped, true, 'the Modal never sees Esc 1')
    const e2 = await esc()
    await settle()
    assert.deepEqual([popover.value, host.closes()], [false, 0], 'Esc 2 closes the popover')
    assert.equal(e2.stopped, true)
    assert.equal(hasEscapeLayer(), false)
    const e3 = await esc()
    assert.equal(e3.stopped, false)
    assert.equal(host.closes(), 1, 'Esc 3 closes the Modal')
  } finally { m.unmount() }
})

test('two separate layers close newest first, whatever the DOM order', T, async () => {
  const a = ref(false)
  const b = ref(false)
  const [A, B] = [layer(a), layer(b)]
  const m = await mount(() => [h(B), h(A)])
  try {
    a.value = true
    await settle()
    b.value = true
    await settle()
    await esc()
    await settle()
    assert.deepEqual([a.value, b.value], [true, false])
    await esc()
    await settle()
    assert.deepEqual([a.value, b.value], [false, false])
  } finally { m.unmount() }
})

test('a Modal opened over an open popover takes the Esc first; the popover gets the next one', T, async () => {
  const popover = ref(false)
  const modalOpen = ref(false)
  const palette = inModal(modalOpen)
  // Defined once: a new definition on each render would remount the popover.
  const Popover = layer(popover)
  const m = await mount(() => [h(Popover), ...palette.render()])
  try {
    popover.value = true
    await settle()
    modalOpen.value = true
    await settle()
    const e1 = await esc()
    await settle()
    assert.equal(palette.closes(), 1, 'the Modal on top closes')
    assert.equal(popover.value, true, 'the popover under it stays')
    assert.equal(e1.stopped, false)
    const e2 = await esc()
    await settle()
    assert.equal(popover.value, false)
    assert.equal(e2.stopped, true)
  } finally { m.unmount() }
})

test('a list unmounted while open leaves no layer: the next Esc closes the popover, the one after reaches the Modal', T, async () => {
  const popover = ref(false)
  const list = ref(false)
  const showList = ref(true)
  const List = layer(list)
  const Popover = defineComponent({
    setup() {
      useEscapeClose(popover)
      return () => h('div', [showList.value ? h(List) : null])
    },
  })
  const host = inModal(ref(true), Popover)
  const m = await mount(host.render)
  try {
    popover.value = true
    await settle()
    list.value = true
    await settle()
    showList.value = false
    await settle()
    await esc()
    await settle()
    assert.deepEqual([popover.value, host.closes()], [false, 0], 'one Esc closes the popover')
    assert.equal(hasEscapeLayer(), false)
    const e = await esc()
    assert.equal(e.stopped, false)
    assert.equal(host.closes(), 1)
  } finally { m.unmount() }
})

test('the Esc that cancels IME text closes nothing', T, async () => {
  const open = ref(false)
  const Popover = layer(open)
  const m = await mount(() => [h(Popover)])
  try {
    open.value = true
    await settle()
    for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
      const e = await esc(init)
      await settle()
      assert.equal(open.value, true, JSON.stringify(init))
      assert.equal(e.stopped, false)
    }
    await esc()
    await settle()
    assert.equal(open.value, false)
  } finally { m.unmount() }
})

test('a layer closed and opened again still closes on Esc', T, async () => {
  const open = ref(false)
  const Popover = layer(open)
  const m = await mount(() => [h(Popover)])
  try {
    for (let i = 0; i < 2; i++) {
      open.value = true
      await settle()
      await esc()
      await settle()
      assert.equal(open.value, false, `round ${i + 1}`)
    }
  } finally { m.unmount() }
  assert.equal(hasEscapeLayer(), false)
})
