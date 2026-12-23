// Unit tests for lib/composerChipLayout.ts (when the composer toolbar's chips drop their labels).
// Run: node --test src/lib/__tests__/composerChipLayout.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { hideOptionalChips } from '../composerChipLayout.ts'

// A ~1000px pane seen in the field: row 982, full start group 770, gap 6.
const wide = { paneWidth: 1000, rowWidth: 982, startFull: 770, gap: 6 }

test('under 700px the chips are always hidden, whatever fits', () => {
  assert.equal(hideOptionalChips({ ...wide, paneWidth: 699, endNow: 70 }), true)
  assert.equal(hideOptionalChips({ ...wide, paneWidth: 0, endNow: 0 }), true)
  assert.equal(hideOptionalChips({ paneWidth: 699, rowWidth: 0, startFull: 0, endNow: 0, gap: 0 }), true)
})

test('not measured yet: the full layout shows so it can be measured', () => {
  assert.equal(hideOptionalChips({ ...wide, startFull: 0, endNow: 250 }), false)
  assert.equal(hideOptionalChips({ ...wide, rowWidth: 0, endNow: 250 }), false)
  assert.equal(hideOptionalChips({ ...wide, paneWidth: 700, startFull: 0, endNow: 250 }), false)
})

test('running with Cancel only on a wide pane: the full row fits, chips stay full', () => {
  assert.equal(hideOptionalChips({ ...wide, endNow: 70 }), false)
})

test('Cancel + Steer + Queue overflow the row: chips fold', () => {
  assert.equal(hideOptionalChips({ ...wide, endNow: 250 }), true)
})

test('the end group shrinking back unfolds the chips with no resize or session switch', () => {
  assert.equal(hideOptionalChips({ ...wide, endNow: 250 }), true)
  assert.equal(hideOptionalChips({ ...wide, endNow: 70 }), false)
})

test('an exact fit stays full; one pixel more folds', () => {
  assert.equal(hideOptionalChips({ ...wide, endNow: 982 - 770 - 6 }), false)
  assert.equal(hideOptionalChips({ ...wide, endNow: 982 - 770 - 6 + 1 }), true)
})

test('same measurements give the same answer: nothing depends on the fold itself', () => {
  const m = { ...wide, endNow: 205 }
  assert.equal(hideOptionalChips(m), hideOptionalChips({ ...m }))
})

test('the Effort popover lists levels only: the empty "Default" row stays filtered out', async () => {
  const { readFileSync } = await import('node:fs')
  const src = readFileSync(new URL('../../components/sessions/useComposerChips.ts', import.meta.url), 'utf8')
  assert.match(src, /defaultEffortChoices\([^)]*\)\s*\.filter\(\(c\) => c\.value\)/)
})
