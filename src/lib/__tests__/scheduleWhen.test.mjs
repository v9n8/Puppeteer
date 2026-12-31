// Unit tests for lib/scheduleWhen.ts (the schedule editor's "When it runs" helpers).
// Run: node --test src/lib/__tests__/scheduleWhen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { MAX_TIMES, addTime, joinOnce, latestOnly, previewLine, previewStamp, removeTime, splitMinutes, splitOnce, toMinutes } from '../scheduleWhen.ts'

test('splitMinutes and toMinutes: whole hours in hours, the rest in minutes, and back', () => {
  assert.deepEqual(splitMinutes(240), { n: 4, unit: 'hours' })
  assert.deepEqual(splitMinutes(90), { n: 90, unit: 'minutes' })
  assert.deepEqual(splitMinutes(61), { n: 61, unit: 'minutes' })
  assert.deepEqual(splitMinutes(60), { n: 1, unit: 'hours' })
  assert.deepEqual(splitMinutes(10080), { n: 168, unit: 'hours' })
  assert.deepEqual(splitMinutes(0), { n: 0, unit: 'minutes' }, 'a bad stored value opens as it is')
  for (const m of [1, 45, 60, 90, 240, 1440, 10080]) {
    const { n, unit } = splitMinutes(m)
    assert.equal(toMinutes(n, unit), m, String(m))
  }
  // The unit is the user's pick: N is not converted when it changes.
  assert.equal(toMinutes(4, 'minutes'), 4)
  assert.equal(toMinutes(4, 'hours'), 240)
})

test('addTime adds the next free hour after the last time, wraps past midnight, stops at 12', () => {
  assert.deepEqual(addTime(['08:30']), ['08:30', '09:30'])
  assert.deepEqual(addTime(['23:15']), ['23:15', '00:15'], 'wraps')
  assert.deepEqual(addTime(['09:30', '08:30']), ['09:30', '08:30', '10:30'], 'after the last one in the list')
  assert.deepEqual(addTime(['10:00', '09:00']), ['10:00', '09:00', '11:00'])
  assert.deepEqual(addTime(['09:00', '10:00', '08:00']), ['09:00', '10:00', '08:00', '11:00'], 'a taken slot is skipped')
  assert.deepEqual(addTime([]), ['09:00'])
  assert.deepEqual(addTime(['']), ['', '09:00'], 'no valid time to follow')
  assert.deepEqual(addTime(['07:00', '']), ['07:00', '', '08:00'], 'follows the last valid one')
  const full = Array.from({ length: MAX_TIMES }, (_, h) => `${String(h).padStart(2, '0')}:00`)
  assert.equal(MAX_TIMES, 12)
  assert.deepEqual(addTime(full), full)
  const eleven = full.slice(0, 11)
  assert.deepEqual(addTime(eleven), [...eleven, '11:00'])
  // Never a time twice, whatever the list holds.
  const crowded = ['22:00', '23:00', '00:00', '01:00', '21:00']
  const next = addTime(crowded)
  assert.equal(new Set(next).size, next.length)
  assert.equal(next.at(-1), '02:00')
})

test('removeTime removes one time but never the last one', () => {
  assert.deepEqual(removeTime(['08:30', '17:00'], 0), ['17:00'])
  assert.deepEqual(removeTime(['08:30', '12:00', '17:00'], 1), ['08:30', '17:00'])
  assert.deepEqual(removeTime(['08:30'], 0), ['08:30'])
  assert.deepEqual(removeTime(['08:30', '17:00'], 5), ['08:30', '17:00'], 'out of range')
  assert.deepEqual(removeTime(['08:30', '17:00'], -1), ['08:30', '17:00'])
})

test('splitOnce and joinOnce keep a half-filled one-time slot until both halves are set', () => {
  assert.deepEqual(splitOnce('2026-12-31T09:00'), { date: '2026-12-31', time: '09:00' })
  assert.deepEqual(splitOnce(''), { date: '', time: '' })
  assert.deepEqual(splitOnce('2026-12-31T'), { date: '2026-12-31', time: '' })
  assert.equal(joinOnce('2026-12-31', '09:00'), '2026-12-31T09:00')
  assert.equal(joinOnce('2026-12-31', ''), '2026-12-31T')
  assert.equal(joinOnce('', '00:00'), 'T00:00')
  assert.equal(joinOnce('', ''), '')
  const back = splitOnce(joinOnce('', '09:00'))
  assert.deepEqual(back, { date: '', time: '09:00' }, 'clearing the date keeps the time')
})

const VI = ['CN', 'T2', 'T3', 'T4', 'T5', 'T6', 'T7']
const day = (d) => VI[d]

test('previewStamp shows a slot on this machine clock, with its local weekday', () => {
  // Built from a local Date, so the test holds in any time zone.
  const thu = new Date(2026, 11, 31, 8, 30)
  assert.equal(previewStamp(thu.toISOString(), day), 'T5 31/12 08:30')
  const sun = new Date(2027, 0, 3, 0, 5)
  assert.equal(previewStamp(sun.toISOString(), day), 'CN 03/01 00:05', 'Sunday is day 0')
  // Near midnight the local day differs from the UTC one somewhere: the label follows the local date.
  const late = new Date(2026, 11, 31, 23, 30)
  assert.equal(previewStamp(late.toISOString(), day), 'T5 31/12 23:30')
  const early = new Date(2027, 0, 1, 0, 30)
  assert.equal(previewStamp(early.toISOString(), day), 'T6 01/01 00:30')
  // The backend answers in UTC (RFC 3339 with Z or an offset).
  const utc = '2026-12-31T01:30:00Z'
  const local = new Date(utc)
  assert.equal(previewStamp(utc, day), `${VI[local.getDay()]} ${String(local.getDate()).padStart(2, '0')}/${String(local.getMonth() + 1).padStart(2, '0')} ${String(local.getHours()).padStart(2, '0')}:${String(local.getMinutes()).padStart(2, '0')}`)
  assert.equal(previewStamp('not a date', day), 'not a date')
})

test('previewLine: none, one slot, or the next two', () => {
  const a = new Date(2026, 11, 31, 8, 30).toISOString()
  const b = new Date(2027, 0, 1, 8, 30).toISOString()
  assert.deepEqual(previewLine([], day), { key: 'none', params: {} })
  assert.deepEqual(previewLine([a], day), { key: 'next', params: { first: 'T5 31/12 08:30' } })
  assert.deepEqual(previewLine([a, b], day), { key: 'nextThen', params: { first: 'T5 31/12 08:30', second: 'T6 01/01 08:30' } })
})

test('latestOnly drops an answer to an older timing, also one that lands during the next debounce', () => {
  const calls = latestOnly()
  // Timing A changes, its debounce ends, its call starts.
  calls.invalidate()
  const a = calls.start()
  assert.equal(calls.isCurrent(a), true, 'nothing changed since: A counts')
  // The user edits to timing B: B waits for its debounce, no call yet, and then A answers.
  calls.invalidate()
  assert.equal(calls.isCurrent(a), false, "A's late answer is dropped")
  const b = calls.start()
  assert.equal(calls.isCurrent(b), true)
  // The editor closes (or the timing turns invalid) while B is on its way.
  calls.invalidate()
  assert.equal(calls.isCurrent(b), false)
})
