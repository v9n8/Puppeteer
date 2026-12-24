// Runtime test for the fullscreen view's find and steps logic (useFullscreenTools):
// the real composable, loaded through Vite for the `@/` alias, with plain refs for
// the dialog's state and a fake find area. The whole-turn view starts from the main
// log's steps choice, toggles its own copy, hands the nested log the open query, and
// an Esc closes an open find bar before it reaches the dialog.
//
// Run: node --test src/lib/__tests__/fullscreenToolsRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, nextTick, ref } from 'vue'
import { startVite } from './codexContextRuntime/vite.mjs'

const T = { timeout: 120_000 }
let vite, useFullscreenTools
before(async () => {
  vite = await startVite()
  ;({ useFullscreenTools } = await vite.load('src/components/sessions/useFullscreenTools.ts'))
}, T)
after(async () => {
  await vite?.close()
})

function mount({ turn = true, mainOpen = false } = {}) {
  const open = ref(false)
  const isTurn = ref(turn)
  const main = ref({ open: mainOpen, seq: 7 })
  const calls = { findClose: 0, refreshKeep: 0 }
  const find = {
    open: ref(false),
    query: ref(''),
    caseSensitive: ref(false),
    closeFind: () => { calls.findClose++; find.open.value = false },
    refreshKeep: () => { calls.refreshKeep++ },
  }
  const scope = effectScope()
  const tools = scope.run(() => useFullscreenTools({
    open: () => open.value,
    turn: () => isTurn.value,
    initialStepsOpen: () => main.value.open,
    find,
  }))
  return { open, isTurn, main, find, calls, tools, stop: () => scope.stop() }
}

function key(over = {}) {
  const e = { key: 'Escape', isComposing: false, keyCode: 27, stopped: 0, ...over }
  e.stopPropagation = () => { e.stopped++ }
  return e
}

test('opening the whole-turn view applies the main log\'s steps choice once', T, async () => {
  for (const mainOpen of [true, false]) {
    const m = mount({ mainOpen })
    const seq = m.tools.steps.value.seq
    m.open.value = true
    await nextTick()
    assert.deepEqual(m.tools.steps.value, { open: mainOpen, seq: seq + 1 })
    await nextTick()
    assert.equal(m.tools.steps.value.seq, seq + 1, 'applied once per opening')
    m.open.value = false
    await nextTick()
    m.open.value = true
    await nextTick()
    assert.equal(m.tools.steps.value.seq, seq + 2, 'opened again: applied again')
    m.stop()
  }
})

test('opening the answer view leaves the steps alone', T, async () => {
  const m = mount({ turn: false, mainOpen: true })
  const before = { ...m.tools.steps.value }
  m.open.value = true
  await nextTick()
  assert.deepEqual(m.tools.steps.value, before)
  m.stop()
})

test('the toggle flips this view\'s steps only and refreshes the find ranges', T, async () => {
  const m = mount({ mainOpen: false })
  m.open.value = true
  await nextTick()
  const seq = m.tools.steps.value.seq
  m.tools.toggleSteps()
  assert.deepEqual(m.tools.steps.value, { open: true, seq: seq + 1 })
  m.tools.toggleSteps()
  assert.deepEqual(m.tools.steps.value, { open: false, seq: seq + 2 })
  assert.equal(m.calls.refreshKeep, 2)
  assert.deepEqual(m.main.value, { open: false, seq: 7 }, 'the main log\'s choice is never written')
  m.stop()
})

test('the nested log groups steps and gets the query only while find is open', T, async () => {
  const m = mount()
  m.find.query.value = 'needle'
  assert.equal(m.tools.nestedLog.value.groupSteps, true)
  assert.equal(m.tools.nestedLog.value.findQuery, '', 'closed bar: no query')
  m.find.open.value = true
  assert.equal(m.tools.nestedLog.value.findQuery, 'needle')
  assert.equal(m.tools.nestedLog.value.findCaseSensitive, false)
  m.find.caseSensitive.value = true
  assert.equal(m.tools.nestedLog.value.findCaseSensitive, true)
  m.tools.toggleSteps()
  assert.deepEqual(m.tools.nestedLog.value.stepsCommand, m.tools.steps.value)
  m.stop()
})

test('Esc closes an open find bar and stops there; a closed bar, IME Esc or another key passes on', T, () => {
  const m = mount()
  m.find.open.value = true
  const first = key()
  m.tools.onEscape(first)
  assert.equal(first.stopped, 1, 'the dialog does not see it')
  assert.equal(m.calls.findClose, 1)
  const second = key()
  m.tools.onEscape(second)
  assert.equal(second.stopped, 0, 'find closed: the dialog closes')
  assert.equal(m.calls.findClose, 1)
  m.find.open.value = true
  for (const other of [key({ isComposing: true }), key({ keyCode: 229 }), key({ key: 'Enter', keyCode: 13 })]) {
    m.tools.onEscape(other)
    assert.equal(other.stopped, 0)
  }
  assert.equal(m.calls.findClose, 1, 'IME Esc and other keys leave the bar open')
  m.stop()
})

test('closing the dialog closes its find bar', T, async () => {
  const m = mount()
  m.open.value = true
  await nextTick()
  m.find.open.value = true
  m.open.value = false
  await nextTick()
  assert.equal(m.calls.findClose, 1)
  assert.equal(m.find.open.value, false)
  m.stop()
})
