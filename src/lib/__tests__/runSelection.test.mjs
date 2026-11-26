// Unit tests for lib/runSelection.ts (CA-25: several History rows at once).
// Run: node --test src/lib/__tests__/runSelection.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  EMPTY_SELECTION, clickIntent, escClearsSelection, keepListed, planBulk, popupOpen, selectRange, toggleRun,
} from '../runSelection.ts'

const SRC = new URL('../../', import.meta.url).pathname

const order = ['a', 'b', 'c', 'd', 'e']
const ids = (sel) => [...sel.ids].sort()

test('clickIntent: ⌘ on macOS, Ctrl elsewhere toggles; Shift ranges; a plain click opens', () => {
  const keys = (k) => ({ metaKey: false, ctrlKey: false, shiftKey: false, ...k })
  assert.equal(clickIntent(keys({ metaKey: true }), true), 'toggle')
  assert.equal(clickIntent(keys({ ctrlKey: true }), true), null)
  assert.equal(clickIntent(keys({ ctrlKey: true }), false), 'toggle')
  assert.equal(clickIntent(keys({ metaKey: true }), false), null)
  assert.equal(clickIntent(keys({ shiftKey: true }), true), 'range')
  assert.equal(clickIntent(keys({}), true), null)
})

test('toggle adds a row, a second toggle takes it out; the row anchors', () => {
  let sel = toggleRun(EMPTY_SELECTION, 'b')
  sel = toggleRun(sel, 'd')
  assert.deepEqual(ids(sel), ['b', 'd'])
  assert.equal(sel.anchor, 'd')
  sel = toggleRun(sel, 'b')
  assert.deepEqual(ids(sel), ['d'])
  assert.equal(sel.anchor, 'b')
  assert.equal(EMPTY_SELECTION.ids.size, 0, 'the empty selection is never changed')
})

test('a range follows the given order, both ways, and keeps what was picked', () => {
  const down = selectRange(toggleRun(EMPTY_SELECTION, 'b'), 'd', order)
  assert.deepEqual(ids(down), ['b', 'c', 'd'])
  assert.equal(down.anchor, 'b')
  const up = selectRange(toggleRun(EMPTY_SELECTION, 'd'), 'a', order)
  assert.deepEqual(ids(up), ['a', 'b', 'c', 'd'])
  const plus = selectRange(toggleRun(toggleRun(EMPTY_SELECTION, 'e'), 'a'), 'b', order)
  assert.deepEqual(ids(plus), ['a', 'b', 'e'])
})

test('a range spans pages: the order is the whole list, not one page', () => {
  const all = Array.from({ length: 120 }, (_, i) => `r${i}`)
  const sel = selectRange(toggleRun(EMPTY_SELECTION, 'r10'), 'r109', all)
  assert.equal(sel.ids.size, 100)
})

test('a range without an anchor (or a gone one) picks the row and anchors it', () => {
  const sel = selectRange(EMPTY_SELECTION, 'c', order)
  assert.deepEqual(ids(sel), ['c'])
  assert.equal(sel.anchor, 'c')
  const stale = selectRange({ ids: new Set(), anchor: 'gone' }, 'b', order)
  assert.deepEqual(ids(stale), ['b'])
  assert.equal(selectRange(EMPTY_SELECTION, 'unknown', order), EMPTY_SELECTION)
})

test('clear: keepListed drops rows that left the list, and the anchor with them', () => {
  const sel = { ids: new Set(['a', 'c', 'x']), anchor: 'x' }
  const kept = keepListed(sel, order)
  assert.deepEqual(ids(kept), ['a', 'c'])
  assert.equal(kept.anchor, null)
  assert.equal(keepListed(kept, order), kept, 'unchanged: same object')
  assert.equal(keepListed(kept, []).ids.size, 0)
})

test('planBulk skips running rows for archive and trash, protected ones for trash only', () => {
  const runs = [
    { id: 'a' },
    { id: 'run', running: true },
    { id: 'safe', protected: true },
    { id: 'both', protected: true, running: true },
  ]
  const isRunning = (r) => !!r.running
  const archive = planBulk(runs, 'archive', isRunning)
  assert.deepEqual(archive.targets.map((r) => r.id), ['a', 'safe'])
  assert.deepEqual([archive.running, archive.protected], [2, 0])
  const trash = planBulk(runs, 'trash', isRunning)
  assert.deepEqual(trash.targets.map((r) => r.id), ['a'])
  assert.deepEqual([trash.running, trash.protected], [2, 1])
  assert.equal(planBulk(runs, 'flag', isRunning).targets.length, 4)
  assert.equal(planBulk(runs, 'unarchive', isRunning).targets.length, 4)
})

test('escClearsSelection: an Esc from the rail or the body clears; a field, dialog or menu keeps it', () => {
  const esc = (over = {}) => ({ key: 'Escape', defaultPrevented: false, isComposing: false, keyCode: 27, ...over })
  assert.equal(escClearsSelection(esc(), 2, false, 'other'), true, 'focus on the body (a clicked row in WebKit)')
  assert.equal(escClearsSelection(esc(), 2, false, 'rail'), true, 'inside the rail, its search box too')
  assert.equal(escClearsSelection(esc(), 2, false, 'field'), false, 'a text field elsewhere owns its Esc')
  assert.equal(escClearsSelection(esc(), 0, false, 'other'), false, 'nothing picked')
  assert.equal(escClearsSelection(esc(), 2, true, 'other'), false, 'a dialog or menu was open')
  assert.equal(escClearsSelection(esc({ defaultPrevented: true }), 2, false, 'other'), false, 'a handler took it')
  assert.equal(escClearsSelection(esc({ isComposing: true }), 2, false, 'rail'), false, 'IME cancel')
  assert.equal(escClearsSelection(esc({ keyCode: 229 }), 2, false, 'rail'), false, 'IME cancel (keyCode 229)')
  assert.equal(escClearsSelection(esc({ key: 'Enter' }), 2, false, 'other'), false)
})

// The macOS webview does not focus a clicked button, so the Esc must be heard on the
// window, not on the rail (QA F-1); only while rows are picked.
test('History listens for Esc on the window while rows are picked, and marks picked rows', () => {
  const composable = readFileSync(SRC + 'components/sessions/useRunSelection.ts', 'utf8')
  const rail = readFileSync(SRC + 'components/sessions/RunSessionRail.vue', 'utf8')
  assert.match(composable, /watch\(\(\) => selectedCount\.value > 0, listenEsc\)/)
  assert.match(composable, /onScopeDispose\(\(\) => listenEsc\(false\)\)/)
  assert.match(composable, /escClearsSelection\(ev, [^)]*\)\)\) escUnlessIme\(ev, clearSelection\)/)
  assert.doesNotMatch(rail, /@keydown="onSelectionKeydown"/)
  assert.match(rail, /data-run-history/)
  assert.match(rail, /:aria-pressed="selectedCount > 0 \? isSelected\(run\.id\) : undefined"/)
})

// Undo after a bulk archive works by id, whatever Project is on screen now, and says
// when it failed (QA N-2).
test('bulk archive Undo goes by id and reports a failure', () => {
  const composable = readFileSync(SRC + 'components/sessions/useRunSelection.ts', 'utf8')
  const undo = composable.slice(composable.indexOf("label: t('run.archive.undo')"))
  assert.match(undo, /each\(done\.map\(\(id\) => \(\{ id \}\)\)/)
  assert.doesNotMatch(undo.slice(0, 400), /runs\.runs\.filter/)
  assert.match(undo, /toast\.error\(t\('run\.bulk\.undoFailed'/)
})

// A Changed files tab keeps its `role="listbox"` mounted while hidden (v-show), so
// counting every match made each Esc look taken (CR R-1).
test('popupOpen: only a menu, dialog or listbox on screen counts', () => {
  const el = (rects) => ({ getClientRects: () => ({ length: rects }) })
  const root = (...els) => ({
    querySelectorAll: (sel) => {
      assert.equal(sel, '[role="menu"], [role="dialog"], [role="listbox"]')
      return els
    },
  })
  assert.equal(popupOpen(root()), false, 'none mounted')
  assert.equal(popupOpen(root(el(0))), false, 'a hidden listbox (Changed files tab under v-show)')
  assert.equal(popupOpen(root(el(0), el(1))), true, 'a visible menu or dialog next to it')
  assert.equal(popupOpen(root(el(2))), true)
})

test('History asks popupOpen whether a popup took the Esc', () => {
  const composable = readFileSync(SRC + 'components/sessions/useRunSelection.ts', 'utf8')
  assert.match(composable, /escTaken = hasOpenModal\(\) \|\| popupOpen\(document\)/)
  assert.doesNotMatch(composable, /document\.querySelector\(/)
})
