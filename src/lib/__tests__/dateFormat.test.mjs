// Unit tests for lib/dateFormat.ts (the one date format of the app).
// Run: node --test src/lib/__tests__/dateFormat.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatTime, formatDate, formatDateTime, formatDateTimeFull, formatFullDate, localYmd } from '../dateFormat.ts'

// Local-time constructors keep the tests independent of the machine's zone.
const d = (y, mo, day, h = 0, mi = 0, s = 0) => new Date(y, mo - 1, day, h, mi, s)

test('pads day, month, hour, minute and second to two digits', () => {
  const x = d(2026, 3, 4, 5, 6, 7)
  assert.equal(formatDate(x), '04/03/2026')
  assert.equal(formatDateTime(x), '04/03/2026 05:06')
  assert.equal(formatDateTimeFull(x), '04/03/2026 05:06:07')
})

test('formatTime is 24-hour HH:mm', () => {
  assert.equal(formatTime(d(2026, 3, 4, 15, 6)), '15:06')
})

test('midnight is 00:00, not 24:00', () => {
  assert.equal(formatDateTime(d(2026, 11, 16)), '16/11/2026 00:00')
  assert.equal(formatDateTimeFull(d(2026, 11, 16)), '16/11/2026 00:00:00')
})

test('year boundary keeps the year of the local date', () => {
  assert.equal(formatDateTime(d(2026, 12, 31, 23, 59)), '31/12/2026 23:59')
  assert.equal(formatDateTime(d(2027, 1, 1, 0, 0)), '01/01/2027 00:00')
})

test('accepts an ISO string, a timestamp in ms and a Date alike', () => {
  const x = d(2026, 11, 12, 8, 3, 9)
  assert.equal(formatDateTimeFull(x.toISOString()), '12/11/2026 08:03:09')
  assert.equal(formatDateTimeFull(x.getTime()), '12/11/2026 08:03:09')
  assert.equal(formatDateTimeFull(x), '12/11/2026 08:03:09')
})

test('a naive local date-time string reads as local time', () => {
  assert.equal(formatDateTime('2026-11-09T07:15'), '09/11/2026 07:15')
})

test('a date-only string is that day on the calendar, in any time zone', () => {
  // `new Date('2026-12-01')` is UTC midnight: the day before west of Greenwich.
  const tz = process.env.TZ
  try {
    for (const zone of ['America/Los_Angeles', 'Asia/Ho_Chi_Minh', 'UTC']) {
      process.env.TZ = zone
      assert.equal(formatDate('2026-12-01'), '01/12/2026', zone)
      assert.equal(formatDate('2027-01-01'), '01/01/2027', zone)
    }
  } finally {
    if (tz === undefined) delete process.env.TZ
    else process.env.TZ = tz
  }
})

test('does not depend on the UI language or the process locale', () => {
  const x = d(2026, 11, 12, 8, 3)
  const before = formatDateTime(x)
  const orig = Date.prototype.toLocaleString
  Date.prototype.toLocaleString = () => { throw new Error('locale API must not be used') }
  try {
    assert.equal(formatDateTime(x), before)
  } finally {
    Date.prototype.toLocaleString = orig
  }
})

test('an unparsable value gives an empty string', () => {
  assert.equal(formatDate('nope'), '')
  assert.equal(formatDateTime(NaN), '')
  assert.equal(formatDateTimeFull(new Date('x')), '')
})

test('formatFullDate: empty when absent, the input itself when unparsable', () => {
  assert.equal(formatFullDate(null), '')
  assert.equal(formatFullDate(''), '')
  assert.equal(formatFullDate('nope'), 'nope')
  const iso = d(2026, 3, 4, 5, 6, 7).toISOString()
  assert.equal(formatFullDate(iso), formatDateTimeFull(iso))
  assert.equal(formatFullDate(iso), '04/03/2026 05:06:07')
})

test('localYmd formats the local date', () => {
  assert.equal(localYmd(new Date(2026, 0, 5, 23, 59)), '2026-01-05')
})
