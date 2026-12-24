// Runtime tests for focus in the real ui/Modal and ui/DropdownMenu (with
// lib/dialogFocus and lib/dialogTrap behind them): focus return on close, focus
// moving into a dialog on open, Tab and Shift+Tab kept inside it, and the
// dialog's name. Mounted on the focus-aware element tree of
// ./dialogFocusRuntime/harness.mjs (shared with overlayFocusRuntime.test.mjs).
//
// Run: node --test src/lib/__tests__/dialogFocusRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import {
  T, body, byAttr, defineComponent, findAll, fire, h, label, mount, nextTick, ref, settle, startRuntime, stopRuntime, textOf, watch,
} from './dialogFocusRuntime/harness.mjs'

let Modal, DropdownMenu, DropdownItem, modalStack
before(async () => {
  ({ Modal, DropdownMenu, DropdownItem, modalStack } = await startRuntime({
    Modal: 'src/components/ui/Modal.vue',
    DropdownMenu: 'src/components/ui/DropdownMenu.vue',
    DropdownItem: 'src/components/ui/DropdownItem.vue',
  }))
}, T)
after(stopRuntime)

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

// ── Focus into the dialog, Tab kept inside ──────────────────────────────────
// A button outside (the opener), then a dialog with `props` and `content` as its body,
// opened from that button.
async function openDialog(props, content) {
  const open = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'opener' }, 'Open'),
    h(Modal, { open: open.value, ...props }, { default: content }),
  ])
  byAttr('data-t', 'opener').focus()
  open.value = true
  await settle()
  return { m, open, panel: byAttr('role', 'dialog') }
}
const tab = (shiftKey = false) => fire(document.activeElement, 'keydown', { key: 'Tab', shiftKey })
const closeButtonOf = (panel) => findAll(panel, (n) => n.tagName === 'BUTTON')[0]

test('Modal: opening moves focus onto the panel, which stays out of the Tab order', T, async () => {
  const { m, panel } = await openDialog({ title: 'Dialog' }, () => h('button', { 'data-t': 'inner' }, 'Inner'))
  try {
    assert.ok(panel, 'the dialog is open')
    assert.equal(label(document.activeElement), label(panel))
    assert.equal(panel.attrs.tabindex, '-1')
  } finally { m.unmount() }
})

test('Modal: a field the dialog focuses itself after nextTick keeps the focus', T, async () => {
  // The shape of PromptModal: its own open watcher focuses the field after the render.
  const Prompt = defineComponent({
    props: { open: Boolean },
    setup(props) {
      const field = ref(null)
      watch(() => props.open, async (open) => {
        if (!open) return
        await nextTick()
        field.value?.focus()
      })
      return () => h(Modal, { open: props.open, title: 'Rename' }, { default: () => h('input', { ref: field, 'data-t': 'field' }) })
    },
  })
  const open = ref(false)
  const m = await mount(() => [h('button', { 'data-t': 'opener' }, 'Open'), h(Prompt, { open: open.value })])
  try {
    byAttr('data-t', 'opener').focus()
    open.value = true
    await settle()
    assert.equal(label(document.activeElement), 'INPUT[field]')
  } finally { m.unmount() }
})

// Controls a browser leaves out of the Tab order sit between the ones it keeps.
const mixedControls = () => [
  h('button', { 'data-t': 'b1' }, 'One'),
  h('button', { 'data-t': 'off', disabled: true }, 'Off'),
  h('button', { 'data-t': 'unshown', style: { display: 'none' } }, 'Unshown'),
  h('input', { type: 'hidden', 'data-t': 'hiddenInput' }),
  h('div', { inert: '' }, [h('button', { 'data-t': 'inertButton' }, 'Inert')]),
  h('div', { tabindex: '-1', 'data-t': 'static' }, 'Static'),
  h('button', { 'data-t': 'b2' }, 'Two'),
  h('div', { tabindex: '0', 'data-t': 'region' }, 'Notes'),
]

test('Modal: Tab and Shift+Tab cycle through the controls in the Tab order only, wrapping round', T, async () => {
  const { m, panel } = await openDialog({ title: 'Dialog' }, mixedControls)
  try {
    const x = label(closeButtonOf(panel))
    const seen = []
    for (let i = 0; i < 5; i++) {
      const e = await tab()
      assert.equal(e.defaultPrevented, true, `Tab ${i + 1} is taken`)
      seen.push(label(document.activeElement))
    }
    assert.deepEqual(seen, [x, 'BUTTON[b1]', 'BUTTON[b2]', 'DIV[region]', x])
    await tab(true)
    assert.equal(label(document.activeElement), 'DIV[region]', 'Shift+Tab from the first wraps to the last')
    await tab(true)
    assert.equal(label(document.activeElement), 'BUTTON[b2]')
    byAttr('data-t', 'static').focus()
    await tab()
    assert.equal(label(document.activeElement), x, 'from a non-tabbable element inside: the first control')
  } finally { m.unmount() }
})

test('Modal: Tab with focus lost to <body> (a WebKit click) enters the dialog', T, async () => {
  const { m, panel } = await openDialog({ title: 'Dialog' }, mixedControls)
  try {
    document.activeElement = body
    await tab()
    assert.equal(label(document.activeElement), label(closeButtonOf(panel)))
    document.activeElement = body
    await tab(true)
    assert.equal(label(document.activeElement), 'DIV[region]')
  } finally { m.unmount() }
})

test('Modal: a dialog without any control keeps Tab on its panel', T, async () => {
  const { m, panel } = await openDialog({ closable: false }, () => h('p', null, 'Just text'))
  try {
    document.activeElement = body
    const e = await tab()
    assert.equal(label(document.activeElement), label(panel))
    assert.equal(e.defaultPrevented, true)
  } finally { m.unmount() }
})

test('Modal: a Tab a field inside already took (an indent) is left to it', T, async () => {
  const takeTab = (e) => { if (e.key === 'Tab') e.preventDefault() }
  const { m } = await openDialog({ title: 'Dialog' }, () => [
    h('input', { 'data-t': 'indent', onKeydown: takeTab }),
    h('button', { 'data-t': 'after' }, 'After'),
  ])
  try {
    byAttr('data-t', 'indent').focus()
    await tab()
    assert.equal(label(document.activeElement), 'INPUT[indent]')
  } finally { m.unmount() }
})

test('Modal: with a dialog over another only the top one takes Tab; once it closes the one below does', T, async () => {
  const aOpen = ref(false)
  const bOpen = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'opener' }, 'Open'),
    h(Modal, { open: aOpen.value, title: 'Editor' }, {
      default: () => [h('button', { 'data-t': 'a1' }, 'A1'), h('button', { 'data-t': 'a2' }, 'A2')],
    }),
    h(Modal, { open: bOpen.value, title: 'Discard?' }, { default: () => h('button', { 'data-t': 'b1' }, 'B1') }),
  ])
  try {
    byAttr('data-t', 'opener').focus()
    aOpen.value = true
    await settle()
    byAttr('data-t', 'a1').focus()
    bOpen.value = true
    await settle()
    const top = findAll(body, (n) => n.attrs?.role === 'dialog')[1]
    assert.ok(top, 'both dialogs are open')
    document.activeElement = body
    const e = await tab()
    assert.equal(e.defaultPrevented, true)
    assert.ok(top.contains(document.activeElement), `Tab stays in the top dialog, got ${label(document.activeElement)}`)
    await tab()
    assert.equal(label(document.activeElement), 'BUTTON[b1]')
    bOpen.value = false
    await settle()
    assert.equal(label(document.activeElement), 'BUTTON[a1]', 'focus is back where it was in the dialog below')
    await tab()
    assert.equal(label(document.activeElement), 'BUTTON[a2]')
  } finally { m.unmount() }
})

test('Modal: Tab from a menu row inside the dialog closes the menu and moves on from its trigger', T, async () => {
  const { m } = await openDialog({ title: 'Dialog' }, () => [
    h(DropdownMenu, null, {
      trigger: () => h('button', { 'data-t': 'trigger' }, 'More'),
      default: () => h(DropdownItem, null, () => 'Row'),
    }),
    h('button', { 'data-t': 'after' }, 'After'),
  ])
  try {
    const trigger = byAttr('data-t', 'trigger')
    trigger.focus()
    await fire(trigger, 'click')
    await settle()
    const row = byAttr('role', 'menuitem')
    assert.ok(row, 'the menu is open')
    row.focus()
    const e = await tab()
    assert.equal(label(document.activeElement), 'BUTTON[after]')
    assert.equal(e.defaultPrevented, true)
    await settle()
    assert.ok(!byAttr('role', 'menu'), 'the menu closed')
  } finally { m.unmount() }
})

test('Modal: Tab from a field in a menu panel (outside the dialog panel) is left to the menu', T, async () => {
  const { m } = await openDialog({ title: 'Dialog' }, () => [
    h(DropdownMenu, null, {
      trigger: () => h('button', { 'data-t': 'trigger' }, 'More'),
      default: () => h('div', { onClick: (e) => e.stopPropagation() }, [h('input', { type: 'text', 'data-t': 'field' })]),
    }),
  ])
  try {
    const trigger = byAttr('data-t', 'trigger')
    trigger.focus()
    await fire(trigger, 'click')
    await settle()
    const field = byAttr('data-t', 'field')
    field.focus()
    const e = await tab()
    await settle()
    assert.equal(e.defaultPrevented, false)
    assert.equal(label(document.activeElement), 'INPUT[field]')
    assert.ok(byAttr('role', 'menu'), 'the menu stays open')
  } finally { m.unmount() }
})

test('Modal: focus moved onto the panel on open still goes back to the opener on close', T, async () => {
  const { m, open, panel } = await openDialog({ title: 'Dialog' }, () => h('p', null, 'Text'))
  try {
    assert.equal(label(document.activeElement), label(panel))
    open.value = false
    await settle()
    assert.equal(label(document.activeElement), 'BUTTON[opener]')
  } finally { m.unmount() }
})

test('Modal: a #header slot names the dialog without the close button; a title names it by its heading', T, async () => {
  const m = await mount(() => [
    h(Modal, { open: true }, {
      header: () => [h('span', { 'data-t': 'icon' }), h('h3', null, 'Switch to Codex')],
      default: () => h('p', null, 'Body'),
    }),
    h(Modal, { open: true, title: 'Plain' }, { default: () => h('p', null, 'Body') }),
  ])
  try {
    const [slotted, titled] = findAll(body, (n) => n.attrs?.role === 'dialog')
    const nameOf = (panel) => {
      const id = panel.attrs['aria-labelledby']
      assert.ok(id, `${label(panel)} has aria-labelledby`)
      const el = findAll(body, (n) => n.attrs?.id === id)[0]
      assert.ok(el, 'the labelling element exists')
      return el
    }
    const slotName = nameOf(slotted)
    assert.equal(textOf(slotName), 'Switch to Codex')
    assert.ok(!slotName.contains(closeButtonOf(slotted)), 'the X is not part of the name')
    const titleName = nameOf(titled)
    assert.equal(titleName.tagName, 'H3')
    assert.equal(textOf(titleName), 'Plain')
  } finally { m.unmount() }
})

test('Modal: Tab skips invisible row buttons (the command palette shape) and never stalls', T, async () => {
  // The palette shows a row's pin / hide buttons on the active row; the other rows keep
  // theirs laid out but `invisible` until hovered.
  const row = (i, active) => h('div', { role: 'option' }, [
    h('span', null, `Row ${i}`),
    h('button', { 'data-t': `pin${i}`, class: active ? '' : 'invisible group-hover:visible' }, 'Pin'),
    h('button', { 'data-t': `hide${i}`, class: active ? '' : 'invisible group-hover:visible' }, 'Hide'),
  ])
  const { m } = await openDialog({ hideHeader: true, ariaLabel: 'Palette' }, () => [
    h('input', { type: 'text', 'data-t': 'field' }),
    row(0, true), row(1, false), row(2, false),
  ])
  try {
    byAttr('data-t', 'field').focus()
    const forward = []
    for (let i = 0; i < 4; i++) {
      await tab()
      forward.push(label(document.activeElement))
    }
    assert.deepEqual(forward, ['BUTTON[pin0]', 'BUTTON[hide0]', 'INPUT[field]', 'BUTTON[pin0]'])
    byAttr('data-t', 'field').focus()
    const backward = []
    for (let i = 0; i < 4; i++) {
      await tab(true)
      backward.push(label(document.activeElement))
    }
    assert.deepEqual(backward, ['BUTTON[hide0]', 'BUTTON[pin0]', 'INPUT[field]', 'BUTTON[hide0]'])
  } finally { m.unmount() }
})

test('Modal: a details summary, a frame and media controls are in the Tab cycle', T, async () => {
  // A frame stands for the inline HTML preview of the full-screen message view.
  const { m, panel } = await openDialog({ title: 'Dialog' }, () => [
    h('details', null, [
      h('summary', { 'data-t': 'summary' }, 'Details'),
      h('summary', { 'data-t': 'secondSummary' }, 'Not a toggle'),
      h('p', null, 'Body'),
    ]),
    h('iframe', { 'data-t': 'frame' }),
    h('video', { controls: '', 'data-t': 'video' }),
    h('video', { 'data-t': 'bareVideo' }),
  ])
  try {
    const x = label(closeButtonOf(panel))
    const seen = []
    for (let i = 0; i < 5; i++) {
      await tab()
      seen.push(label(document.activeElement))
    }
    assert.deepEqual(seen, [x, 'SUMMARY[summary]', 'IFRAME[frame]', 'VIDEO[video]', x])
  } finally { m.unmount() }
})

test('Modal: a control that refuses focus is skipped in both directions; with none left the panel keeps it', T, async () => {
  const { m } = await openDialog({ title: 'Dialog' }, () => [
    h('button', { 'data-t': 'b1' }, 'One'),
    h('button', { 'data-t': 'stuck', 'data-no-focus': '' }, 'Stuck'),
    h('button', { 'data-t': 'b2' }, 'Two'),
  ])
  try {
    byAttr('data-t', 'b1').focus()
    const e = await tab()
    assert.equal(label(document.activeElement), 'BUTTON[b2]')
    assert.equal(e.defaultPrevented, true)
    await tab(true)
    assert.equal(label(document.activeElement), 'BUTTON[b1]')
  } finally { m.unmount() }
  const only = await openDialog({ closable: false }, () => h('button', { 'data-t': 'stuck', 'data-no-focus': '' }, 'Stuck'))
  try {
    document.activeElement = body
    const e = await tab()
    assert.equal(label(document.activeElement), label(only.panel))
    assert.equal(e.defaultPrevented, true)
  } finally { only.m.unmount() }
})

test('Modal: a layer pushed on the dialog stack while the dialog opens keeps focus and Tab', T, async () => {
  // Stands for WindowsOverlay or the mermaid view opening in the same tick: it is on
  // lib/modalStack above the dialog by the time the dialog's focus-in runs.
  const layer = Symbol('layer')
  const open = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'opener' }, 'Open'),
    h(Modal, { open: open.value, title: 'Dialog' }, { default: () => h('button', { 'data-t': 'inner' }, 'Inner') }),
  ])
  try {
    byAttr('data-t', 'opener').focus()
    open.value = true
    await nextTick()
    modalStack.pushModal(layer)
    await settle()
    const panel = byAttr('role', 'dialog')
    assert.ok(panel, 'the dialog is open')
    assert.equal(label(document.activeElement), 'BUTTON[opener]', 'no focus-in under the layer')
    document.activeElement = body
    const e = await tab()
    assert.equal(e.defaultPrevented, false, 'the layer on top owns Tab')
    assert.equal(label(document.activeElement), 'body')
    modalStack.removeModal(layer)
    await tab()
    assert.equal(label(document.activeElement), label(closeButtonOf(panel)), 'on top again, the dialog takes Tab')
  } finally {
    modalStack.removeModal(layer)
    m.unmount()
  }
})
