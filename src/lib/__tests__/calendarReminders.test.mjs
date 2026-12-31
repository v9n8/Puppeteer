// Unit tests for lib/calendarReminders.ts (calendar reminder timing, settings move, texts).
// Run: node --test src/lib/__tests__/calendarReminders.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  REMINDER_ENABLED_SETTING, REMINDER_LEAD_SETTING, REMIND_ALL_DAY_SETTING,
  SNOOZE_MS, TICK_MS, FETCH_INTERVAL_MS,
  addSnooze, blockedFlagAfter, isNotifyFailed, legacyReminderWrites, needsRefetch, nextTickDelay,
  planCalendarReminders, readReminderSettings, reminderKey, reminderText, shouldAskPermission,
} from '../calendarReminders.ts'

const MIN = 60_000
const at = (h, m = 0, s = 0, ms = 0) => new Date(2026, 10, 17, h, m, s, ms).getTime()
const ON = { enabled: true, leadMin: 10, allDay: true }
const timed = (id, startMs, endMs, extra = {}) => ({
  id, start: new Date(startMs).toISOString(), end: new Date(endMs).toISOString(), all_day: false,
  self_response: null, title: id, ...extra,
})
const allDay = (id, start = '2026-11-17', end = '2026-11-18', extra = {}) => ({
  id, start, end, all_day: true, self_response: null, title: id, ...extra,
})
const plan = (events, now, opts = {}) =>
  planCalendarReminders(events, opts.settings ?? ON, opts.notified ?? new Set(), opts.snoozes ?? [], now)
const fired = (p) => p.fireNow.map(d => [d.event.id, d.kind, d.minutesLeft])

// ── timed events ─────────────────────────────────────────────────────────────

test('timed before lead waits for start minus lead', () => {
  const p = plan([timed('a', at(10), at(11))], at(9, 40))
  assert.deepEqual(fired(p), [])
  assert.equal(p.nextAt, at(9, 50))
})

test('timed at start minus lead fires upcoming with n = lead', () => {
  assert.deepEqual(fired(plan([timed('a', at(10), at(11))], at(9, 50))), [['a', 'upcoming', 10]])
  assert.deepEqual(fired(plan([timed('a', at(10), at(11))], at(9, 50) - 1)), [])
})

test('timed that appears inside the lead fires once with the minutes left', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(9, 56))), [['a', 'upcoming', 4]])
  // Reminded already (at T, or before a sleep): quiet, and nothing left to wait for.
  const p = plan([ev], at(9, 56), { notified: new Set([reminderKey(ev)]) })
  assert.deepEqual(fired(p), [])
  assert.equal(p.nextAt, null)
})

test('0 minutes left reads starting now', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(9, 59, 40))), [['a', 'upcoming', 0]])
  assert.deepEqual(fired(plan([ev], at(10) - 1)), [['a', 'upcoming', 0]])
  const words = wordsFor()
  assert.equal(reminderText(plan([ev], at(10) - 1).fireNow[0], words).body, '10:00 · starting now')
})

test('timed in progress and not reminded fires in_progress; the start itself is in progress', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(10))), [['a', 'in_progress', 0]])
  assert.deepEqual(fired(plan([ev], at(10, 30))), [['a', 'in_progress', 0]])
})

test('in progress already reminded stays quiet', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(10, 30), { notified: new Set([reminderKey(ev)]) })), [])
})

test('last minute and ended events never fire', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(11) - MIN - 1)), [['a', 'in_progress', 0]])
  assert.deepEqual(fired(plan([ev], at(11) - MIN)), [])
  assert.deepEqual(fired(plan([ev], at(10, 59, 30))), [])
  const p = plan([ev], at(11))
  assert.deepEqual(fired(p), [])
  assert.equal(p.nextAt, null)
})

test('a long meeting that began hours ago still fires while it runs', () => {
  assert.deepEqual(fired(plan([timed('a', at(7), at(12))], at(11, 50))), [['a', 'in_progress', 0]])
})

test('waking past several lead windows fires each occurrence once, in list order', () => {
  const evs = [timed('a', at(10), at(11)), timed('b', at(9, 30), at(10, 30)), timed('c', at(10, 5), at(11))]
  const p = plan(evs, at(9, 58))
  assert.deepEqual(fired(p), [['a', 'upcoming', 2], ['b', 'in_progress', 0], ['c', 'upcoming', 7]])
  const again = plan(evs, at(9, 59), { notified: new Set(p.fireNow.map(d => reminderKey(d.event))) })
  assert.deepEqual(fired(again), [])
})

test('the same id listed twice fires once', () => {
  const ev = timed('a', at(10), at(11))
  assert.equal(plan([ev, { ...ev }], at(9, 55)).fireNow.length, 1)
})

test('recurring instances and a moved start are separate occurrences', () => {
  const first = timed('series_1', at(10), at(11))
  const moved = timed('series_1', at(10, 30), at(11))
  assert.notEqual(reminderKey(first), reminderKey(moved))
  const p = plan([moved], at(10, 25), { notified: new Set([reminderKey(first)]) })
  assert.deepEqual(fired(p), [['series_1', 'upcoming', 5]])
})

// ── all-day events ───────────────────────────────────────────────────────────

test('all-day before 09:00 waits for 09:00', () => {
  const p = plan([allDay('d')], at(7))
  assert.deepEqual(fired(p), [])
  assert.equal(p.nextAt, at(9))
})

test('all-day after 09:00 on its day fires all_day', () => {
  assert.deepEqual(fired(plan([allDay('d')], at(9))), [['d', 'all_day', 0]])
  assert.deepEqual(fired(plan([allDay('d')], at(23, 59))), [['d', 'all_day', 0]])
  assert.deepEqual(fired(plan([allDay('d')], at(9) - 1)), [])
})

test('all-day on day 2 of a multi-day event or after its day never fires', () => {
  const multi = allDay('m', '2026-11-16', '2026-11-19')
  assert.deepEqual(fired(plan([multi], at(10))), [])
  const next = new Date(2026, 10, 18).getTime()
  const p = plan([allDay('d')], next)
  assert.deepEqual(fired(p), [])
  assert.equal(p.nextAt, null)
})

test('remind all-day off skips all-day only', () => {
  const p = plan([allDay('d'), timed('a', at(10), at(11))], at(9, 55), { settings: { ...ON, allDay: false } })
  assert.deepEqual(fired(p), [['a', 'upcoming', 5]])
  assert.equal(plan([allDay('d')], at(7), { settings: { ...ON, allDay: false } }).nextAt, null)
})

test('all-day date-only start is local midnight, not UTC (west of UTC, DST day)', () => {
  const tz = process.env.TZ
  try {
    process.env.TZ = 'America/Los_Angeles'
    // 2026-03-08: clocks go forward at 02:00 in Los Angeles.
    const ev = allDay('dst', '2026-03-08', '2026-03-09')
    const p = plan([ev], new Date(2026, 2, 7, 23).getTime())
    assert.deepEqual(fired(p), [])
    assert.equal(p.nextAt, new Date(2026, 2, 8, 9).getTime())
    assert.equal(new Date(p.nextAt).getHours(), 9)
    assert.deepEqual(fired(plan([ev], new Date(2026, 2, 8, 9).getTime())), [['dst', 'all_day', 0]])
    assert.deepEqual(fired(plan([ev], new Date(2026, 2, 8, 23, 59).getTime())), [['dst', 'all_day', 0]])
    assert.deepEqual(fired(plan([ev], new Date(2026, 2, 9).getTime())), [])
    process.env.TZ = 'Asia/Ho_Chi_Minh'
    assert.equal(plan([allDay('d')], new Date(2026, 10, 17, 6).getTime()).nextAt, new Date(2026, 10, 17, 9).getTime())
  } finally {
    if (tz === undefined) delete process.env.TZ
    else process.env.TZ = tz
  }
})

// ── declined, off, nextAt ────────────────────────────────────────────────────

test('declined never fires, null / accepted / tentative / needsAction do', () => {
  const now = at(9, 55)
  const evs = ['declined', null, 'accepted', 'tentative', 'needsAction'].map((r, i) =>
    timed(`e${i}`, at(10), at(11), { self_response: r }))
  assert.deepEqual(fired(plan(evs, now)).map(f => f[0]), ['e1', 'e2', 'e3', 'e4'])
  assert.deepEqual(fired(plan([allDay('d', undefined, undefined, { self_response: 'declined' })], at(10))), [])
  assert.equal(plan([timed('x', at(11), at(12), { self_response: 'declined' })], now).nextAt, null)
})

test('reminders off plans nothing and no nextAt, even with snoozes', () => {
  const ev = timed('a', at(10), at(11))
  const p = plan([ev], at(9, 55), { settings: { ...ON, enabled: false }, snoozes: [{ event: ev, at: at(9, 50) }] })
  assert.deepEqual(p, { fireNow: [], nextAt: null })
})

test('nextAt is the soonest candidate across timed, all-day and snoozes', () => {
  const evs = [timed('a', at(10), at(11)), allDay('d'), timed('b', at(8, 20), at(9))]
  assert.equal(plan(evs, at(8)).nextAt, at(8, 10))
  const snoozes = [{ event: timed('s', at(7), at(9)), at: at(8, 5) }]
  assert.equal(plan(evs, at(8), { snoozes }).nextAt, at(8, 5))
  assert.equal(plan([], at(8)).nextAt, null)
})

// ── snooze ───────────────────────────────────────────────────────────────────

test('a snooze fires once at +5 min with the phase text even when already reminded', () => {
  const ev = timed('a', at(10), at(11))
  const notified = new Set([reminderKey(ev)])
  const snoozes = addSnooze([], ev, at(9, 50))
  assert.equal(snoozes[0].at, at(9, 55))
  const early = plan([ev], at(9, 54), { notified, snoozes })
  assert.deepEqual(fired(early), [])
  assert.equal(early.nextAt, at(9, 55))
  assert.deepEqual(fired(plan([ev], at(9, 55), { notified, snoozes })), [['a', 'upcoming', 5]])
  // Snoozed from an in-progress reminder: still in progress 5 minutes later.
  const running = addSnooze([], ev, at(10, 10))
  assert.deepEqual(fired(plan([ev], at(10, 15), { notified, snoozes: running })), [['a', 'in_progress', 0]])
})

test('a snoozed event that is not in the fetched list still fires from its copy', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([], at(10, 15), { snoozes: addSnooze([], ev, at(10, 10)) })), [['a', 'in_progress', 0]])
})

test('a snooze whose event ended fires nothing', () => {
  const ev = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([ev], at(11) - 30_000, { snoozes: [{ event: ev, at: at(10, 58) }] })), [])
  assert.deepEqual(fired(plan([ev], at(11, 5), { snoozes: [{ event: ev, at: at(11) }] })), [])
})

test('a snooze of an all-day event fires all_day before midnight, nothing after', () => {
  const ev = allDay('d')
  const notified = new Set([reminderKey(ev)])
  assert.deepEqual(fired(plan([ev], at(9, 5), { notified, snoozes: [{ event: ev, at: at(9, 5) }] })), [['d', 'all_day', 0]])
  const midnight = new Date(2026, 10, 18).getTime()
  assert.deepEqual(fired(plan([ev], midnight, { notified, snoozes: [{ event: ev, at: midnight }] })), [])
})

test('a snooze of an all-day event fires nothing when remind all-day is off', () => {
  const ev = allDay('d')
  const settings = { ...ON, allDay: false }
  assert.deepEqual(fired(plan([ev], at(9, 5), { settings, snoozes: [{ event: ev, at: at(9, 5) }] })), [])
  // A timed snooze is not affected by that switch.
  const tm = timed('a', at(10), at(11))
  assert.deepEqual(fired(plan([tm], at(10, 15), { settings, snoozes: [{ event: tm, at: at(10, 15) }] })), [['a', 'in_progress', 0]])
})

test('a snooze of a declined event fires nothing', () => {
  const ev = timed('a', at(10), at(11), { self_response: 'declined' })
  assert.deepEqual(fired(plan([ev], at(10, 15), { snoozes: [{ event: ev, at: at(10, 15) }] })), [])
})

test('pressing snooze twice keeps one snooze, moved to the last press', () => {
  const ev = timed('a', at(10), at(11))
  const once = addSnooze([], ev, at(10, 10))
  const twice = addSnooze(once, { ...ev }, at(10, 12))
  assert.deepEqual(twice.map(s => s.at), [at(10, 12) + SNOOZE_MS])
  const other = addSnooze(twice, timed('b', at(10), at(11)), at(10, 12))
  assert.equal(other.length, 2)
})

test('a snooze due together with the first reminder fires once', () => {
  const ev = timed('a', at(10), at(11))
  const p = plan([ev], at(10, 15), { snoozes: [{ event: ev, at: at(10, 15) }] })
  assert.equal(p.fireNow.length, 1)
})

// ── settings, permission, helpers ───────────────────────────────────────────

test('readReminderSettings: unset is on / 10 / on, junk lead is 10', () => {
  assert.deepEqual(readReminderSettings(null), { enabled: true, leadMin: 10, allDay: true })
  assert.deepEqual(readReminderSettings({}), { enabled: true, leadMin: 10, allDay: true })
  assert.deepEqual(
    readReminderSettings({ [REMINDER_ENABLED_SETTING]: '', [REMINDER_LEAD_SETTING]: '', [REMIND_ALL_DAY_SETTING]: '' }),
    { enabled: true, leadMin: 10, allDay: true },
  )
  assert.deepEqual(
    readReminderSettings({ [REMINDER_ENABLED_SETTING]: '0', [REMINDER_LEAD_SETTING]: '30', [REMIND_ALL_DAY_SETTING]: '0' }),
    { enabled: false, leadMin: 30, allDay: false },
  )
  for (const junk of ['abc', '0', '45', '7']) {
    assert.equal(readReminderSettings({ [REMINDER_LEAD_SETTING]: junk }).leadMin, 10, junk)
  }
  assert.equal(readReminderSettings({ [REMINDER_ENABLED_SETTING]: '1' }).enabled, true)
})

test('legacyReminderWrites moves the old values once and never overwrites a set key', () => {
  assert.deepEqual(legacyReminderWrites({}, { enabled: '0', lead: '30' }), {
    [REMINDER_ENABLED_SETTING]: '0', [REMINDER_LEAD_SETTING]: '30',
  })
  assert.deepEqual(legacyReminderWrites(null, { enabled: '1', lead: '7' }), {
    [REMINDER_ENABLED_SETTING]: '1', [REMINDER_LEAD_SETTING]: '10',
  })
  assert.deepEqual(legacyReminderWrites({ [REMINDER_ENABLED_SETTING]: '' }, { enabled: 'garbage', lead: null }), {
    [REMINDER_ENABLED_SETTING]: '1',
  })
  assert.deepEqual(legacyReminderWrites({}, { enabled: null, lead: null }), {})
  assert.deepEqual(
    legacyReminderWrites({ [REMINDER_ENABLED_SETTING]: '1', [REMINDER_LEAD_SETTING]: '5' }, { enabled: '0', lead: '30' }),
    {},
  )
  // One key written in an earlier, half-failed run: only the other one follows.
  assert.deepEqual(legacyReminderWrites({ [REMINDER_ENABLED_SETTING]: '0' }, { enabled: '0', lead: '15' }), {
    [REMINDER_LEAD_SETTING]: '15',
  })
})

test('shouldAskPermission only with an account and reminders on', () => {
  assert.equal(shouldAskPermission(0, true), false)
  assert.equal(shouldAskPermission(1, true), true)
  assert.equal(shouldAskPermission(2, true), true)
  assert.equal(shouldAskPermission(1, false), false)
  assert.equal(shouldAskPermission(0, false), false)
})

test('nextTickDelay waits for nextAt but at most a minute', () => {
  assert.equal(nextTickDelay(null, 1000), TICK_MS)
  assert.equal(nextTickDelay(1000 + 5000, 1000), 5000)
  assert.equal(nextTickDelay(1000 + 10 * MIN, 1000), TICK_MS)
  assert.equal(nextTickDelay(500, 1000), 0)
})

test('needsRefetch after the fetch interval', () => {
  assert.equal(needsRefetch(0, FETCH_INTERVAL_MS), true)
  assert.equal(needsRefetch(0, FETCH_INTERVAL_MS - 1), false)
  assert.equal(needsRefetch(0, 3 * 60 * MIN), true)
})

test('blockedFlagAfter writes only on a change and only for the OS refusal', () => {
  const refused = { error: 'notify_failed: the OS said no' }
  assert.equal(blockedFlagAfter(undefined, refused), '1')
  assert.equal(blockedFlagAfter('', refused), '1')
  assert.equal(blockedFlagAfter('1', refused), null)
  assert.equal(blockedFlagAfter('1', null), '')
  assert.equal(blockedFlagAfter('', null), null)
  assert.equal(blockedFlagAfter(undefined, null), null)
  assert.equal(blockedFlagAfter('', { error: new Error('no bridge') }), null)
  assert.equal(blockedFlagAfter('1', { error: 'something else' }), null)
  assert.equal(isNotifyFailed('notify_failed: x'), true)
  assert.equal(isNotifyFailed(undefined), false)
})

// ── texts ────────────────────────────────────────────────────────────────────

function wordsFor() {
  return {
    startsIn: n => `in ${n} min`,
    startingNow: 'starting now',
    inProgress: title => `Happening now: ${title}`,
    allDayTitle: title => `Today: ${title}`,
    allDayBody: 'All-day event',
    noTitle: '(No title)',
  }
}

test('reminderText per kind, with the account label and a missing title', () => {
  const w = wordsFor()
  const ev = timed('a', at(16), at(17), { title: '1:1', account_label: 'Work' })
  assert.deepEqual(reminderText({ event: ev, kind: 'upcoming', minutesLeft: 10 }, w), { title: '1:1', body: '16:00 · in 10 min · Work' })
  assert.deepEqual(reminderText({ event: ev, kind: 'in_progress', minutesLeft: 0 }, w), { title: 'Happening now: 1:1', body: '16:00 · Work' })
  const day = allDay('d', undefined, undefined, { title: 'Holiday', account_label: null })
  assert.deepEqual(reminderText({ event: day, kind: 'all_day', minutesLeft: 0 }, w), { title: 'Today: Holiday', body: 'All-day event' })
  const untitled = timed('u', at(9, 5), at(10), { title: '' })
  assert.deepEqual(reminderText({ event: untitled, kind: 'upcoming', minutesLeft: 3 }, w), { title: '(No title)', body: '09:05 · in 3 min' })
})
