// Runtime tests for focus return from the overlays outside ui/Modal: the real
// ui/Drawer (also while its panel slides out), ui/ContextMenu (Esc, Tab, an item
// that opens a dialog, inside a Modal) and the PromptImages viewer (also over a
// Modal), with lib/dialogFocus behind them. Mounted on the focus-aware element tree
// of ./dialogFocusRuntime/harness.mjs; source checks live in overlayFocus.test.mjs.
//
// Run: node --test src/lib/__tests__/overlayFocusRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, byAttr, findAll, fire, flushFrames, h, label, mount, ref, settle, startRuntime, stopRuntime } from './dialogFocusRuntime/harness.mjs'

let Modal, Drawer, ContextMenu, DropdownItem, PromptImages
before(async () => {
  ({ Modal, Drawer, ContextMenu, DropdownItem, PromptImages } = await startRuntime({
    Modal: 'src/components/ui/Modal.vue',
    Drawer: 'src/components/ui/Drawer.vue',
    ContextMenu: 'src/components/ui/ContextMenu.vue',
    DropdownItem: 'src/components/ui/DropdownItem.vue',
    PromptImages: 'src/components/sessions/PromptImages.vue',
  }))
}, T)
after(stopRuntime)

// Lets the render and the return run, but no animation frame: a leave transition is still going.
const macrotask = () => new Promise((r) => setTimeout(r, 0))
const dialogs = () => findAll(body, (n) => n.attrs?.role === 'dialog')
const buttonsOf = (el) => findAll(el, (n) => n.tagName === 'BUTTON')
const scrim = () => findAll(body, (n) => n.attrs?.['aria-hidden'] === 'true' && /-z-10/.test(n.attrs.class ?? ''))[0] ?? null
const focused = () => label(document.activeElement)

// ── Drawer ──────────────────────────────────────────────────────────────────
// An opener, then a drawer (`props`) holding `content`, opened from it; `extra` renders after it.
async function openDrawer({ props = {}, content = () => h('button', { 'data-t': 'inside' }, 'Inside'), extra = () => [] } = {}) {
  const open = ref(false)
  const m = await mount(() => [
    h('button', { 'data-t': 'opener' }, 'Open'),
    h(Drawer, { open: open.value, title: 'Filters', ...props, onClose: () => { open.value = false } }, { default: content }),
    ...extra(),
  ])
  byAttr('data-t', 'opener').focus()
  open.value = true
  await settle()
  return { m, open, panel: () => dialogs()[0] ?? null }
}

test('Drawer: Esc returns focus to the opener while the panel is still sliding out', T, async () => {
  const { m, panel } = await openDrawer()
  try {
    const dlg = panel()
    assert.ok(dlg, 'the drawer panel is a dialog')
    assert.equal(dlg.attrs['aria-modal'], 'true')
    buttonsOf(dlg)[0].focus()
    await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await macrotask()
    assert.ok(panel(), 'the panel is still leaving')
    assert.equal(focused(), 'BUTTON[opener]')
    flushFrames()
    await settle()
    assert.ok(!panel(), 'the panel is gone')
    assert.equal(focused(), 'BUTTON[opener]')
  } finally { m.unmount() }
})

test('Drawer: a click on the dimmed area closes it, a click in the panel does not', T, async () => {
  const { m, panel } = await openDrawer()
  try {
    assert.ok(scrim(), 'the overlay click target exists')
    await fire(byAttr('data-t', 'inside'), 'click')
    await settle()
    assert.ok(panel(), 'still open after a click inside')
    await fire(scrim(), 'click')
    await settle()
    assert.ok(!panel(), 'closed by the dimmed area')
  } finally { m.unmount() }
  const kept = await openDrawer({ props: { dismissOnOverlay: false } })
  try {
    assert.ok(scrim(), 'the overlay click target exists')
    await fire(scrim(), 'click')
    await settle()
    assert.ok(kept.panel(), 'dismissOnOverlay false keeps it open')
  } finally { kept.m.unmount() }
})

test('Drawer: a confirm opened from the drawer returns to its button, the drawer stays', T, async () => {
  const confirm = ref(false)
  const { m } = await openDrawer({
    content: () => h('button', { 'data-t': 'delete', onClick: () => { confirm.value = true } }, 'Delete'),
    extra: () => [h(Modal, { open: confirm.value, title: 'Delete?' }, {
      default: () => h('button', { 'data-t': 'cancel', onClick: () => { confirm.value = false } }, 'Cancel'),
    })],
  })
  try {
    byAttr('data-t', 'delete').focus()
    await fire(byAttr('data-t', 'delete'), 'click')
    await settle()
    assert.equal(dialogs().length, 2, 'the confirm is over the drawer')
    await fire(byAttr('data-t', 'cancel'), 'click')
    await settle()
    assert.equal(dialogs().length, 1, 'the drawer stays open')
    assert.equal(focused(), 'BUTTON[delete]')
  } finally { m.unmount() }
})

test('Drawer: a button that closes the drawer and opens a dialog ends on the drawer\'s opener', T, async () => {
  // Calendar's "Edit": the drawer goes, the editor opens, in one handler.
  const editor = ref(false)
  const drawer = await openDrawer({
    content: () => h('button', { 'data-t': 'edit', onClick: () => { drawer.open.value = false; editor.value = true } }, 'Edit'),
    extra: () => [h(Modal, { open: editor.value, title: 'Edit' }, {
      default: () => h('button', { 'data-t': 'cancel', onClick: () => { editor.value = false } }, 'Cancel'),
    })],
  })
  try {
    byAttr('data-t', 'edit').focus()
    await fire(byAttr('data-t', 'edit'), 'click')
    await settle()
    assert.equal(dialogs().length, 1, 'only the editor is left')
    await fire(byAttr('data-t', 'cancel'), 'click')
    await settle()
    assert.equal(focused(), 'BUTTON[opener]')
  } finally { drawer.m.unmount() }
})

test('Drawer: mounted already open records its opener; unmounted while open still returns', T, async () => {
  const show = ref(false)
  const open = ref(true)
  const m = await mount(() => [
    h('button', { 'data-t': 'opener' }, 'Open'),
    show.value ? h(Drawer, { open: open.value, title: 'Filters', onClose: () => { open.value = false } }, {
      default: () => h('button', { 'data-t': 'inside' }, 'Inside'),
    }) : null,
  ])
  try {
    byAttr('data-t', 'opener').focus()
    show.value = true
    await settle()
    assert.ok(dialogs()[0], 'the drawer panel is a dialog')
    byAttr('data-t', 'inside').focus()
    await fire(buttonsOf(dialogs()[0])[0], 'click')
    await settle()
    assert.equal(dialogs().length, 0)
    assert.equal(focused(), 'BUTTON[opener]', 'closed with its X')

    open.value = true
    await settle()
    byAttr('data-t', 'inside').focus()
    show.value = false
    await settle()
    assert.equal(focused(), 'BUTTON[opener]', 'unmounted while open')
  } finally { m.unmount() }
})

// ── ContextMenu ─────────────────────────────────────────────────────────────
// A menu anchored to a point; `vnode(items)` renders it, `openFrom(el)` opens it with focus
// on `el` (a row's Shift+F10).
function contextMenu() {
  const at = ref(null)
  return {
    at,
    vnode: (items) => h(ContextMenu, { open: !!at.value, x: at.value?.x ?? 0, y: at.value?.y ?? 0, onClose: () => { at.value = null } }, { default: items }),
    async openFrom(el) {
      el.focus()
      at.value = { x: 10, y: 10 }
      await settle()
    },
  }
}
const twoRows = () => [h(DropdownItem, { 'data-t': 'first' }, () => 'First'), h(DropdownItem, { 'data-t': 'second' }, () => 'Second')]
const isMenuOpen = () => !!byAttr('role', 'menu')

async function mountMenu(items = twoRows) {
  const menu = contextMenu()
  const m = await mount(() => [
    h('button', { 'data-t': 'R' }, 'Row'),
    h('button', { 'data-t': 'elsewhere' }, 'Elsewhere'),
    menu.vnode(items),
  ])
  await menu.openFrom(byAttr('data-t', 'R'))
  return { m, menu }
}

test('ContextMenu: Esc returns focus to where it was opened from, also after a move; an IME Esc is not a close', T, async () => {
  const { m, menu } = await mountMenu()
  try {
    assert.equal(focused(), 'BUTTON[first]', 'the menu moved focus to its first row')
    menu.at.value = { x: 40, y: 40 } // re-placed while open
    await settle()
    const ime = await fire(document.activeElement, 'keydown', { key: 'Escape', isComposing: true })
    await settle()
    assert.ok(isMenuOpen(), 'an IME Esc leaves the menu open')
    assert.equal(ime.stopped, false)
    const e = await fire(document.activeElement, 'keydown', { key: 'Escape' })
    assert.equal(e.stopped, true, 'nothing behind the menu sees the Esc')
    assert.equal(e.defaultPrevented, true)
    assert.equal(focused(), 'BUTTON[R]')
    await settle()
    assert.ok(!isMenuOpen())
  } finally { m.unmount() }
})

test('ContextMenu: Esc inside a submenu is left to the submenu; the menu stays open', T, async () => {
  const { m } = await mountMenu(() => [
    h(DropdownItem, { 'data-t': 'first' }, () => 'First'),
    h('div', { 'data-submenu-panel': '' }, [h(DropdownItem, { 'data-t': 'subRow' }, () => 'Sub row')]),
  ])
  try {
    byAttr('data-t', 'subRow').focus()
    const e = await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(isMenuOpen(), 'the menu stays open')
    assert.equal(e.stopped, false, 'the submenu still gets the key')
    assert.equal(focused(), 'BUTTON[subRow]')
  } finally { m.unmount() }
})

test('ContextMenu: Tab / Shift+Tab from a row or the panel closes it on the row, key not prevented', T, async () => {
  const { m, menu } = await mountMenu()
  try {
    const e = await fire(document.activeElement, 'keydown', { key: 'Tab' })
    assert.equal(focused(), 'BUTTON[R]')
    assert.equal(e.defaultPrevented, false, 'focus moves on from the row')
    await settle()
    assert.ok(!isMenuOpen())

    await menu.openFrom(byAttr('data-t', 'R'))
    const panel = byAttr('role', 'menu')
    panel.focus()
    await fire(panel, 'keydown', { key: 'Tab', shiftKey: true })
    assert.equal(focused(), 'BUTTON[R]')
    await settle()
    assert.ok(!isMenuOpen())

    await menu.openFrom(byAttr('data-t', 'R'))
    await fire(document.activeElement, 'keydown', { key: 'Tab', isComposing: true })
    await settle()
    assert.ok(isMenuOpen(), 'an IME Tab leaves the menu open')
  } finally { m.unmount() }
})

test('ContextMenu: an outside press closes it without moving focus back', T, async () => {
  const { m } = await mountMenu()
  try {
    await fire(byAttr('data-t', 'elsewhere'), 'pointerdown')
    await settle()
    assert.ok(!isMenuOpen())
    assert.notEqual(focused(), 'BUTTON[R]')
  } finally { m.unmount() }
})

test('ContextMenu: an item picked with focus lost to <body> (a WebKit click) still returns focus', T, async () => {
  const { m } = await mountMenu()
  try {
    document.activeElement = body
    await fire(byAttr('data-t', 'second'), 'click', {}, { checkpoint: true })
    await settle()
    assert.ok(!isMenuOpen())
    assert.equal(focused(), 'BUTTON[R]')
  } finally { m.unmount() }
})

for (const [name, modalFirst, itemCloses] of [
  ['the item closes the menu, dialog rendered after the menu', false, true],
  ['the item closes the menu, dialog rendered before the menu', true, true],
  ['the panel closes the menu', false, false],
]) {
  test(`ContextMenu → dialog, real-click order (${name}): Cancel lands where the menu was opened from`, T, async () => {
    const menu = contextMenu()
    const confirm = ref(false)
    const modal = () => h(Modal, { open: confirm.value, title: 'Delete?' }, {
      default: () => h('button', { 'data-t': 'cancel', onClick: () => { confirm.value = false } }, 'Cancel'),
    })
    const items = () => h(DropdownItem, {
      'data-t': 'delete',
      onClick: () => {
        if (itemCloses) menu.at.value = null
        confirm.value = true
      },
    }, () => 'Delete')
    const m = await mount(() => [
      modalFirst ? modal() : null,
      h('button', { 'data-t': 'R' }, 'Row'),
      menu.vnode(items),
      modalFirst ? null : modal(),
    ])
    try {
      await menu.openFrom(byAttr('data-t', 'R'))
      await fire(byAttr('data-t', 'delete'), 'click', {}, { checkpoint: true })
      await settle()
      assert.ok(!isMenuOpen(), 'the menu closed')
      assert.equal(dialogs().length, 1, 'the confirm is open')
      assert.notEqual(focused(), 'BUTTON[R]', 'no focus behind the open dialog')
      await fire(byAttr('data-t', 'cancel'), 'click')
      await settle()
      assert.equal(focused(), 'BUTTON[R]')
    } finally { m.unmount() }
  })
}

test('ContextMenu in a Modal: Esc closes only the menu; Tab from a row moves on inside the dialog', T, async () => {
  const menu = contextMenu()
  let closes = 0
  const m = await mount(() => [
    h(Modal, { open: true, title: 'Dialog', onClose: () => { closes++ } }, {
      default: () => [h('button', { 'data-t': 'R' }, 'Row'), h('button', { 'data-t': 'after' }, 'After'), menu.vnode(twoRows)],
    }),
  ])
  try {
    await menu.openFrom(byAttr('data-t', 'R'))
    assert.equal(focused(), 'BUTTON[first]')
    await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(!isMenuOpen())
    assert.equal(closes, 0, 'the Modal did not see the Esc')
    assert.equal(focused(), 'BUTTON[R]')

    await menu.openFrom(byAttr('data-t', 'R'))
    const e = await fire(document.activeElement, 'keydown', { key: 'Tab' })
    assert.equal(focused(), 'BUTTON[after]', 'the dialog moved Tab on from the row')
    assert.equal(e.defaultPrevented, true)
    await settle()
    assert.ok(!isMenuOpen())
  } finally { m.unmount() }
})

// ── PromptImages viewer ─────────────────────────────────────────────────────
// 1×1 transparent GIF; the element tree never decodes it.
const IMAGE = { media_type: 'image/gif', data: 'R0lGODlhAQABAAAAACw=' }
const thumbs = () => findAll(body, (n) => n.attrs?.['aria-label'] === 'View the image')
const viewer = () => dialogs().find((d) => d.attrs['aria-label'] === 'Attached image') ?? null

test('PromptImages: Esc after stepping returns to the thumbnail; the dark area closes, the image does not', T, async () => {
  const m = await mount(() => [h(PromptImages, { images: [IMAGE, IMAGE] })])
  try {
    const second = thumbs()[1]
    second.focus()
    await fire(second, 'click')
    await settle()
    assert.ok(viewer(), 'the viewer is open and named')
    const next = byAttr('aria-label', 'Next image (→)')
    next.focus()
    await fire(next, 'click')
    await settle()
    assert.ok(viewer(), 'stepping keeps it open')
    assert.equal(focused(), label(next), 'stepping moves no focus')
    await fire(next, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(!viewer())
    assert.ok(document.activeElement === second, `focus on ${focused()}`)

    await fire(thumbs()[0], 'click')
    await settle()
    await fire(findAll(viewer(), (n) => n.tagName === 'IMG')[0], 'click')
    await settle()
    assert.ok(viewer(), 'a click on the image keeps it open')
    assert.ok(scrim(), 'the dark area click target exists')
    await fire(scrim(), 'click')
    await settle()
    assert.ok(!viewer(), 'closed by the dark area')
  } finally { m.unmount() }
})

test('PromptImages over a Modal: Tab stays in the viewer; Esc closes only the viewer', T, async () => {
  // A Modal hosting a prompt's images.
  let closes = 0
  const m = await mount(() => [
    h(Modal, { open: true, title: 'Turn', onClose: () => { closes++ } }, { default: () => h(PromptImages, { images: [IMAGE] }) }),
  ])
  try {
    const thumb = thumbs()[0]
    thumb.focus()
    await fire(thumb, 'click')
    await settle()
    const x = byAttr('aria-label', 'Close (Esc)')
    assert.ok(x && viewer()?.contains(x), 'the viewer\'s X')
    x.focus()
    const e = await fire(x, 'keydown', { key: 'Tab' })
    assert.equal(e.defaultPrevented, true, 'the viewer takes Tab')
    assert.ok(document.activeElement === x, `one image: Tab stays on the X, focus on ${focused()}`)
    await fire(x, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(!viewer())
    assert.equal(closes, 0, 'the Modal stays open')
    assert.ok(document.activeElement === thumb, `focus on ${focused()}`)
  } finally { m.unmount() }
})
