// Unit tests for lib/calendarGrid.ts (month grid, weekday order, radix week-start mapping).
// Run: node --test src/lib/__tests__/calendarGrid.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  WEEKDAY_KEYS, addDays, leadDays, monthGrid, radixWeekStartsOn, shiftMonth, weekdayOf, weekdayOrder,
} from '../calendarGrid.ts'
import { DEFAULT_WEEK_START } from '../weekStart.ts'

test('the default week starts on Monday', () => {
  assert.equal(DEFAULT_WEEK_START, 1)
})

test('weekday order: Monday first or Sunday first', () => {
  assert.deepEqual(weekdayOrder(1).map((d) => WEEKDAY_KEYS[d]), ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'])
  assert.deepEqual(weekdayOrder(0).map((d) => WEEKDAY_KEYS[d]), ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'])
})

test('the head row reads T2 … CN in vi and Mo … Su in en with a Monday start', () => {
  const labels = (lang) => {
    const url = new URL(`../../i18n/locales/${lang}/dateTimePicker.json`, import.meta.url)
    const { weekdays } = JSON.parse(readFileSync(url, 'utf8'))
    return weekdayOrder(1).map((d) => weekdays[WEEKDAY_KEYS[d]])
  }
  assert.deepEqual(labels('vi'), ['T2', 'T3', 'T4', 'T5', 'T6', 'T7', 'CN'])
  assert.deepEqual(labels('en'), ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'])
})

test('December 2026 starts on a Tuesday: one lead cell with a Monday start, two with Sunday', () => {
  assert.equal(weekdayOf('2026-12-01'), 2)
  assert.equal(leadDays(2, 1), 1)
  assert.equal(leadDays(2, 0), 2)
  const grid = monthGrid(2026, 12, 1)
  assert.equal(grid.length, 42)
  assert.deepEqual(grid[0], { ymd: '2026-11-30', inMonth: false })
  assert.deepEqual(grid[1], { ymd: '2026-12-01', inMonth: true })
  assert.equal(monthGrid(2026, 12, 0)[2].ymd, '2026-12-01')
})

test('lead cells for a few months, both week starts', () => {
  // 2026-02-01 Sunday, 2026-06-01 Monday, 2026-08-01 Saturday
  assert.equal(monthGrid(2026, 2, 1).findIndex((c) => c.inMonth), 6)
  assert.equal(monthGrid(2026, 2, 0).findIndex((c) => c.inMonth), 0)
  assert.equal(monthGrid(2026, 6, 1).findIndex((c) => c.inMonth), 0)
  assert.equal(monthGrid(2026, 8, 1).findIndex((c) => c.inMonth), 5)
  assert.equal(monthGrid(2026, 8, 0).findIndex((c) => c.inMonth), 6)
})

test('the grid covers the whole month and every column keeps its weekday', () => {
  const grid = monthGrid(2028, 2, 1)
  assert.equal(grid.filter((c) => c.inMonth).length, 29)
  grid.forEach((c, i) => assert.equal(weekdayOf(c.ymd), weekdayOrder(1)[i % 7]))
})

test('shiftMonth crosses years both ways', () => {
  assert.deepEqual(shiftMonth({ year: 2026, month: 12 }, 1), { year: 2027, month: 1 })
  assert.deepEqual(shiftMonth({ year: 2026, month: 1 }, -1), { year: 2025, month: 12 })
  assert.deepEqual(shiftMonth({ year: 2026, month: 3 }, -12), { year: 2025, month: 3 })
  assert.deepEqual(shiftMonth({ year: 2026, month: 3 }, 12), { year: 2027, month: 3 })
})

test('addDays crosses months and years', () => {
  assert.equal(addDays('2026-12-31', 1), '2027-01-01')
  assert.equal(addDays('2026-03-01', -1), '2026-02-28')
  assert.equal(addDays('2026-12-01', -7), '2026-11-24')
})

test('radix weekStartsOn is corrected by the locale index of Monday', () => {
  // vi-VN counts from Monday (index 0), en-US from Sunday (Monday = 1).
  assert.equal(radixWeekStartsOn(1, 0), 0)
  assert.equal(radixWeekStartsOn(1, 1), 1)
  assert.equal(radixWeekStartsOn(0, 0), 6)
  assert.equal(radixWeekStartsOn(0, 1), 0)
})
