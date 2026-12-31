// Unit tests for lib/calendarPicker.ts (the saved calendar choice of the Calendar
// screen: what is shown, the account row's tick, the next saved list).
// Run: node --test src/lib/__tests__/calendarPicker.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  SHOWN_CALENDARS_SETTING, accountState, calendarKey, calendarsForBackend, eventsOfShownCalendars,
  isCalendarShown, isReadOnlyCalendar, parseShownCalendars, shownCount, withAccount, withCalendar,
} from '../calendarPicker.ts'

const cal = (account_id, calendar_id, o = {}) =>
  ({ account_id, calendar_id, selected: false, primary: false, access_role: 'owner', ...o })

// Account A: Work (primary), Team (selected), Birthdays (hidden in Google).
// Account B: Personal (primary), Holidays (selected, read-only).
const work = cal('A', 'work', { primary: true, selected: true })
const team = cal('A', 'team', { selected: true })
const birthdays = cal('A', 'birthdays')
const personal = cal('B', 'personal', { primary: true, selected: true })
const holidays = cal('B', 'holidays', { selected: true, access_role: 'reader' })
const cals = [work, team, birthdays, personal, holidays]

const shownIds = (shown) => cals.filter(c => isCalendarShown(c, shown)).map(c => c.calendar_id)

test('the setting key and the saved id format match the backend', () => {
  assert.equal(SHOWN_CALENDARS_SETTING, 'calendar.shown_calendars')
  assert.equal(calendarKey('A', 'x@group.calendar.google.com'), 'A|x@group.calendar.google.com')
})

test('parseShownCalendars: absent or not a JSON array means Google\'s choice', () => {
  for (const raw of [undefined, null, '', 'not json', '{}', '"x"', 'null', '123']) {
    assert.equal(parseShownCalendars(raw), null, String(raw))
  }
  // An empty array is a list that names no account: every account keeps Google's choice.
  assert.deepEqual(parseShownCalendars('[]'), [])
  assert.deepEqual(shownIds(parseShownCalendars('[]')), ['work', 'team', 'personal', 'holidays'])
  // Items that are not strings are dropped, the rest kept.
  assert.deepEqual(parseShownCalendars('[1,null,"A|work"]'), ['A|work'])
})

test('isCalendarShown: no saved list shows selected or primary', () => {
  assert.deepEqual(shownIds(null), ['work', 'team', 'personal', 'holidays'])
})

test('isCalendarShown: an account the list names shows exactly its entries', () => {
  // Birthdays is not selected in Google but listed; primary Work is not listed.
  assert.deepEqual(shownIds(['A|birthdays', 'A|team']), ['team', 'birthdays', 'personal', 'holidays'])
})

test('isCalendarShown: "A|" hides every calendar of A, other accounts keep their choice', () => {
  assert.deepEqual(shownIds(['A|']), ['personal', 'holidays'])
})

test('isCalendarShown: an account the list does not name (added later) keeps Google\'s choice', () => {
  assert.deepEqual(shownIds(['B|personal']), ['work', 'team', 'personal'])
})

test('isCalendarShown: ids with "|" or "@" match whole, stale accounts are ignored', () => {
  const odd = cal('A', 'x|y@group.calendar.google.com')
  assert.equal(isCalendarShown(odd, ['A|x|y@group.calendar.google.com']), true)
  assert.equal(isCalendarShown(odd, ['A|x']), false)
  assert.deepEqual(shownIds(['gone|work']), ['work', 'team', 'personal', 'holidays'])
})

test('shownCount counts Google calendars only, never removed or app ids', () => {
  assert.equal(shownCount(cals, null), 4)
  assert.equal(shownCount(cals, ['A|work', 'A|removed', 'puppeteer|schedules', 'puppeteer|notes']), 3)
  assert.equal(shownCount([], null), 0)
})

test('accountState: all / some / none, read-only calendars count', () => {
  assert.equal(accountState(cals, null, 'B'), 'all')
  assert.equal(accountState(cals, null, 'A'), 'some') // Birthdays is off in Google
  assert.equal(accountState(cals, ['A|'], 'A'), 'none')
  assert.equal(accountState(cals, ['B|holidays'], 'B'), 'some')
  assert.equal(accountState(cals, null, 'no-calendars'), 'none')
})

test('withCalendar: the first write stores the account\'s current Google set', () => {
  // Untick Team with no saved list: Work stays on, written out; B stays on Google's choice.
  assert.deepEqual(withCalendar(cals, null, team, false), ['A|work'])
  assert.deepEqual(withCalendar(cals, null, birthdays, true), ['A|birthdays', 'A|team', 'A|work'])
})

test('withCalendar: unticking the last one writes "A|", ticking one drops it', () => {
  assert.deepEqual(withCalendar(cals, ['A|work'], work, false), ['A|'])
  assert.deepEqual(withCalendar(cals, ['A|', 'B|personal'], team, true), ['A|team', 'B|personal'])
})

test('withCalendar: sorted, unique, idempotent; other accounts untouched', () => {
  const once = withCalendar(cals, ['B|holidays', 'A|work'], team, true)
  assert.deepEqual(once, ['A|team', 'A|work', 'B|holidays'])
  assert.deepEqual(withCalendar(cals, once, team, true), once)
})

test('withCalendar: ids of removed calendars of the touched account are dropped', () => {
  assert.deepEqual(withCalendar(cals, ['A|removed', 'A|work', 'B|old'], team, true), ['A|team', 'A|work', 'B|old'])
})

test('withAccount: on lists every calendar, off writes "A|", others untouched', () => {
  assert.deepEqual(withAccount(cals, ['A|'], 'A', true), ['A|birthdays', 'A|team', 'A|work'])
  assert.deepEqual(withAccount(cals, ['A|work', 'B|holidays'], 'A', false), ['A|', 'B|holidays'])
  // An account with no listed calendars: still a valid list, no throw.
  assert.deepEqual(withAccount(cals, null, 'C', true), ['C|'])
})

test('app ids (puppeteer|…) are kept when Google calendars are toggled', () => {
  const shown = ['puppeteer|schedules']
  assert.deepEqual(withCalendar(cals, shown, team, false), ['A|work', 'puppeteer|schedules'])
  assert.deepEqual(withAccount(cals, shown, 'B', false), ['B|', 'puppeteer|schedules'])
})

test('a list holding only app ids never hides a Google calendar', () => {
  assert.deepEqual(shownIds(['puppeteer|schedules']), shownIds(null))
})

test('calendarsForBackend: app ids are never sent, no list stays no list', () => {
  assert.equal(calendarsForBackend(null), null)
  assert.deepEqual(calendarsForBackend(['A|work', 'puppeteer|schedules', 'puppeteer|notes']), ['A|work'])
  assert.deepEqual(calendarsForBackend(['puppeteer|schedules']), [])
})

test('isReadOnlyCalendar: reader and freeBusyReader only', () => {
  assert.equal(isReadOnlyCalendar({ access_role: 'reader' }), true)
  assert.equal(isReadOnlyCalendar({ access_role: 'freeBusyReader' }), true)
  assert.equal(isReadOnlyCalendar({ access_role: 'writer' }), false)
  assert.equal(isReadOnlyCalendar({ access_role: 'owner' }), false)
  assert.equal(isReadOnlyCalendar({ access_role: null }), false)
})

test('eventsOfShownCalendars drops events of unticked calendars, keeps unknown ones', () => {
  const ev = (account_id, calendar_id, id) => ({ id, account_id, calendar_id })
  const events = [ev('A', 'work', 1), ev('A', 'team', 2), ev('A', 'birthdays', 3), ev('B', 'personal', 4), ev('C', 'x', 5)]
  const ids = (shown) => eventsOfShownCalendars(events, cals, shown).map(e => e.id)
  // Team unticked: its event leaves; C's calendar list is not loaded, so its event stays.
  assert.deepEqual(ids(['A|work']), [1, 4, 5])
  assert.deepEqual(ids(['A|']), [4, 5])
  // No list: Google's choice (Birthdays was never shown, so its event goes too).
  assert.deepEqual(ids(null), [1, 2, 4, 5])
  // Without a calendar list nothing is dropped.
  assert.equal(eventsOfShownCalendars(events, [], ['A|']).length, 5)
})
