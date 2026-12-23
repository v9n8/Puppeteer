// Unit tests for lib/turnPosition.ts (prompt navigator counter + "Top" button).
// Run: node --test src/lib/__tests__/turnPosition.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  hasPromptAfter, hitsPastScan, isAwayFromTop, loadedTurnAtOffset, navList, promptsBefore, turnAtOffset,
  turnCounterLabel, turnIndexAt, windowFirstSeq,
} from '../turnPosition.ts'

// Tops relative to the container's visible top: scrollTop shifts every turn up.
const at = (offsets, scrollTop) => (i) => offsets[i] - scrollTop
const OFFSETS = [16, 400, 900, 2000, 2050]
const ANCHOR = 16

test('turnIndexAt: above the first turn is -1', () => {
  assert.equal(turnIndexAt(2, at([100, 400], 0), ANCHOR), -1)
})

test('turnIndexAt: no turns is -1', () => {
  assert.equal(turnIndexAt(0, () => 0, ANCHOR), -1)
})

test('turnIndexAt: the turn parked at the anchor line counts as current', () => {
  assert.equal(turnIndexAt(OFFSETS.length, at(OFFSETS, 0), ANCHOR), 0)
  assert.equal(turnIndexAt(OFFSETS.length, at(OFFSETS, 900 - ANCHOR), ANCHOR), 2)
})

test('turnIndexAt: between two turns picks the one above', () => {
  assert.equal(turnIndexAt(OFFSETS.length, at(OFFSETS, 600), ANCHOR), 1)
  assert.equal(turnIndexAt(OFFSETS.length, at(OFFSETS, 1500), ANCHOR), 2)
})

test('turnIndexAt: scrolled past the last turn picks the last', () => {
  assert.equal(turnIndexAt(OFFSETS.length, at(OFFSETS, 99999), ANCHOR), OFFSETS.length - 1)
})

test('turnIndexAt: matches a linear scan on every scroll position', () => {
  const offsets = Array.from({ length: 500 }, (_, i) => 20 + i * 137)
  for (let scrollTop = 0; scrollTop < 500 * 137 + 200; scrollTop += 53) {
    let linear = -1
    for (let i = 0; i < offsets.length; i++) {
      if (offsets[i] - scrollTop > ANCHOR) break
      linear = i
    }
    assert.equal(turnIndexAt(offsets.length, at(offsets, scrollTop), ANCHOR), linear)
  }
})

test('turnIndexAt: reads only a few tops on a long list', () => {
  const offsets = Array.from({ length: 500 }, (_, i) => i * 100)
  let reads = 0
  turnIndexAt(offsets.length, (i) => {
    reads++
    return offsets[i] - 25000
  }, ANCHOR)
  assert.ok(reads <= 10, `read ${reads} tops`)
})

test('turnCounterLabel: n/N, 1-based', () => {
  assert.equal(turnCounterLabel(0, 12), '1/12')
  assert.equal(turnCounterLabel(11, 12), '12/12')
})

test('turnCounterLabel: above the first prompt shows –/N', () => {
  assert.equal(turnCounterLabel(-1, 12), '–/12')
})

test('turnCounterLabel: a prompt past the list counts itself in N', () => {
  assert.equal(turnCounterLabel(9, 9), '10/10')
  assert.equal(turnCounterLabel(10, 9), '11/11')
  assert.equal(turnCounterLabel(-1, 9), '–/9')
})

test('isAwayFromTop: window that starts later is always away', () => {
  assert.equal(isAwayFromTop(true, 12), true)
  assert.equal(isAwayFromTop(true, null), true)
})

test('isAwayFromTop: landed on the first prompt is at the top', () => {
  assert.equal(isAwayFromTop(false, 12), false)
  assert.equal(isAwayFromTop(false, 0), false)
  assert.equal(isAwayFromTop(false, null), false)
})

test('isAwayFromTop: first prompt scrolled past the top edge is away', () => {
  assert.equal(isAwayFromTop(false, -1), true)
  assert.equal(isAwayFromTop(false, -5000), true)
})

test('promptsBefore: a window starting at a prompt begins with that prompt', () => {
  assert.equal(promptsBefore([0, 100, 250], 100), 1)
  assert.equal(promptsBefore([0, 100, 250], 0), 0)
})

test('promptsBefore: a window starting mid-turn begins with the next prompt', () => {
  assert.equal(promptsBefore([0, 100, 250], 180), 2)
  assert.equal(promptsBefore([0, 100, 250], 900), 3)
})

test('promptsBefore: prompts without a known offset are not counted', () => {
  assert.equal(promptsBefore([undefined, undefined], 500), 0)
  assert.equal(promptsBefore([0, undefined, 250], 300), 2)
})

test('turnAtOffset: 1-based turn the offset falls in; a prompt\'s own record counts', () => {
  assert.equal(turnAtOffset(OFFSETS, 16), 1)
  assert.equal(turnAtOffset(OFFSETS, 399), 1)
  assert.equal(turnAtOffset(OFFSETS, 400), 2)
  assert.equal(turnAtOffset(OFFSETS, 99999), 5)
})

test('turnAtOffset: before the first prompt or no offsets known is null', () => {
  assert.equal(turnAtOffset(OFFSETS, 3), null)
  assert.equal(turnAtOffset([undefined], 50), null)
  assert.equal(turnAtOffset([], 50), null)
})

// A scan of 10 prompts; the session got 2 more since (at 1000 and 1100, not
// scanned). The live copy holds the log from prompt 8 (byte 700) to the end.
const SCAN = [0, 100, 200, 300, 400, 500, 600, 700, 800, 900]

test('loadedTurnAtOffset: counts from the copy\'s start, so prompts sent since the scan do not shift it', () => {
  assert.equal(loadedTurnAtOffset(SCAN, 700, 850), 1, 'a hit in prompt 9 is the copy\'s second prompt')
  assert.equal(loadedTurnAtOffset(SCAN, 700, 700), 0, 'a prompt\'s own record counts')
  assert.equal(loadedTurnAtOffset(SCAN, 700, 899), 1)
})

test('loadedTurnAtOffset: a copy starting mid-turn begins with the next prompt; before it is -1', () => {
  assert.equal(loadedTurnAtOffset(SCAN, 750, 850), 0)
  assert.equal(loadedTurnAtOffset(SCAN, 750, 760), -1)
  assert.equal(loadedTurnAtOffset([undefined, 800], 0, 850), 0, 'prompts without a known offset are not counted')
})

test('hasPromptAfter: a scanned prompt after the hit means every prompt before it is scanned', () => {
  assert.equal(hasPromptAfter(SCAN, 850), true)
  assert.equal(hasPromptAfter(SCAN, 950), false, 'a hit in the last scanned turn may follow an unscanned prompt')
  assert.equal(hasPromptAfter([], 0), false)
  assert.equal(hasPromptAfter([undefined], 0), false)
})

// A scan of 9 prompts, 1000 B apart; a 10th was sent since (not scanned).
// The live copy holds the log from prompt 7 (byte 6000): 4 prompts loaded.
const SCANNED = Array.from({ length: 9 }, (_, i) => ({ label: `p${i + 1}`, offset: i * 1000 }))

test('windowFirstSeq: a scan missing the latest prompts does not shift the window', () => {
  assert.equal(windowFirstSeq(SCANNED, 4, 6000), 6, 'the tail rule would give 5')
})

test('windowFirstSeq: without a start the loaded prompts are the tail', () => {
  assert.equal(windowFirstSeq(SCANNED, 4, null), 5)
  assert.equal(windowFirstSeq(SCANNED, 9, null), 0)
  assert.equal(windowFirstSeq(SCANNED, 12, null), 0)
  assert.equal(windowFirstSeq([], 3, null), 0)
})

test('windowFirstSeq: prompts without a known offset are not counted', () => {
  assert.equal(windowFirstSeq([{ label: 'a' }, { label: 'b' }, { label: 'c' }], 3, 6000), 0)
})

test('windowFirstSeq: a start past every scanned prompt counts them all', () => {
  assert.equal(windowFirstSeq(SCANNED, 4, 8500), 9)
  assert.equal(windowFirstSeq(SCANNED, 1, 99999), 9)
})

test('windowFirstSeq: a window from byte 0 starts at the first prompt', () => {
  assert.equal(windowFirstSeq(SCANNED, 4, 0), 0)
  assert.equal(windowFirstSeq(SCANNED, 9, 0), 0)
})

test('windowFirstSeq: the prompt at the start byte is the first loaded one', () => {
  assert.equal(windowFirstSeq(SCANNED, 4, 6000), 6, 'the prompt at byte 6000 is not counted')
  assert.equal(windowFirstSeq(SCANNED, 3, 6001), 7, 'a window starting mid-turn begins with the next prompt')
})

// Loaded prompts as the live pane holds them (`entryIndex` + label, no offset).
const loaded = (...labels) => labels.map((label, i) => ({ entryIndex: i * 3, label }))

test('navList: without a start the scan is used when it has every loaded prompt', () => {
  assert.equal(navList(SCANNED, loaded('p6', 'p7', 'p8', 'p9'), null), SCANNED)
  assert.equal(navList(SCANNED, loaded(...SCANNED.map((t) => t.label)), null), SCANNED)
})

test('navList: without a start a shorter scan gives way to the loaded labels', () => {
  assert.deepEqual(navList(SCANNED.slice(0, 3), loaded('a', 'b', 'c', 'd'), null), [
    { label: 'a' }, { label: 'b' }, { label: 'c' }, { label: 'd' },
  ])
})

test('navList: before the scan the loaded labels are listed', () => {
  assert.deepEqual(navList([], loaded('a', 'b'), null), [{ label: 'a' }, { label: 'b' }])
  assert.deepEqual(navList([], [], null), [])
})

test('navList: before the scan a live copy lists its loaded labels', () => {
  assert.deepEqual(navList([], loaded('p7', 'p8'), 6000), [{ label: 'p7' }, { label: 'p8' }])
})

// The live copy holds the log from prompt 7 (byte 6000): p7–p9 scanned, p10 sent since.
test('navList: a live copy appends the prompt sent since the scan', () => {
  assert.deepEqual(navList(SCANNED, loaded('p7', 'p8', 'p9', 'p10'), 6000), [...SCANNED, { label: 'p10' }])
})

// A scan of 3; the copy holds the log from prompt 2 (byte 1000); 2 prompts sent since.
// The minimap's tooltip shows when a prompt was sent, for loaded prompts too.
test('navList: a loaded prompt keeps its send time', () => {
  const live = [{ entryIndex: 0, label: 'p7' }, { entryIndex: 3, label: 'p8' }, { entryIndex: 6, label: 'p9' },
    { entryIndex: 9, label: 'p10', at: 1_700_000_000_000 }]
  assert.deepEqual(navList(SCANNED, live, 6000), [...SCANNED, { label: 'p10', at: 1_700_000_000_000 }])
  assert.deepEqual(navList([], [{ entryIndex: 0, label: 'a', at: 5 }], null), [{ label: 'a', at: 5 }])
})

test('navList: more prompts sent than the scan has before the copy still follow the scan', () => {
  assert.deepEqual(navList(SCANNED.slice(0, 3), loaded('p2', 'p3', 'p4', 'p5'), 1000), [
    ...SCANNED.slice(0, 3), { label: 'p4' }, { label: 'p5' },
  ])
})

test('navList: a scan with more prompts than the copy loaded is kept as is', () => {
  assert.equal(navList(SCANNED, loaded('p7', 'p8'), 6000), SCANNED, 'e.g. right after a rewind, before the rescan')
  assert.equal(navList(SCANNED, loaded('p7', 'p8', 'p9'), 6000), SCANNED, 'nothing sent since the scan')
})

test('navList: a start past every scanned prompt appends every loaded prompt', () => {
  assert.deepEqual(navList(SCANNED, loaded('p10'), 8500), [...SCANNED, { label: 'p10' }])
})

test('navList: paging older prompts into the copy keeps the list', () => {
  assert.deepEqual(navList(SCANNED, loaded('p4', 'p5', 'p6', 'p7', 'p8', 'p9', 'p10'), 3000), [...SCANNED, { label: 'p10' }])
})

test('windowFirstSeq: the prompts sent since the scan do not move the window', () => {
  assert.equal(windowFirstSeq(navList(SCANNED.slice(0, 3), loaded('p2', 'p3', 'p4', 'p5'), 1000), 4, 1000), 1, 'the scan or the loaded labels alone gave 0')
  assert.equal(windowFirstSeq(navList(SCANNED, loaded('p7', 'p8', 'p9', 'p10'), 6000), 4, 6000), 6)
})

// A scan of 3 prompts (bytes 0, 100, 200); 2 sent since, listed by label only.
const NAV = [{ label: 'p1', offset: 0 }, { label: 'p2', offset: 100 }, { label: 'p3', offset: 200 }, { label: 'p4' }, { label: 'p5' }]

test('hitsPastScan: a hit after the last scanned prompt may sit in one sent since', () => {
  assert.equal(hitsPastScan(NAV, [50, 450]), true)
})

test('hitsPastScan: hits before the last scanned prompt are numbered right', () => {
  assert.equal(hitsPastScan(NAV, [0, 50, 199]), false)
})

test('hitsPastScan: nothing to read again when every prompt is scanned', () => {
  assert.equal(hitsPastScan(NAV.slice(0, 3), [450]), false)
})

test('hitsPastScan: before the scan no offset is known', () => {
  assert.equal(hitsPastScan(NAV.map(({ label }) => ({ label })), [450]), false)
  assert.equal(hitsPastScan([], [450]), false)
})

test('hitsPastScan: no hits', () => {
  assert.equal(hitsPastScan(NAV, []), false)
})

test("hitsPastScan: a hit at the last scanned prompt's own record may precede a prompt sent since", () => {
  assert.equal(hitsPastScan(NAV, [200]), true)
})
