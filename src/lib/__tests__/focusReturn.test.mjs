// Unit tests for lib/focusReturn.ts (handing focus back after a keyboard-opened menu
// closes), run on the real Vue scheduler: fields that take focus do it from a watcher
// after `await nextTick()` (rename input in FileTreeNode, ui/PromptModal); a modal
// (ui/Modal, aria-modal) is in the DOM once the render that opens it has run.
// Run: node --test src/lib/__tests__/focusReturn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { nextTick, ref, watch } from 'vue'
import { focusIfLost, isModalOpen } from '../focusReturn.ts'

// A document whose focus starts on a menu item; unmounting the menu drops focus to <body>.
function setup() {
  const body = { name: 'body' }
  let modalRendered = false
  const doc = {
    activeElement: { name: 'menu item' },
    body,
    querySelector: (sel) => (sel === '[aria-modal="true"]' && modalRendered ? { name: 'dialog' } : null),
  }
  const el = (name) => ({ name, focus: () => { doc.activeElement = el.cache[name] } })
  el.cache = {}
  for (const n of ['row', 'field']) el.cache[n] = el(n)
  const menuOpen = ref(true)
  watch(menuOpen, (open) => { if (!open) doc.activeElement = body })
  // A dialog field / rename input that focuses itself once it is shown.
  const fieldShown = ref(false)
  watch(fieldShown, async (shown) => {
    if (!shown) return
    await nextTick()
    el.cache.field.focus()
  })
  // A dialog that focuses nothing itself (ConfirmModal without `single` / `focusCancel`).
  const modalOpen = ref(false)
  watch(modalOpen, (open) => { modalRendered = open })
  const settle = () => new Promise((r) => setTimeout(r, 0))
  return { doc, menuOpen, fieldShown, modalOpen, settle, row: () => el.cache.row, field: el.cache.field }
}

test('focusReturn: closing the menu with Esc puts focus back on the row', async () => {
  const s = setup()
  s.menuOpen.value = false
  focusIfLost(s.row, s.doc)
  await s.settle()
  assert.equal(s.doc.activeElement.name, 'row')
})

test('focusReturn: an action that focuses a field (rename, prompt) keeps it', async () => {
  const s = setup()
  s.menuOpen.value = false
  focusIfLost(s.row, s.doc)
  s.fieldShown.value = true
  await s.settle()
  assert.equal(s.doc.activeElement.name, 'field')
})

test('focusReturn: focus already moved elsewhere is left alone', async () => {
  const s = setup()
  s.doc.activeElement = s.field
  focusIfLost(s.row, s.doc)
  await s.settle()
  assert.equal(s.doc.activeElement.name, 'field')
})

test('focusReturn: a row that is gone is skipped', async () => {
  const s = setup()
  s.menuOpen.value = false
  focusIfLost(() => null, s.doc)
  await s.settle()
  assert.equal(s.doc.activeElement, s.doc.body)
})

test('focusReturn: an open modal that focuses nothing keeps focus off the row behind it', async () => {
  const s = setup()
  // Delete: the item click opens the confirm, then the menu closes.
  s.modalOpen.value = true
  s.menuOpen.value = false
  focusIfLost(s.row, s.doc)
  await s.settle()
  assert.equal(s.doc.activeElement, s.doc.body)
})

test('focusReturn: isModalOpen sees a modal that opens after focus went back to the row', async () => {
  // "Compare with…" opens its modal only after an event round trip, when focusIfLost
  // has already run: the row's key handler asks isModalOpen at key time instead.
  const s = setup()
  s.menuOpen.value = false
  focusIfLost(s.row, s.doc)
  await s.settle()
  assert.equal(s.doc.activeElement.name, 'row')
  assert.equal(isModalOpen(s.doc), false)
  s.modalOpen.value = true
  await nextTick()
  assert.equal(isModalOpen(s.doc), true)
})
