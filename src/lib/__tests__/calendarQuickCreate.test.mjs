// Unit tests for lib/calendarQuickCreate.ts (default calendar, range, payload).
// Pinned to a zone with summer time (Europe/Berlin: clocks go back 03:00 → 02:00 on
// 2027-10-31) to check the one-hour range on the wall clock. Node applies TZ set at runtime.
// Run: node --test src/lib/__tests__/calendarQuickCreate.test.mjs
process.env.TZ = 'Europe/Berlin'

const { test } = await import('node:test')
const assert = (await import('node:assert/strict')).default
const {
  quickCreateDefaultCalendar, quickCreatePayload, quickCreateRange, splitCalendarKey,
} = await import('../calendarQuickCreate.ts')

const cal = (account_id, calendar_id, primary = false) => ({ account_id, calendar_id, primary })
const ACCOUNTS = [{ id: 'A' }, { id: 'B' }]
const WRITABLE = [cal('B', 'b-primary', true), cal('A', 'a-team'), cal('A', 'a-primary', true)]

test('the last calendar wins while it is still writable', () => {
  assert.equal(quickCreateDefaultCalendar(WRITABLE, 'A|a-team', ACCOUNTS), 'A|a-team')
  assert.equal(quickCreateDefaultCalendar(WRITABLE, 'B|b-primary', ACCOUNTS), 'B|b-primary')
})

test('a missing, read-only or removed last calendar falls back to the first writable account\'s primary', () => {
  for (const last of [undefined, null, '', 'A|gone', 'C|x', 'garbage']) {
    assert.equal(quickCreateDefaultCalendar(WRITABLE, last, ACCOUNTS), 'A|a-primary', String(last))
  }
})

test('no primary → that account\'s first writable calendar; an account with nothing writable is skipped', () => {
  assert.equal(quickCreateDefaultCalendar([cal('B', 'b1', true), cal('A', 'a1'), cal('A', 'a2')], null, ACCOUNTS), 'A|a1')
  assert.equal(quickCreateDefaultCalendar([cal('B', 'b1')], null, ACCOUNTS), 'B|b1')
  assert.equal(quickCreateDefaultCalendar([], 'A|a1', ACCOUNTS), '')
})

test('splitCalendarKey splits at the first bar and refuses half keys', () => {
  assert.deepEqual(splitCalendarKey('A|me@example.com'), { accountId: 'A', calendarId: 'me@example.com' })
  for (const bad of ['', 'A', '|cal', 'A|']) assert.equal(splitCalendarKey(bad), null, bad)
})

test('quickCreateRange is one hour; a 23:00 slot ends at 00:00 the next day', () => {
  const r = quickCreateRange(new Date(2027, 0, 1, 23, 0))
  assert.equal(r.end.getTime() - r.start.getTime(), 3600e3)
  assert.equal(r.end.getDate(), 2)
  assert.equal(r.end.getHours(), 0)
})

test('quickCreateRange counts the hour on the clock across a DST night', () => {
  // Clocks go back: +3600 s from 02:00 summer time would read 02:00 again.
  const back = quickCreateRange(new Date(2027, 9, 31, 2, 0))
  assert.equal(back.end.getHours(), 3)
  assert.ok(back.end > back.start)
  assert.equal(quickCreatePayload('', back, 'Europe/Berlin').end.dateTime, '2027-10-31T03:00:00')
  // An ordinary night keeps exactly one hour.
  const plain = quickCreateRange(new Date(2027, 9, 30, 2, 0))
  assert.equal(plain.end.getTime() - plain.start.getTime(), 3600e3)
})

test('quickCreatePayload sends the trimmed title and the local wall clock with the zone', () => {
  const range = quickCreateRange(new Date(2027, 0, 1, 23, 0))
  assert.deepEqual(quickCreatePayload('  Sprint review ', range, 'Asia/Ho_Chi_Minh'), {
    summary: 'Sprint review',
    start: { dateTime: '2027-01-01T23:00:00', timeZone: 'Asia/Ho_Chi_Minh' },
    end: { dateTime: '2027-01-02T00:00:00', timeZone: 'Asia/Ho_Chi_Minh' },
  })
  assert.equal(quickCreatePayload('', range, 'UTC').summary, '')
})
