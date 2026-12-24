// Runtime tests for the PromptImages viewer as a member of lib/modalStack: its
// z-index against a ui/Modal below or above it, keys only while it is the top
// dialog, focus moving onto it when it opens, and Tab / Shift+Tab kept inside it
// (lib/dialogTrapDom). The real SFCs are mounted on the focus-aware element tree of
// ./dialogFocusRuntime/harness.mjs; the Slack lightbox's wiring is pinned in
// overlayFocus.test.mjs.
//
// Run: node --test src/lib/__tests__/imageViewerStackRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, byAttr, findAll, fire, h, label, mount, ref, settle, startRuntime, stopRuntime, textOf } from './dialogFocusRuntime/harness.mjs'

let Modal, PromptImages, modalStack
before(async () => {
  ({ Modal, PromptImages, modalStack } = await startRuntime({
    Modal: 'src/components/ui/Modal.vue',
    PromptImages: 'src/components/sessions/PromptImages.vue',
  }))
}, T)
after(stopRuntime)

// 1×1 transparent GIF; the element tree never decodes it.
const IMAGE = { media_type: 'image/gif', data: 'R0lGODlhAQABAAAAACw=' }
const dialogs = () => findAll(body, (n) => n.attrs?.role === 'dialog')
const thumbs = () => findAll(body, (n) => n.attrs?.['aria-label'] === 'View the image')
const viewer = () => dialogs().find((d) => d.attrs['aria-label'] === 'Attached image') ?? null
const backdrop = () => findAll(body, (n) => /(^| )ui-backdrop( |$)/.test(n.attrs?.class ?? ''))[0] ?? null
const modalPanel = () => dialogs().find((d) => d !== viewer()) ?? null
const counter = () => textOf(viewer()).match(/\d+\/\d+/)?.[0]
const focused = () => label(document.activeElement)
const X = 'Close (Esc)'
const PREV = 'Previous image (←)'
const NEXT = 'Next image (→)'

async function openFrom(thumb) {
  thumb.focus()
  await fire(thumb, 'click')
  await settle()
  assert.ok(viewer(), 'the viewer is open')
}

// Tab (or Shift+Tab) from the focused element; returns the event.
const tab = (shiftKey = false) => fire(document.activeElement, 'keydown', { key: 'Tab', shiftKey })

// A Modal (`title`) holding `images` thumbnails.
const inModal = (images, onClose = () => {}) =>
  mount(() => [h(Modal, { open: true, title: 'Host', onClose }, { default: () => h(PromptImages, { images }) })])

// The viewer on a plain page, and a Modal with a search field and a row that opens over it.
async function viewerThenModal() {
  const modalOpen = ref(false)
  let closes = 0
  const m = await mount(() => [
    h(PromptImages, { images: [IMAGE, IMAGE] }),
    h(Modal, { open: modalOpen.value, title: 'Palette', onClose: () => { closes++; modalOpen.value = false } }, {
      default: () => [h('input', { 'data-t': 'search' }), h('button', { 'data-t': 'row' }, 'Row')],
    }),
  ])
  await openFrom(thumbs()[0])
  const next = byAttr('aria-label', NEXT)
  next.focus()
  modalOpen.value = true
  await settle()
  assert.ok(byAttr('data-t', 'search'), 'the Modal is open over the viewer')
  return { m, next, closes: () => closes }
}

test('PromptImages in a Modal: the viewer draws above the Modal by its stack z-index', T, async () => {
  const m = await inModal([IMAGE])
  try {
    await openFrom(thumbs()[0])
    const v = viewer()
    const below = Number(backdrop().style.zIndex)
    assert.ok(Number(v.style.zIndex) > below, `viewer z ${v.style.zIndex}, Modal z ${below}`)
    assert.doesNotMatch(v.attrs.class, /(^| )z-50( |$)/)
  } finally { m.unmount() }
})

test('PromptImages over a Modal: Esc closes the viewer, the next Esc the Modal', T, async () => {
  let closes = 0
  const m = await inModal([IMAGE], () => { closes++ })
  try {
    await openFrom(thumbs()[0])
    await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(!viewer(), 'the viewer closed')
    assert.equal(closes, 0, 'the Modal stays open')
    await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await settle()
    assert.equal(closes, 1, 'the Modal is the top dialog again')
  } finally { m.unmount() }
})

test('PromptImages: the open viewer counts as an open dialog until it closes or unmounts', T, async () => {
  const show = ref(true)
  const m = await mount(() => [show.value ? h(PromptImages, { images: [IMAGE] }) : null])
  try {
    assert.equal(modalStack.hasOpenModal(), false)
    await openFrom(thumbs()[0])
    assert.equal(modalStack.hasOpenModal(), true, 'open')
    await fire(byAttr('aria-label', X), 'click')
    await settle()
    assert.ok(!viewer())
    assert.equal(modalStack.hasOpenModal(), false, 'closed by the X')
    await openFrom(thumbs()[0])
    assert.equal(modalStack.hasOpenModal(), true, 'open again')
    show.value = false
    await settle()
    assert.equal(modalStack.hasOpenModal(), false, 'unmounted while open')
  } finally { m.unmount() }
})

test('PromptImages: a Modal opened over the viewer keeps its own Esc and arrow keys', T, async () => {
  const { m, next, closes } = await viewerThenModal()
  try {
    const search = byAttr('data-t', 'search')
    search.focus()
    assert.equal(counter(), '1/2')
    for (const key of ['ArrowLeft', 'ArrowRight']) {
      const e = await fire(search, 'keydown', { key })
      await settle()
      assert.equal(e.defaultPrevented, false, `${key} reaches the field`)
      assert.equal(counter(), '1/2', `${key} does not step the viewer behind`)
    }
    await fire(search, 'keydown', { key: 'Escape' })
    await settle()
    assert.equal(closes(), 1, 'Esc closed the Modal')
    assert.ok(!byAttr('data-t', 'search'))
    assert.ok(viewer(), 'the viewer stays open')
    // The viewer is found as the top dialog (one symbol for the stack and lib/dialogFocus).
    assert.ok(document.activeElement === next, `focus on ${focused()}`)
  } finally { m.unmount() }
})

test('PromptImages: a Modal opened over the viewer keeps Tab, also with focus lost to <body>', T, async () => {
  const { m } = await viewerThenModal()
  try {
    byAttr('data-t', 'search').focus()
    const e = await tab()
    assert.equal(e.defaultPrevented, true)
    assert.equal(focused(), 'BUTTON[row]')
    document.activeElement = body
    await tab()
    assert.ok(modalPanel().contains(document.activeElement), `focus on ${focused()}`)
    assert.notEqual(focused(), `BUTTON[${X}]`)
  } finally { m.unmount() }
})

test('PromptImages: opening moves focus onto the viewer, which stays out of the Tab order', T, async () => {
  const m = await mount(() => [h(PromptImages, { images: [IMAGE] })])
  try {
    await openFrom(thumbs()[0])
    const v = viewer()
    assert.ok(document.activeElement === v, `focus on ${focused()}`)
    assert.equal(v.attrs.tabindex, '-1')
    assert.match(v.attrs.class, /(^| )outline-none( |$)/)
  } finally { m.unmount() }
})

test('PromptImages over a Modal: Tab and Shift+Tab cycle the viewer\'s controls only', T, async () => {
  const m = await inModal([IMAGE, IMAGE])
  try {
    await openFrom(thumbs()[0])
    viewer().focus()
    const seen = []
    for (let i = 0; i < 4; i++) {
      const e = await tab()
      assert.equal(e.defaultPrevented, true, `Tab ${i + 1} is prevented`)
      seen.push(focused())
    }
    assert.deepEqual(seen, [X, PREV, NEXT, X].map((l) => `BUTTON[${l}]`))
    const back = await tab(true)
    assert.equal(back.defaultPrevented, true)
    assert.equal(focused(), `BUTTON[${NEXT}]`)
  } finally { m.unmount() }
})

test('PromptImages over a Modal: Tab with focus lost to <body> enters the viewer, not the Modal', T, async () => {
  const m = await inModal([IMAGE, IMAGE])
  try {
    await openFrom(thumbs()[0])
    document.activeElement = body
    const e = await tab()
    assert.equal(e.defaultPrevented, true)
    assert.equal(focused(), `BUTTON[${X}]`)
    assert.ok(viewer().contains(document.activeElement))
  } finally { m.unmount() }
})

test('PromptImages on a plain page: Tab from the last control wraps to the first; the X returns to the thumbnail', T, async () => {
  const m = await mount(() => [h(PromptImages, { images: [IMAGE, IMAGE] }), h('button', { 'data-t': 'page' }, 'Page')])
  try {
    const thumb = thumbs()[1]
    await openFrom(thumb)
    byAttr('aria-label', NEXT).focus()
    const e = await tab()
    assert.equal(e.defaultPrevented, true)
    assert.equal(focused(), `BUTTON[${X}]`)
    await fire(document.activeElement, 'click')
    await settle()
    assert.ok(!viewer())
    assert.ok(document.activeElement === thumb, `focus on ${focused()}`)
  } finally { m.unmount() }
})

test('PromptImages in a Modal: Esc after stepping returns to the thumbnail, the Modal stays open', T, async () => {
  let closes = 0
  const m = await inModal([IMAGE, IMAGE], () => { closes++ })
  try {
    const thumb = thumbs()[0]
    await openFrom(thumb)
    await fire(byAttr('aria-label', NEXT), 'click')
    await settle()
    assert.equal(counter(), '2/2')
    await fire(document.activeElement, 'keydown', { key: 'Escape' })
    await settle()
    assert.ok(!viewer())
    assert.equal(closes, 0)
    assert.ok(document.activeElement === thumb, `focus on ${focused()}`)
  } finally { m.unmount() }
})
