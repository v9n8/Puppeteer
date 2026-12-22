// Unit tests for lib/snooze.ts (TU-11: snooze a session until a chosen time).
// Run: node --test src/lib/__tests__/snooze.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { customSnoozeAt, isFutureSnooze, snoozeDueLabel, snoozeIso, snoozePresets, undoSnoozeArgs } from '../snooze.ts'

/** Run `fn` with the process in time zone `zone`. */
function inZone(zone, fn) {
  const tz = process.env.TZ
  process.env.TZ = zone
  try {
    fn()
  } finally {
    if (tz === undefined) delete process.env.TZ
    else process.env.TZ = tz
  }
}

const local = (d) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ` +
  `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`

const byPreset = (list) => Object.fromEntries(list.map((o) => [o.preset, local(o.at)]))

test('a Monday morning offers all four times, in local time', () => {
  inZone('Asia/Ho_Chi_Minh', () => {
    // Mon 21/12/2026 10:00:42
    const now = new Date(2026, 11, 21, 10, 0, 42)
    const list = snoozePresets(now, 1)
    assert.deepEqual(list.map((o) => o.preset), ['hour', 'afternoon', 'tomorrow', 'nextWeek'])
    assert.deepEqual(byPreset(list), {
      hour: '2026-12-21 11:00',
      afternoon: '2026-12-21 17:00',
      tomorrow: '2026-12-22 09:00',
      nextWeek: '2026-12-28 09:00',
    })
    assert.equal(list[0].at.getSeconds(), 0, 'seconds zeroed')
  })
})

test('"this afternoon" is hidden from 17:00 on', () => {
  for (const [h, m] of [[17, 0], [18, 30], [23, 59]]) {
    const list = snoozePresets(new Date(2026, 11, 21, h, m), 1)
    assert.ok(!list.some((o) => o.preset === 'afternoon'), `${h}:${m}`)
  }
  assert.ok(snoozePresets(new Date(2026, 11, 21, 16, 59), 1).some((o) => o.preset === 'afternoon'))
})

test('"next week" is the next week-start day, 1 to 7 days ahead, at 09:00', () => {
  const next = (now, ws) => local(snoozePresets(now, ws).find((o) => o.preset === 'nextWeek').at)
  // Monday start, on a Monday: a full week ahead.
  assert.equal(next(new Date(2026, 11, 21, 8, 0), 1), '2026-12-28 09:00')
  // Monday start, on a Wednesday: +5.
  assert.equal(next(new Date(2026, 11, 23, 8, 0), 1), '2026-12-28 09:00')
  // Monday start, on a Sunday: the next day.
  assert.equal(next(new Date(2026, 11, 27, 22, 0), 1), '2026-12-28 09:00')
  // Sunday start: the next Sunday, even on a Sunday.
  assert.equal(next(new Date(2026, 11, 23, 8, 0), 0), '2026-12-27 09:00')
  assert.equal(next(new Date(2026, 11, 27, 8, 0), 0), '2027-01-03 09:00')
})

test('times across a DST change stay at 09:00 local', () => {
  inZone('America/New_York', () => {
    // Fri 06/03/2026: clocks go forward on Sun 08/03.
    const spring = snoozePresets(new Date(2026, 2, 6, 10, 0), 1)
    const springNext = spring.find((o) => o.preset === 'nextWeek').at
    assert.equal(local(springNext), '2026-03-09 09:00')
    assert.equal(springNext.getHours(), 9)
    // Fri 30/10/2026: clocks go back on Sun 01/11.
    const fall = snoozePresets(new Date(2026, 9, 30, 10, 0), 1)
    const fallNext = fall.find((o) => o.preset === 'nextWeek').at
    assert.equal(local(fallNext), '2026-11-02 09:00')
    assert.equal(fallNext.getHours(), 9)
    // Sat 07/03 evening: tomorrow is the DST day itself, still 09:00.
    assert.equal(local(snoozePresets(new Date(2026, 2, 7, 20, 0), 1).find((o) => o.preset === 'tomorrow').at), '2026-03-08 09:00')
  })
})

test('a picked date and time must be in the future', () => {
  const now = new Date(2026, 11, 23, 12, 0)
  const at = customSnoozeAt('2026-12-24', '08:30')
  assert.equal(local(at), '2026-12-24 08:30')
  assert.ok(isFutureSnooze(at, now))
  assert.ok(!isFutureSnooze(customSnoozeAt('2026-12-23', '12:00'), now), 'now is not the future')
  assert.ok(!isFutureSnooze(customSnoozeAt('2026-12-23', '11:59'), now))
  assert.equal(customSnoozeAt('', '08:30'), null)
  assert.equal(customSnoozeAt('2026-12-24', ''), null)
  assert.equal(customSnoozeAt('2026-02-30', '08:30'), null, 'no such day')
  assert.equal(customSnoozeAt('2026-12-24', '25:00'), null)
  assert.ok(!isFutureSnooze(null, now))
})

test('the time sent to the backend is UTC ISO', () => {
  const iso = snoozeIso(new Date(Date.UTC(2026, 11, 24, 2, 0)))
  assert.equal(iso, '2026-12-24T02:00:00.000Z')
  assert.ok(iso.endsWith('Z'))
})

test('the due time shows HH:mm today, the date too on another day', () => {
  const now = new Date(2026, 11, 23, 12, 0)
  assert.equal(snoozeDueLabel(new Date(2026, 11, 23, 17, 0).toISOString(), now), '17:00')
  assert.equal(snoozeDueLabel(new Date(2026, 11, 24, 9, 0).toISOString(), now), '24/12/2026 09:00')
  assert.equal(snoozeDueLabel('garbage', now), '')
})

test('Undo sends back the snooze and the unread stamp the snooze replaced, as they were', () => {
  const change = {
    run_id: 'r1',
    project_id: 'p1',
    snoozed_until: '2026-12-24T02:00:00Z',
    previous_until: null,
    was_unread: true,
    previous_unread_at: '2026-12-23T11:00:00+00:00',
  }
  assert.deepEqual(undoSnoozeArgs(change), {
    runId: 'r1',
    previousUntil: null,
    previousUnreadAt: '2026-12-23T11:00:00+00:00',
  })
  assert.deepEqual(undoSnoozeArgs({ ...change, previous_until: '2026-12-25T00:00:00Z', was_unread: false, previous_unread_at: null }), {
    runId: 'r1',
    previousUntil: '2026-12-25T00:00:00Z',
    previousUnreadAt: null,
  })
})
