// Unit tests for lib/calendarViews.ts (periods, stepping, coverage, roving focus).
// Pinned to a zone with summer time so calendar-day maths is checked across a DST night
// (Europe/Berlin moves 02:00 → 03:00 on 2027-03-28). Node applies TZ set at runtime.
// Run: node --test src/lib/__tests__/calendarViews.test.mjs
process.env.TZ = 'Europe/Berlin'

const { test } = await import('node:test')
const assert = (await import('node:assert/strict')).default
const {
  AGENDA_DAYS, VIEW_MODE_KEY, dayCoverage, dayMonthParams, highlightRange, hhmm, loadViewMode, moveSlot, parseViewMode,
  periodBounds, periodLabel, saveViewMode, stepAnchor, timedSegments,
} = await import('../calendarViews.ts')

const d = (y, m, day, h = 0, min = 0) => new Date(y, m - 1, day, h, min, 0, 0)
const ymd = (x) => `${x.getFullYear()}-${x.getMonth() + 1}-${x.getDate()} ${x.getHours()}:${String(x.getMinutes()).padStart(2, '0')}`

test('parseViewMode keeps month and turns everything else into week', () => {
  assert.equal(parseViewMode('month'), 'month')
  for (const raw of ['week', null, undefined, '', 'day', 'agenda', 'MONTH', 1]) assert.equal(parseViewMode(raw), 'week', String(raw))
})

test('loadViewMode / saveViewMode fall back instead of throwing when the storage refuses', () => {
  const store = new Map()
  const ok = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) }
  assert.equal(loadViewMode(ok), 'week')
  assert.equal(saveViewMode(ok, 'month'), true)
  assert.equal(store.get(VIEW_MODE_KEY), 'month')
  assert.equal(loadViewMode(ok), 'month')
  const broken = { getItem: () => { throw new Error('denied') }, setItem: () => { throw new Error('quota') } }
  assert.equal(loadViewMode(broken), 'week')
  assert.equal(saveViewMode(broken, 'month'), false)
  // No storage at all (touching window.localStorage threw): Week, nothing saved.
  assert.equal(loadViewMode(null), 'week')
  assert.equal(saveViewMode(null, 'month'), false)
})

test('periodBounds week starts on the chosen weekday for an anchor on every day of the week', () => {
  for (let day = 28; day <= 31; day++) {
    const mon = periodBounds(d(2026, 12, day), 'week', 1)
    assert.equal(ymd(mon.start), '2026-12-28 0:00')
    assert.equal(ymd(mon.end), '2027-1-4 0:00')
  }
  for (const day of [1, 2, 3]) assert.equal(ymd(periodBounds(d(2027, 1, day), 'week', 1).start), '2026-12-28 0:00')
  const sun = periodBounds(d(2026, 12, 30), 'week', 0)
  assert.equal(ymd(sun.start), '2026-12-27 0:00')
  assert.equal(ymd(sun.end), '2027-1-3 0:00')
  assert.equal(ymd(periodBounds(d(2027, 1, 3), 'week', 0).start), '2027-1-3 0:00')
})

test('periodBounds week across the DST night ends on the next local midnight, not 7 × 24 h later', () => {
  const { start, end } = periodBounds(d(2027, 3, 25), 'week', 1)
  assert.equal(ymd(start), '2027-3-22 0:00')
  assert.equal(ymd(end), '2027-3-29 0:00')
  assert.equal(end.getTime() - start.getTime(), 7 * 24 * 3600e3 - 3600e3)
})

test('periodBounds month is the 42-day grid; agenda is 14 calendar days from the start of the anchor day', () => {
  const m = periodBounds(d(2027, 8, 31, 15), 'month', 1)
  assert.equal(ymd(m.start), '2027-7-26 0:00')
  assert.equal(ymd(m.end), '2027-9-6 0:00')
  const feb = periodBounds(d(2027, 2, 10), 'month', 0)
  assert.equal(ymd(feb.start), '2027-1-31 0:00')
  const a = periodBounds(d(2027, 3, 20, 17, 45), 'agenda', 1)
  assert.equal(ymd(a.start), '2027-3-20 0:00')
  assert.equal(ymd(a.end), '2027-4-3 0:00')
  assert.equal(AGENDA_DAYS, 14)
})

test('stepAnchor moves one week, one month from the 1st (never past a short month) and 14 days', () => {
  assert.equal(ymd(stepAnchor(d(2026, 12, 30, 10), 'week', 1)), '2027-1-6 10:00')
  assert.equal(ymd(stepAnchor(d(2027, 3, 24, 10), 'week', 1)), '2027-3-31 10:00')
  assert.equal(ymd(stepAnchor(d(2027, 1, 31), 'month', 1)), '2027-2-1 0:00')
  assert.equal(ymd(stepAnchor(d(2027, 1, 31), 'month', -1)), '2026-12-1 0:00')
  assert.equal(ymd(stepAnchor(d(2026, 12, 15), 'month', 1)), '2027-1-1 0:00')
  assert.equal(ymd(stepAnchor(d(2027, 3, 20, 9), 'agenda', 1)), '2027-4-3 9:00')
  assert.equal(ymd(stepAnchor(d(2027, 4, 3, 9), 'agenda', -1)), '2027-3-20 9:00')
})

test('a day picked in the month picker lands in the period that contains it, and that period is tinted', () => {
  for (const mode of ['week', 'month']) {
    for (const ws of [0, 1]) {
      for (const picked of [d(2027, 1, 1), d(2027, 2, 28), d(2027, 3, 28), d(2027, 8, 31)]) {
        const { start, end } = periodBounds(picked, mode, ws)
        assert.ok(start <= picked && picked < end, `${mode} ws${ws} ${ymd(picked)}`)
        const tint = highlightRange(picked, mode, ws)
        assert.ok(tint.start <= picked && picked < tint.end, `tint ${mode} ws${ws} ${ymd(picked)}`)
      }
    }
  }
  const month = highlightRange(d(2027, 2, 14), 'month', 1)
  assert.equal(ymd(month.start), '2027-2-1 0:00')
  assert.equal(ymd(month.end), '2027-3-1 0:00')
  assert.equal(ymd(highlightRange(d(2027, 1, 3), 'week', 0).start), '2027-1-3 0:00')
})

test('periodLabel names the anchor month for week and month, the first and last day for the list', () => {
  assert.deepEqual(periodLabel(d(2027, 1, 1), 'week', 1), { kind: 'month', year: 2027, month: 1 })
  assert.deepEqual(periodLabel(d(2026, 12, 30), 'month', 0), { kind: 'month', year: 2026, month: 12 })
  const list = periodLabel(d(2026, 12, 30, 14), 'agenda', 1)
  assert.equal(list.kind, 'range')
  assert.equal(ymd(list.start), '2026-12-30 0:00')
  assert.equal(ymd(list.last), '2027-1-12 0:00')
})

const days = (from, n) => Array.from({ length: n }, (_, i) => d(from.getFullYear(), from.getMonth() + 1, from.getDate() + i))
const names = (cov) => cov.map((list) => list.map((p) => p.name).join(','))

test('dayCoverage puts a timed event crossing midnight on both days, one ending at 00:00 on one day', () => {
  const items = [
    { name: 'late', allDay: false, start: d(2027, 1, 4, 22), end: d(2027, 1, 5, 2) },
    { name: 'toMidnight', allDay: false, start: d(2027, 1, 4, 23), end: d(2027, 1, 5, 0) },
    { name: 'zero', allDay: false, start: d(2027, 1, 6, 9), end: d(2027, 1, 6, 9) },
    { name: 'long', allDay: false, start: d(2027, 1, 6, 20), end: d(2027, 1, 8, 8) },
  ]
  assert.deepEqual(names(dayCoverage(items, days(d(2027, 1, 4), 5))), ['late,toMidnight', 'late', 'zero,long', 'long', 'long'])
})

test('dayCoverage covers the DST night with calendar days', () => {
  const items = [{ name: 'dst', allDay: false, start: d(2027, 3, 27, 22), end: d(2027, 3, 28, 4) }]
  assert.deepEqual(names(dayCoverage(items, days(d(2027, 3, 27), 3))), ['dst', 'dst', ''])
})

test('dayCoverage spreads all-day events (end = last day) across a month edge in a 42-day window', () => {
  const items = [
    { name: 'trip', allDay: true, start: d(2027, 7, 30), end: d(2027, 8, 1) },
    { name: 'one', allDay: true, start: d(2027, 8, 2), end: d(2027, 8, 2) },
    { name: 'before', allDay: true, start: d(2027, 7, 20), end: d(2027, 7, 27) },
    { name: 'spill', allDay: true, start: d(2027, 9, 4), end: d(2027, 9, 8) },
  ]
  const grid = days(d(2027, 7, 26), 42)
  const cov = names(dayCoverage(items, grid))
  assert.equal(cov.length, 42)
  assert.deepEqual(cov.slice(0, 8), ['before', 'before', '', '', 'trip', 'trip', 'trip', 'one'])
  assert.deepEqual(cov.slice(40), ['spill', 'spill'])
})

test('timedSegments clips to the day and flags a part that began the day before', () => {
  const ev = { start: d(2027, 1, 4, 22, 30), end: d(2027, 1, 6, 1, 15) }
  assert.deepEqual(timedSegments(ev, d(2027, 1, 4)), { startMin: 22 * 60 + 30, endMin: 1440, fromPrevDay: false })
  assert.deepEqual(timedSegments(ev, d(2027, 1, 5)), { startMin: 0, endMin: 1440, fromPrevDay: true })
  assert.deepEqual(timedSegments(ev, d(2027, 1, 6)), { startMin: 0, endMin: 75, fromPrevDay: true })
  assert.deepEqual(timedSegments({ start: d(2027, 1, 4, 9), end: d(2027, 1, 4, 9) }, d(2027, 1, 4)), { startMin: 540, endMin: 570, fromPrevDay: false })
  assert.deepEqual(timedSegments({ start: d(2027, 1, 4, 23, 50), end: d(2027, 1, 4, 23, 50) }, d(2027, 1, 4)).endMin, 1440)
})

test('moveSlot: arrows move one cell, stop at the grid edge; ←/→ wrap rows only when asked', () => {
  // Week: 7 columns (days) × 24 rows (hours).
  assert.equal(moveSlot(9 * 7 + 3, 'ArrowDown', 7, 24, false), 10 * 7 + 3)
  assert.equal(moveSlot(9 * 7 + 3, 'ArrowUp', 7, 24, false), 8 * 7 + 3)
  assert.equal(moveSlot(9 * 7 + 3, 'ArrowRight', 7, 24, false), 9 * 7 + 4)
  assert.equal(moveSlot(9 * 7 + 6, 'ArrowRight', 7, 24, false), 9 * 7 + 6, 'Sunday column stays')
  assert.equal(moveSlot(9 * 7, 'ArrowLeft', 7, 24, false), 9 * 7, 'Monday column stays')
  assert.equal(moveSlot(3, 'ArrowUp', 7, 24, false), 3, '00:00 row stays')
  assert.equal(moveSlot(23 * 7 + 3, 'ArrowDown', 7, 24, false), 23 * 7 + 3, '23:00 row stays')
  // Month: 7 × 6, read like text.
  assert.equal(moveSlot(6, 'ArrowRight', 7, 6, true), 7)
  assert.equal(moveSlot(7, 'ArrowLeft', 7, 6, true), 6)
  assert.equal(moveSlot(0, 'ArrowLeft', 7, 6, true), 0)
  assert.equal(moveSlot(41, 'ArrowRight', 7, 6, true), 41)
  assert.equal(moveSlot(38, 'ArrowDown', 7, 6, true), 38)
  assert.equal(moveSlot(10, 'ArrowUp', 7, 6, true), 3)
  for (const key of ['Enter', 'Tab', 'a', 'Home']) assert.equal(moveSlot(10, key, 7, 6, true), null)
})

test('dayMonthParams pads day and month for "30/12" / "01/01"; hhmm is 24 h', () => {
  assert.deepEqual(dayMonthParams(d(2027, 1, 1)), { d: '01', m: '01' })
  assert.deepEqual(dayMonthParams(d(2026, 12, 30)), { d: '30', m: '12' })
  assert.equal(hhmm(d(2027, 1, 1, 9, 5)), '09:05')
  assert.equal(hhmm(d(2027, 1, 1, 23, 0)), '23:00')
})
