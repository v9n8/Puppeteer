// Unit tests for lib/calendarOverlay.ts (the Calendar's "From Puppeteer" layer: schedule
// runs and note due dates on the grid, off by default).
// Run: node --test src/lib/__tests__/calendarOverlay.test.mjs
// A fixed zone without DST (UTC+7), so local-day placement is checked, not the host's zone.
process.env.TZ = 'Asia/Ho_Chi_Minh'

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  OVERLAY_NOTES, OVERLAY_SCHEDULES, moreShowsDayList, noteItems, overlayFlags, overlayGroupState, overlayItemsFor,
  scheduleItems, toggleOverlayIds,
} from '../calendarOverlay.ts'
import { calendarsForBackend, googleChoiceChanged, isCalendarShown, shownCount } from '../calendarPicker.ts'
import { parseEventTime } from '../calendar.ts'
import { dayCoverage } from '../calendarViews.ts'

// Week of Mon 2026-12-28 .. Sun 2027-01-03, local time.
const week = { start: new Date(2026, 11, 28), end: new Date(2027, 0, 4) }
const sched = (o = {}) => ({ id: 's1', name: 'Nightly', enabled: true, proposed: false, next_run_at: null, ...o })
const note = (o = {}) => ({ id: 'n1', title: 'Report', due_date: null, due_time: null, status: null, ...o })

test('the reserved ids cannot be a Google calendar of an account and are never sent to Google', () => {
  assert.equal(OVERLAY_SCHEDULES, 'puppeteer|schedules')
  assert.equal(OVERLAY_NOTES, 'puppeteer|notes')
  assert.deepEqual(calendarsForBackend(['A|work', OVERLAY_SCHEDULES, OVERLAY_NOTES]), ['A|work'])
})

test('off by default: an absent list or one without the reserved ids turns nothing on', () => {
  for (const shown of [null, [], ['A|work', 'B|']]) {
    assert.deepEqual(overlayFlags(shown), { schedules: false, notes: false }, JSON.stringify(shown))
    assert.equal(overlayGroupState(shown), 'none')
  }
  const s = [sched({ next_run_at: '2026-12-30T02:00:00Z' })]
  const n = [note({ due_date: '2026-12-30' })]
  assert.deepEqual(overlayItemsFor(overlayFlags(null), s, n, week), [])
  assert.deepEqual(overlayItemsFor(overlayFlags(['A|work']), s, n, week), [])
})

test('each tick turns on its own part only; the group row shows all / some / none', () => {
  assert.deepEqual(overlayFlags([OVERLAY_SCHEDULES]), { schedules: true, notes: false })
  assert.deepEqual(overlayFlags([OVERLAY_NOTES, 'A|work']), { schedules: false, notes: true })
  assert.equal(overlayGroupState([OVERLAY_NOTES]), 'some')
  assert.equal(overlayGroupState([OVERLAY_SCHEDULES, OVERLAY_NOTES]), 'all')
  const s = [sched({ next_run_at: '2026-12-30T02:00:00Z' })]
  const n = [note({ due_date: '2026-12-30' })]
  assert.deepEqual(overlayItemsFor(overlayFlags([OVERLAY_NOTES]), s, n, week).map(i => i.kind), ['note'])
  assert.deepEqual(overlayItemsFor(overlayFlags([OVERLAY_SCHEDULES, OVERLAY_NOTES]), s, n, week).map(i => i.kind), ['schedule', 'note'])
})

test('toggleOverlayIds keeps the Google choice and other entries, sorted and unique', () => {
  // Absent list: only the layer id is written, so every account keeps Google's choice.
  assert.deepEqual(toggleOverlayIds(null, 'schedules', true), [OVERLAY_SCHEDULES])
  const cal = { account_id: 'A', calendar_id: 'work', selected: true, primary: true, access_role: 'owner' }
  const after = toggleOverlayIds(null, 'group', true)
  assert.deepEqual(after, [OVERLAY_NOTES, OVERLAY_SCHEDULES])
  assert.equal(isCalendarShown(cal, after), true)
  assert.equal(shownCount([cal], after), 1, 'the layer is not counted as a calendar')
  // Group off removes both, keeps the Google entries.
  assert.deepEqual(toggleOverlayIds(['B|', OVERLAY_NOTES, 'A|work', OVERLAY_SCHEDULES], 'group', false), ['A|work', 'B|'])
  // One part on / off; ticking twice does not duplicate.
  assert.deepEqual(toggleOverlayIds(['A|work', OVERLAY_NOTES], 'notes', true), ['A|work', OVERLAY_NOTES])
  assert.deepEqual(toggleOverlayIds(['A|work', OVERLAY_NOTES], 'notes', false), ['A|work'])
  assert.deepEqual(toggleOverlayIds([OVERLAY_SCHEDULES], 'notes', true), [OVERLAY_NOTES, OVERLAY_SCHEDULES])
})

test('scheduleItems: only the next run of a schedule that will run, start inclusive, end exclusive', () => {
  const items = scheduleItems([
    sched({ id: 'in', next_run_at: '2026-12-30T02:00:00Z' }),
    sched({ id: 'off', enabled: false, next_run_at: '2026-12-30T02:00:00Z' }),
    sched({ id: 'proposed', proposed: true, next_run_at: '2026-12-30T02:00:00Z' }),
    sched({ id: 'none', next_run_at: null }),
    sched({ id: 'garbage', next_run_at: 'not a date' }),
    // Exactly the range start (local midnight Monday = 17:00 UTC Sunday): in.
    sched({ id: 'at-start', next_run_at: '2026-12-27T17:00:00Z' }),
    // Exactly the range end: out.
    sched({ id: 'at-end', next_run_at: '2027-01-03T17:00:00Z' }),
    sched({ id: 'before', next_run_at: '2026-12-27T16:59:00Z' }),
  ], week)
  assert.deepEqual(items.map(i => i.id), ['in', 'at-start'])
  const [it] = items
  assert.equal(it.kind, 'schedule')
  assert.equal(it.name, 'Nightly')
  assert.equal(it.all_day, false)
  assert.equal(it.done, false)
  const p = parseEventTime(it)
  assert.equal(p.end.getTime() - p.start.getTime(), 30 * 60_000, 'a 30-minute block')
})

test('scheduleItems: a UTC run lands on the local day (23:30 UTC is the next morning at UTC+7)', () => {
  const [it] = scheduleItems([sched({ next_run_at: '2026-12-29T23:30:00Z' })], week)
  const p = parseEventTime(it)
  assert.equal(p.start.getDate(), 30)
  assert.equal(p.start.getHours(), 6)
  assert.equal(p.start.getMinutes(), 30)
  const days = Array.from({ length: 7 }, (_, i) => new Date(2026, 11, 28 + i))
  const cover = dayCoverage([{ it, ...p }], days).map(l => l.length)
  assert.deepEqual(cover, [0, 0, 1, 0, 0, 0, 0])
})

test('noteItems: a date alone is all-day with an exclusive end; with a time it is timed at local time', () => {
  const items = noteItems([
    note({ id: 'date', due_date: '2026-12-30' }),
    note({ id: 'timed', due_date: '2026-12-31', due_time: '14:15' }),
    note({ id: 'done', due_date: '2027-01-02', status: 'done' }),
    note({ id: 'no-date', due_time: '10:00' }),
    note({ id: 'bad-date', due_date: '30/12/2026' }),
    note({ id: 'out', due_date: '2027-01-04' }),
    note({ id: 'out-before', due_date: '2026-12-27' }),
    note({ id: 'timed-out', due_date: '2027-01-04', due_time: '00:00' }),
  ], week)
  assert.deepEqual(items.map(i => i.id), ['date', 'timed', 'done'])

  const [date, timed, done] = items
  assert.deepEqual([date.start, date.end, date.all_day], ['2026-12-30', '2026-12-31', true])
  const pd = parseEventTime(date)
  assert.equal(pd.allDay, true)
  assert.equal(pd.start.getTime(), pd.end.getTime(), 'one day: the exclusive end steps back onto it')

  assert.equal(timed.all_day, false)
  const pt = parseEventTime(timed)
  assert.deepEqual([pt.start.getDate(), pt.start.getHours(), pt.start.getMinutes()], [31, 14, 15])
  assert.equal(pt.end.getTime() - pt.start.getTime(), 30 * 60_000)

  // Done notes are still returned, flagged so the grid dims them.
  assert.equal(done.done, true)
  assert.equal(date.done, false)
})

test('noteItems: an unreadable time falls back to the date alone; a late time crosses midnight', () => {
  const [bad] = noteItems([note({ due_date: '2026-12-30', due_time: '25:99' })], week)
  assert.equal(bad.all_day, true)
  const [late] = noteItems([note({ due_date: '2026-12-30', due_time: '23:45' })], week)
  const p = parseEventTime(late)
  const days = Array.from({ length: 7 }, (_, i) => new Date(2026, 11, 28 + i))
  assert.deepEqual(dayCoverage([{ late, ...p }], days).map(l => l.length), [0, 0, 1, 1, 0, 0, 0])
})

test('noteItems: an empty title stays empty (the grid shows "Untitled")', () => {
  const [it] = noteItems([note({ title: '', due_date: '2026-12-30' })], week)
  assert.equal(it.name, '')
})

test('month "+N": the day list only when an event is hidden, else the week', () => {
  const ev = { ev: { id: 'e' } }
  const ov = { ov: { id: 'o' } }
  // 3 events shown + 1 note hidden: the list would only repeat the 3 events.
  assert.equal(moreShowsDayList([ev, ev, ev, ov], 3), false)
  assert.equal(moreShowsDayList([ev, ev, ev, ev, ov], 3), true)
  assert.equal(moreShowsDayList([ov, ov, ov, ov], 3), false)
})

test('ticking the layer does not change what Google is asked for', () => {
  const j = (a) => JSON.stringify(a)
  assert.equal(googleChoiceChanged(null, j(toggleOverlayIds(null, 'group', true))), false)
  assert.equal(googleChoiceChanged(j(['A|work']), j(['A|work', OVERLAY_NOTES])), false)
  assert.equal(googleChoiceChanged(j([OVERLAY_SCHEDULES, 'A|work']), j(['A|work'])), false)
  // Absent and "names no account" are the same choice.
  assert.equal(googleChoiceChanged(null, '[]'), false)
  assert.equal(googleChoiceChanged(j(['A|work']), j(['A|work', 'A|team'])), true)
  assert.equal(googleChoiceChanged(null, j(['A|'])), true)
})

const read = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8')

test('the grids draw the layer with a dashed warning border, as text, and the agenda does not', () => {
  for (const grid of ['components/calendar/CalendarWeekGrid.vue', 'components/calendar/CalendarMonthGrid.vue']) {
    const src = read(grid)
    assert.match(src, /overlay\?: CalendarOverlayItem\[\]/, grid)
    assert.match(src, /border-dashed border-warning/, grid)
    assert.match(src, /calendarOverlay\.schedulePrefix/, grid)
    assert.match(src, /calendarOverlay\.notePrefix/, grid)
    assert.match(src, /t\('item\.untitled'\)/, grid)
    assert.match(src, /emit\('openOverlay', /, grid)
    assert.match(src, /opacity-50 line-through/, grid)
    assert.match(src, /t\('noteFields\.statuses\.done'\)/, grid)
    assert.match(src, /hover:bg-warning\/20/, grid)
  }
  assert.match(read('components/calendar/CalendarMonthGrid.vue'), /moreShowsDayList\(cell, 3\)/)
  // The store skips the Google reload when only the layer ids change.
  assert.match(read('stores/googleCalendar.ts'), /!googleChoiceChanged\(before, now\)/)
  assert.doesNotMatch(read('components/calendar/CalendarAgenda.vue'), /overlay/i)
  // Overlay items stay out of the event lists (no reminder, edit, RSVP or panel path).
  assert.doesNotMatch(read('stores/googleCalendar.ts'), /calendarOverlay/)
})

test('the picker has the "From Puppeteer" group with real ticks', () => {
  const src = read('components/calendar/CalendarPicker.vue')
  assert.match(src, /t\('calendarOverlay\.group'\)/)
  assert.match(src, /t\('calendarOverlay\.schedules'\)/)
  assert.match(src, /t\('calendarOverlay\.notes'\)/)
  assert.match(src, /:indeterminate="overlayState === 'some'"/)
  assert.match(src, /toggleOverlayIds\(/)
  assert.match(src, /border-dashed border-warning bg-warning\/10" aria-hidden="true"/)
})
