// Unit tests for lib/calendarAgenda.ts (the narrow window's list).
// Run: node --test src/lib/__tests__/calendarAgenda.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { agendaGroups, agendaSubtitle, isPast } from '../calendarAgenda.ts'

const d = (y, m, day, h = 0, min = 0) => new Date(y, m - 1, day, h, min, 0, 0)
const timed = (title, s, e, extra = {}) => ({
  title, start: s.toISOString(), end: e.toISOString(), all_day: false,
  recurring_event_id: null, location: null, calendar_summary: 'Work', ...extra,
})
const allDay = (title, s, eExcl, extra = {}) => ({
  title, start: s, end: eExcl, all_day: true, recurring_event_id: null, location: null, calendar_summary: 'Holidays', ...extra,
})
const NOW = d(2026, 12, 30, 15, 52)
const BOUNDS = { start: d(2026, 12, 30), end: d(2027, 1, 13) }
const view = (groups) => groups.map((g) => [`${g.day.getMonth() + 1}/${g.day.getDate()}`, g.rel, g.rows.map((r) => r.ev.title)])

test('agendaGroups lists only days with events, in order, with today / tomorrow named', () => {
  const groups = agendaGroups([
    timed('Sprint planning', d(2026, 12, 30, 13, 30), d(2026, 12, 30, 14, 30)),
    timed('Tất niên', d(2026, 12, 31, 18), d(2026, 12, 31, 21)),
    timed('Daily standup', d(2026, 12, 30, 9), d(2026, 12, 30, 9, 15)),
    allDay('Tết Dương lịch', '2027-01-01', '2027-01-02'),
    timed('Daily standup', d(2026, 12, 31, 9), d(2026, 12, 31, 9, 15)),
  ], BOUNDS, NOW)
  assert.deepEqual(view(groups), [
    ['12/30', 'today', ['Daily standup', 'Sprint planning']],
    ['12/31', 'tomorrow', ['Daily standup', 'Tất niên']],
    ['1/1', null, ['Tết Dương lịch']],
  ])
})

test('agendaGroups lists a multi-day event under each day it covers, all-day first', () => {
  const groups = agendaGroups([
    timed('Early', d(2027, 1, 2, 7), d(2027, 1, 2, 8)),
    allDay('Trip', '2027-01-01', '2027-01-04'),
    timed('Overnight', d(2027, 1, 3, 22), d(2027, 1, 4, 2)),
  ], BOUNDS, NOW)
  assert.deepEqual(view(groups), [
    ['1/1', null, ['Trip']],
    ['1/2', null, ['Trip', 'Early']],
    ['1/3', null, ['Trip', 'Overnight']],
    ['1/4', null, ['Overnight']],
  ])
})

test('agendaGroups keeps an event still running from before the first day and drops one at the end bound', () => {
  const groups = agendaGroups([
    timed('Ongoing since yesterday', d(2026, 12, 29, 20), d(2026, 12, 30, 1)),
    timed('At the end bound', d(2027, 1, 13, 0), d(2027, 1, 13, 1)),
    timed('Last day', d(2027, 1, 12, 23), d(2027, 1, 12, 23, 30)),
  ], BOUNDS, NOW)
  assert.deepEqual(view(groups), [['12/30', 'today', ['Ongoing since yesterday']], ['1/12', null, ['Last day']]])
  assert.deepEqual(agendaGroups([], BOUNDS, NOW), [])
})

test('agendaSubtitle: past, then ongoing, then starts within the hour', () => {
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 30, 9), d(2026, 12, 30, 9, 15), { recurring_event_id: 's' }), NOW), { kind: 'past' })
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 30, 15), d(2026, 12, 30, 16), { location: 'Room' }), NOW), { kind: 'ongoing' })
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 30, 16), d(2026, 12, 30, 16, 30), { recurring_event_id: 's' }), NOW), { kind: 'startsIn', minutes: 8 })
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 30, 16, 52), d(2026, 12, 30, 17, 30)), NOW), { kind: 'startsIn', minutes: 60 })
  assert.notEqual(agendaSubtitle(timed('a', d(2026, 12, 30, 16, 53), d(2026, 12, 30, 17, 30)), NOW).kind, 'startsIn')
})

test('agendaSubtitle later: repeats, then location, then calendar name', () => {
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 31, 9), d(2026, 12, 31, 9, 15), { recurring_event_id: 's', location: 'Room' }), NOW), { kind: 'recurring' })
  assert.deepEqual(agendaSubtitle(timed('a', d(2026, 12, 31, 18), d(2026, 12, 31, 21), { location: 'Nhà hàng Sen' }), NOW), { kind: 'location', text: 'Nhà hàng Sen' })
  assert.deepEqual(agendaSubtitle(allDay('Tết', '2027-01-01', '2027-01-02', { calendar_summary: 'Ngày lễ Việt Nam' }), NOW), { kind: 'calendar', text: 'Ngày lễ Việt Nam' })
})

test('an all-day event is past only after midnight following its last day, and never "ongoing"', () => {
  const today = allDay('Today', '2026-12-30', '2026-12-31')
  assert.equal(isPast(today, NOW), false)
  assert.equal(isPast(today, d(2026, 12, 31, 0)), true)
  assert.equal(agendaSubtitle(today, NOW).kind, 'calendar')
})
